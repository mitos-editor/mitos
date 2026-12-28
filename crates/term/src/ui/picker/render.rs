use std::ops::Range;

use super::*;
use crate::ui::spinner;
use editor_core::unicode::segmentation::UnicodeSegmentation;
use tui::{
    style::Style,
    widgets::{Paragraph, Row, StatefulWidget, Table, TableState},
};

impl<T: Send + Sync + 'static, D: Send + Sync + 'static> Picker<T, D> {
    pub(super) fn render_picker(
        &mut self,
        area: Rect,
        surface: &mut Surface,
        cx: &mut DrawContext,
    ) {
        let text_style = cx.editor.theme.get("ui.text");
        let background = cx.editor.theme.get("ui.background");
        cx.clear_area(surface, area, background);

        let mut block = self.frame(&cx.editor.theme, cx.editor.config().border_style);
        if let Some(title) = &self.title {
            let title_style = if self.on_close.is_some() && cx.is_cursor_owner {
                text_style.add_modifier(Modifier::BOLD)
            } else {
                text_style
            };
            if self.on_close.is_none() {
                block = block.title(title.clone());
            }
            block = block.title_style(title_style);
        }
        let inner = block.inner(area);
        block.render(area, surface);
        self.render_help(area, surface, cx);

        let input_areas = split_picker_input_area(inner, self.replacement_visible());

        self.render_input(&input_areas, surface, cx, text_style);
        let visible = self.visible_rows(input_areas.results);
        self.render_rows(input_areas.results, visible, surface, cx, text_style);
    }

    fn render_input(
        &mut self,
        input_areas: &replacement::PickerInputAreas,
        surface: &mut Surface,
        cx: &mut DrawContext,
        text_style: Style,
    ) {
        let snapshot = self.results.matcher.snapshot();
        let active_injectors = self.results.matcher.active_injectors();
        let source_state = self.results.source.get();
        let searching = self.dynamic_query_pending()
            || self.matching
            || active_injectors > 0
            || self.query_options.pending.is_some()
            || self.results.is_refreshing()
            || self.source_pending();
        let total = if searching {
            let now = Instant::now();
            let started = *self.search_started.get_or_insert(now);
            cx.request_animation_at(now + spinner::FRAME_INTERVAL);
            Cow::Borrowed(spinner::frame(now - started))
        } else {
            self.search_started = None;
            if source_state != source::State::Complete
                || self
                    .updates
                    .as_ref()
                    .is_some_and(|updates| updates.incomplete)
            {
                Cow::Borrowed("?")
            } else {
                Cow::Owned(snapshot.item_count().to_string())
            }
        };
        let case_label = self.case_sensitive.as_ref().map_or("", |toggle| {
            if toggle.enabled {
                "case-sensitive "
            } else {
                "smart-case "
            }
        });
        let matched = snapshot.matched_item_count();
        let count = Line::from(format!("{case_label}{matched}/{total}"));

        let prompt_area = input_areas.search.clip_left(1);
        let [line_area, count_area, _right_padding] = Layout::horizontal([
            Constraint::Min(0),
            Constraint::Length(count.width() as u16),
            Constraint::Length(1),
        ])
        .areas(prompt_area);

        // render the prompt first since it will clear its background
        self.prompt.render(line_area, surface, cx);
        if let Some(area) = input_areas.replacement {
            self.replacement.as_mut().unwrap().prompt.render(
                area.clip_left(1).clip_right(1),
                surface,
                cx,
            );
        }

        Paragraph::new(count)
            .style(text_style)
            .render(count_area, surface);

        let sep_style = cx.editor.theme.get("ui.background.separator");
        if self.on_close.is_none() {
            panel::top_border(sep_style, cx.editor.config().border_style)
                .render(input_areas.search_separator, surface);
        }
        if let Some(status) = self
            .updates
            .as_ref()
            .and_then(|updates| updates.status.as_deref())
            .or(match source_state {
                source::State::Failed => Some("Results incomplete; source failed"),
                source::State::Paused => Some("Results incomplete; loading stopped"),
                source::State::Loading if active_injectors == 0 => {
                    Some("Results incomplete; source did not finish")
                }
                _ => None,
            })
        {
            // Source status uses the existing separator so it cannot shrink the query
            // or consume result rows, including when a preview narrows the picker.
            Paragraph::new(status)
                .style(cx.editor.theme.get("ui.text.inactive"))
                .render(
                    input_areas.search_separator.clip_left(1).clip_right(1),
                    surface,
                );
        }
        if let Some(area) = input_areas.replacement_separator {
            panel::top_border(sep_style, cx.editor.config().border_style).render(area, surface);
        }
    }

    /// Keep mouse hits and page navigation aligned with the rows drawn in this frame.
    fn visible_rows(&mut self, area: Rect) -> Range<u32> {
        let matched = self.results.matcher.snapshot().matched_item_count();
        let mut result_rows = area.clip_top(self.header_height());
        self.completion_height = result_rows.height;
        let rows = u32::from(result_rows.height).max(1);
        self.results.offset =
            visible_offset(self.results.cursor, self.results.offset, rows, matched);
        let offset = self.results.offset;
        let end = offset.saturating_add(rows).min(matched);
        result_rows.height = result_rows.height.min(end.saturating_sub(offset) as u16);
        if self.on_close.is_none() {
            self.rendered_results = Some((result_rows, offset));
        }

        offset..end
    }

    fn render_rows(
        &mut self,
        inner: Rect,
        visible: Range<u32>,
        surface: &mut Surface,
        cx: &DrawContext,
        text_style: Style,
    ) {
        let snapshot = self.results.matcher.snapshot();
        let cursor = self.results.cursor.saturating_sub(visible.start);
        let mut selected = cx
            .editor
            .theme
            .get(if self.on_close.is_some() && !cx.is_cursor_owner {
                "ui.text.inactive"
            } else {
                "ui.text.focus"
            });
        if self.preserve_selection_colors {
            selected.fg = None;
        }
        let highlight_style = cx
            .editor
            .theme
            .get("ui.picker.match")
            .add_modifier(Modifier::BOLD);

        let mut indices = Vec::new();
        self.highlight_matcher.set_kind(if self.file_fn.is_some() {
            fuzzy::MatchKind::Path
        } else {
            fuzzy::MatchKind::Text
        });
        let source_pattern = self.query_options.synchronous.as_ref().map(|_| {
            nucleo::pattern::Pattern::parse(
                &self.primary_query(),
                nucleo::pattern::CaseMatching::Smart,
                nucleo::pattern::Normalization::Smart,
            )
        });
        let matcher = &mut self.highlight_matcher;

        let mut options: Vec<_> = snapshot
            .matched_items(visible)
            .map(|item| {
                let mut widths = self.widths.iter_mut();
                let mut matcher_index = 0;

                Row::new(self.columns.iter().filter_map(|column| {
                    if column.hidden {
                        return None;
                    }

                    let column_width = widths.next().expect("width for each visible column");
                    let cell = column.format(item.data, &self.results.editor_data);
                    let (mut cell, mut width) = if column.filter {
                        if matcher
                            .indices(
                                source_pattern.as_ref().unwrap_or_else(|| {
                                    snapshot.pattern().column_pattern(matcher_index)
                                }),
                                item.matcher_columns[matcher_index].slice(..),
                                &mut indices,
                            )
                            .is_none()
                        {
                            indices.clear();
                        }
                        matcher_index += 1;
                        highlight_cell(cell, &mut indices, highlight_style)
                    } else {
                        let width = cell.content.lines.first().map_or(0, Line::width);
                        (cell, width)
                    };

                    if let Some(prefix) = (column.prefix)(item.data, &self.results.editor_data) {
                        width += prefix.width();
                        cell = cell.with_prefix(prefix);
                    }

                    if column.width.is_none()
                        && let Constraint::Length(max_width) = column_width
                        && width as u16 > *max_width
                    {
                        *max_width = width as u16;
                    }

                    Some(cell)
                }))
            })
            .collect();

        let marker = " > ";
        if self.truncate_start {
            tui::table::truncate_rows_start(&mut options, inner, &self.widths, 1, marker);
        }
        let mut table = Table::new(options, &self.widths)
            .style(text_style)
            .row_highlight_style(selected)
            .highlight_symbol(marker)
            .highlight_spacing(tui::widgets::HighlightSpacing::Always)
            .column_spacing(1)
            .flex(tui::layout::Flex::Legacy);

        if self.columns.len() > 1 {
            let active_column = self.query.active_column(self.prompt.position());
            let header_style = cx.editor.theme.get("ui.picker.header");
            let header_column_style = cx.editor.theme.get("ui.picker.header.column");

            table = table.header(
                Row::new(self.columns.iter().filter_map(|column| {
                    if column.hidden {
                        return None;
                    }

                    let style = if active_column.is_some_and(|name| Arc::ptr_eq(name, &column.name))
                    {
                        cx.editor.theme.get("ui.picker.header.column.active")
                    } else {
                        header_column_style
                    };

                    Some(Cell::from(Span::styled(Cow::from(&*column.name), style)))
                }))
                .style(header_style)
                .into(),
            );
        }

        let mut table_state = TableState::default().with_selected(Some(cursor as usize));

        StatefulWidget::render(table, inner, surface, &mut table_state);
    }
}

fn highlight_cell<'a>(
    cell: Cell<'a>,
    indices: &mut Vec<u32>,
    highlight_style: Style,
) -> (Cell<'a>, usize) {
    indices.sort_unstable();
    indices.dedup();
    let mut indices = indices.drain(..);
    let mut next_highlight_idx = indices.next().unwrap_or(u32::MAX);
    let mut span_list = Vec::new();
    let mut current_span = String::new();
    let mut current_style = Style::default();
    let mut grapheme_idx = 0u32;
    let mut width = 0;

    let spans: &[Span] = cell
        .content
        .lines
        .first()
        .map_or(&[], |line| line.spans.as_slice());
    for span in spans {
        // Nucleo indexes the first character of each grapheme.
        for grapheme in span.content.graphemes(true) {
            let style = if grapheme_idx == next_highlight_idx {
                next_highlight_idx = indices.next().unwrap_or(u32::MAX);
                span.style.patch(highlight_style)
            } else {
                span.style
            };
            if style != current_style {
                if !current_span.is_empty() {
                    span_list.push(Span::styled(current_span, current_style))
                }
                current_span = String::new();
                current_style = style;
            }
            current_span.push_str(grapheme);
            grapheme_idx += 1;
        }
        width += span.width();
    }

    span_list.push(Span::styled(current_span, current_style));
    (Cell::from(Line::from(span_list)), width)
}

#[cfg(test)]
mod tests {
    use super::{test::*, *};
    use crate::config::Config;

    #[tokio::test]
    async fn narrowing_the_picker_keeps_the_end_of_a_wide_filename() -> anyhow::Result<()> {
        let mut app = application(false)?;
        let mut picker = Picker::new(
            app.editor.redraw().clone(),
            [Column::new("path", |item: &String, _| item.as_str().into())],
            0,
            [String::from("folder/日本語/long-name.rs")],
            (),
            |_, _, _| {},
        );
        until(&mut picker, &mut app, |picker| picker.selection().is_some()).await?;
        let config = Config::default();
        for (width, height) in [(2, 2), (16, 8), (40, 8)] {
            let surface = frame_with_area(
                &mut picker,
                &mut app,
                &config,
                Rect::new(1, 1, width, height),
            );
            let text: String = surface.content.iter().map(|cell| cell.symbol()).collect();
            assert_eq!(text.contains("folder/"), width == 40);
            assert_eq!(text.contains("name.rs"), height == 8);
        }
        Ok(())
    }
}
