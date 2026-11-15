use std::cmp::min;
use stdx::rope::RopeExt as _;
use text_layout::DisplayPosition;

use editor_config::{IndentGuidesConfig, WhitespaceConfig, WhitespaceRenderValue};
use editor_core::graphemes::{render_grapheme, Grapheme};
use editor_core::highlight::OverlayHighlights;
use editor_core::line_ending::line_without_line_ending;
use editor_core::str_utils::char_to_byte_idx;
use editor_core::RopeSlice;
use ratatui_core::buffer::Buffer as Surface;
use text_layout::doc_formatter::{
    DocumentFormatter, FormattedGrapheme, GraphemeSource, TextFormat,
};
use text_layout::text_annotations::TextAnnotations;
use text_layout::visual_offset_from_block;
use theme::Style;
use theme::Theme;
use ui_core::graphics::Rect;

use crate::DecorationManager;

#[derive(Debug, PartialEq, Eq, Copy, Clone)]
pub struct LinePos {
    /// Indicates whether the given visual line
    /// is the first visual line of the given document line
    pub first_visual_line: bool,
    /// Source line beginning the display block. Folded closing-line suffixes
    /// share the header's line number, including when they wrap.
    pub doc_line: usize,
    /// Vertical offset from the top of the inner view area
    pub visual_line: u16,
    /// The given visual line is the last visual line of the document line
    pub is_last_visual_line: bool,
}

/// Paint text using resolved syntax styles at monotonically increasing character positions.
/// An empty stream uses the theme's base text style. Virtual text uses its own highlight.
#[allow(clippy::too_many_arguments)]
pub fn render_text(
    renderer: &mut TextRenderer,
    text: RopeSlice<'_>,
    anchor: usize,
    text_fmt: &TextFormat,
    text_annotations: &TextAnnotations,
    syntax_styles: impl Iterator<Item = (usize, Style)>,
    overlay_highlights: Vec<editor_core::highlight::OverlayHighlights>,
    theme: &Theme,
    mut decorations: DecorationManager,
) {
    let row_off = visual_offset_from_block(text, anchor, anchor, text_fmt, text_annotations)
        .0
        .row;

    let mut formatter =
        DocumentFormatter::new_at_prev_checkpoint(text, text_fmt, text_annotations, anchor);
    let mut syntax_styles = syntax_styles.peekable();
    let mut syntax_style = renderer.text_style;
    let mut overlay_highlighter = OverlayHighlighter::new(overlay_highlights, theme);

    let mut last_line_pos = LinePos {
        first_visual_line: false,
        doc_line: usize::MAX,
        visual_line: u16::MAX,
        is_last_visual_line: true,
    };
    let mut last_line_end = 0;
    let mut is_in_indent_area = true;
    let mut last_line_indent_level = 0;
    let mut reached_view_top = false;
    let mut trailing_line = usize::MAX;
    let mut trailing_start = 0;
    let mut tail_skip_line = usize::MAX;

    // the columns drawn (without soft wrap, lines go past them on both sides)
    let first_col = renderer.offset.col;
    let end_col = first_col.saturating_add(renderer.viewport.width as usize);

    loop {
        // Without soft wrap, the plain text left of the view and right of it (a long line) is
        // moved past without being drawn grapheme by grapheme: to the first column drawn, or to
        // the end of the line. It stops before what decorations wait for.
        if reached_view_top
            && !text_fmt.soft_wrap
            && (!renderer.draw_indent_guides
                || (!is_in_indent_area
                    && last_line_pos.visual_line
                        == formatter.next_visual_pos().row.saturating_sub(row_off) as u16))
        {
            let col = formatter.next_visual_pos().col;
            let col_limit = if col < first_col {
                first_col
            } else if col >= end_col {
                usize::MAX
            } else {
                0
            };
            if col_limit > col {
                formatter.skip_plain_text(decorations.next_anchor(), col_limit);
            }
        }
        let Some(mut grapheme) = formatter.next() else {
            break;
        };

        // skip any graphemes on visual lines before the block start
        if grapheme.visual_pos.row < row_off {
            continue;
        }
        grapheme.visual_pos.row -= row_off;
        if !reached_view_top {
            decorations.prepare_for_rendering(grapheme.char_idx);
            reached_view_top = true;
        }

        // if the end of the viewport is reached stop rendering
        if grapheme.visual_pos.row as u16 >= renderer.viewport.height + renderer.offset.row as u16 {
            last_line_pos.is_last_visual_line = last_line_pos.doc_line != grapheme.block_line_idx;
            break;
        }

        // apply decorations before rendering a new line
        if grapheme.visual_pos.row as u16 != last_line_pos.visual_line {
            if last_line_pos.doc_line == grapheme.block_line_idx {
                last_line_pos.is_last_visual_line = false;
            }

            // we initiate doc_line with usize::MAX because no file
            // can reach that size (memory allocations are limited to isize::MAX)
            // initially there is no "previous" line (so doc_line is set to usize::MAX)
            // in that case we don't need to draw indent guides/virtual text
            if last_line_pos.doc_line != usize::MAX {
                // draw indent guides for the last line
                renderer.draw_indent_guides(last_line_indent_level, last_line_pos.visual_line);
                is_in_indent_area = true;
                decorations.render_virtual_lines(renderer, last_line_pos, last_line_end)
            }
            last_line_pos = LinePos {
                first_visual_line: grapheme.block_line_idx != last_line_pos.doc_line,
                doc_line: grapheme.block_line_idx,
                visual_line: grapheme.visual_pos.row as u16,
                is_last_visual_line: true,
            };
            decorations.decorate_line(renderer, last_line_pos);
        }

        // acquire the correct grapheme style
        while syntax_styles
            .peek()
            .is_some_and(|(pos, _)| *pos <= grapheme.char_idx)
        {
            syntax_style = syntax_styles.next().unwrap().1;
        }
        if grapheme.char_idx >= overlay_highlighter.pos {
            overlay_highlighter.advance_to(grapheme.char_idx);
        }

        let grapheme_style = if let GraphemeSource::VirtualText { highlight } = grapheme.source {
            let mut style = renderer.text_style;
            if let Some(highlight) = highlight {
                style = style.patch(theme.highlight(highlight));
            }
            GraphemeStyle {
                syntax_style: style,
                overlay_style: Style::default(),
            }
        } else if matches!(grapheme.source, GraphemeSource::Conceal { .. }) {
            GraphemeStyle {
                syntax_style: renderer.text_style.patch(theme.get("ui.virtual.fold")),
                overlay_style: overlay_highlighter.style,
            }
        } else {
            GraphemeStyle {
                syntax_style,
                overlay_style: overlay_highlighter.style,
            }
        };
        decorations.decorate_grapheme(renderer, &grapheme);

        // Classify against the document line, not the visible row: a viewport
        // edge or soft wrap does not turn interior whitespace into trailing text.
        // Collapsed labels have their own text, independent of source whitespace.
        if renderer.classify_trailing && trailing_line != grapheme.line_idx {
            trailing_line = grapheme.line_idx;
            let line = line_without_line_ending(&text, trailing_line);
            let count = line
                .chars_at_char(line.len_chars())
                .reversed()
                .take_while(|ch| matches!(ch, ' ' | '\t' | '\u{00a0}' | '\u{202f}'))
                .count();
            trailing_start = text.line_to_char_idx(trailing_line) + line.len_chars() - count;
        }
        let trailing = renderer.classify_trailing
            && matches!(
                grapheme.source,
                GraphemeSource::Document { codepoints: 1.. }
            )
            && grapheme.char_idx >= trailing_start;
        let grapheme_width = renderer.draw_grapheme(
            &grapheme,
            grapheme_style,
            trailing,
            &mut last_line_indent_level,
            &mut is_in_indent_area,
            grapheme.visual_pos,
        );
        last_line_end = grapheme.visual_pos.col + grapheme_width;

        // Width-dependent decorations and annotation sessions keep the normal
        // traversal. Otherwise raw line checkpoints let us avoid formatting an
        // invisible tail while retaining all following visible document lines.
        if !text_fmt.soft_wrap
            && tail_skip_line != grapheme.line_idx
            && grapheme.visual_pos.col >= renderer.offset.col + renderer.viewport.width as usize
            && !matches!(grapheme.raw, Grapheme::Newline)
            && !grapheme.source.is_eof()
            && (!renderer.draw_indent_guides || !is_in_indent_area)
        {
            tail_skip_line = grapheme.line_idx;
            let next_line = grapheme.line_idx + 1;
            let has_next_line = next_line < text.len_lines(stdx::rope::LINE_TYPE);
            let end = if has_next_line {
                text.line_to_char_idx(next_line)
            } else {
                text.len_chars() + 1
            };
            if decorations.can_skip_unwrapped_tail(end) {
                formatter.skip_unwrapped_line_tail();
            }
        }
    }

    renderer.draw_indent_guides(last_line_indent_level, last_line_pos.visual_line);
    decorations.render_virtual_lines(renderer, last_line_pos, last_line_end)
}

// Presentation belongs to the terminal renderer; editor-config only owns policy.
#[derive(Debug)]
struct WhitespacePalette {
    space: String,
    nbsp: String,
    nnbsp: String,
    tab: String,
    newline: String,
}

impl WhitespacePalette {
    fn new(config: &WhitespaceConfig, tab_width: usize, trailing: bool) -> Self {
        let visible = |mode| {
            mode == WhitespaceRenderValue::All
                || (trailing && mode == WhitespaceRenderValue::Trailing)
        };
        let chars = &config.characters;
        let character = |mode, ch: char| {
            if visible(mode) {
                ch.to_string()
            } else {
                " ".into()
            }
        };
        Self {
            space: character(config.render.space(), chars.space),
            nbsp: character(config.render.nbsp(), chars.nbsp),
            nnbsp: character(config.render.nnbsp(), chars.nnbsp),
            tab: if visible(config.render.tab()) {
                if tab_width == 1 {
                    chars.tab.to_string()
                } else {
                    std::iter::once(chars.tab)
                        .chain(std::iter::repeat_n(chars.tabpad, tab_width - 2))
                        .chain(std::iter::once(chars.tabend.unwrap_or(chars.tabpad)))
                        .collect()
                }
            } else {
                " ".repeat(tab_width)
            },
            // Newline markers are controlled independently; a newline is not trailing whitespace.
            newline: character(config.render.newline(), chars.newline),
        }
    }
}

/// Resolved document settings needed to paint text, independent of document ownership.
pub struct RenderSettings<'a> {
    pub whitespace: &'a WhitespaceConfig,
    pub indent_guides: &'a IndentGuidesConfig,
    /// Tab width in cells. Must be nonzero.
    pub tab_width: usize,
    /// Indentation width in cells. Must be nonzero and fit in `u16`.
    pub indent_width: usize,
}

#[derive(Debug)]
pub struct TextRenderer<'a> {
    surface: &'a mut Surface,
    text_style: Style,
    whitespace_style: Style,
    trailing_whitespace_style: Style,
    trailing_whitespace: WhitespacePalette,
    classify_trailing: bool,
    indent_guide_char: String,
    indent_guide_style: Style,
    whitespace: WhitespacePalette,
    virtual_tab: String,
    indent_width: u16,
    starting_indent: usize,
    draw_indent_guides: bool,
    pub viewport: Rect,
    pub offset: DisplayPosition,
}

struct GraphemeStyle {
    syntax_style: Style,
    overlay_style: Style,
}

impl<'a> TextRenderer<'a> {
    /// Visible cells occupied by a document grapheme. Wide glyphs clipped at an
    /// edge are not painted; tabs consist of independently clipped cells.
    pub fn grapheme_area(&self, grapheme: &FormattedGrapheme) -> Option<Rect> {
        let position = grapheme.visual_pos;
        let row = position.row.checked_sub(self.offset.row)?;
        if row >= self.viewport.height as usize {
            return None;
        }
        let width = grapheme.width();
        let start = position.col.max(self.offset.col);
        let end = (position.col + width).min(self.offset.col + self.viewport.width as usize);
        if start >= end
            || (!matches!(grapheme.raw, Grapheme::Tab { .. })
                && !self.column_in_bounds(position.col, width))
        {
            return None;
        }
        Some(Rect::new(
            self.viewport.x + (start - self.offset.col) as u16,
            self.viewport.y + row as u16,
            (end - start) as u16,
            1,
        ))
    }

    pub fn new(
        surface: &'a mut Surface,
        settings: RenderSettings<'_>,
        theme: &Theme,
        offset: DisplayPosition,
        viewport: Rect,
    ) -> TextRenderer<'a> {
        let tab_width = settings.tab_width;
        let regular = WhitespacePalette::new(settings.whitespace, tab_width, false);
        let trailing_whitespace = WhitespacePalette::new(settings.whitespace, tab_width, true);

        let text_style = theme.get("ui.text");

        let indent_width = settings.indent_width as u16;

        TextRenderer {
            surface,
            indent_guide_char: settings.indent_guides.character.into(),
            whitespace: regular,
            virtual_tab: " ".repeat(tab_width),
            trailing_whitespace,
            classify_trailing: {
                let render = settings.whitespace.render;
                let modes = [render.space(), render.tab(), render.nbsp(), render.nnbsp()];
                modes.contains(&WhitespaceRenderValue::Trailing)
                    || (theme
                        .try_get_exact("ui.virtual.trailing_whitespace")
                        .is_some()
                        && modes.contains(&WhitespaceRenderValue::All))
            },
            trailing_whitespace_style: theme
                .try_get_exact("ui.virtual.trailing_whitespace")
                .unwrap_or_else(|| theme.get("ui.virtual.whitespace")),
            whitespace_style: theme.get("ui.virtual.whitespace"),
            indent_width,
            starting_indent: offset.col / indent_width as usize
                + !offset.col.is_multiple_of(indent_width as usize) as usize
                + settings.indent_guides.skip_levels as usize,
            indent_guide_style: text_style.patch(
                theme
                    .try_get("ui.virtual.indent-guide")
                    .unwrap_or_else(|| theme.get("ui.virtual.whitespace")),
            ),
            text_style,
            draw_indent_guides: settings.indent_guides.render,
            viewport,
            offset,
        }
    }
    /// Draws a single `grapheme` at the current render position with a specified `style`.
    pub fn draw_decoration_grapheme(
        &mut self,
        grapheme: Grapheme,
        mut style: Style,
        mut row: u16,
        col: u16,
    ) -> bool {
        if (row as usize) < self.offset.row
            || row >= self.viewport.height
            || col >= self.viewport.width
        {
            return false;
        }
        row -= self.offset.row as u16;
        // TODO is it correct to apply the whitspace style to all unicode white spaces?
        if grapheme.is_whitespace() {
            style = style.patch(self.whitespace_style);
        }

        let grapheme = match grapheme {
            Grapheme::Tab { width } => {
                let grapheme_tab_width = char_to_byte_idx(&self.virtual_tab, width);
                &self.virtual_tab[..grapheme_tab_width]
            }
            Grapheme::Other { ref g } if g == "\u{00A0}" => " ",
            Grapheme::Other { ref g } => g,
            Grapheme::Newline => " ",
        };

        let grapheme = render_grapheme(grapheme);
        self.surface.set_string(
            self.viewport.x + col,
            self.viewport.y + row,
            &grapheme,
            style,
        );
        true
    }

    /// Draws a single `grapheme` at the current render position with a specified `style`.
    fn draw_grapheme(
        &mut self,
        grapheme: &FormattedGrapheme,
        grapheme_style: GraphemeStyle,
        trailing: bool,
        last_indent_level: &mut usize,
        is_in_indent_area: &mut bool,
        mut position: DisplayPosition,
    ) -> usize {
        if position.row < self.offset.row {
            return 0;
        }
        position.row -= self.offset.row;
        let cut_off_start = self.offset.col.saturating_sub(position.col);
        let is_whitespace = grapheme.is_whitespace();
        let is_virtual = grapheme.is_virtual();
        let trailing = trailing && is_whitespace && !matches!(grapheme.raw, Grapheme::Newline);

        // TODO is it correct to apply the whitespace style to all unicode white spaces?
        let mut style = grapheme_style.syntax_style;
        if is_whitespace {
            style = style.patch(if trailing {
                self.trailing_whitespace_style
            } else {
                self.whitespace_style
            });
        }
        style = style.patch(grapheme_style.overlay_style);

        let width = grapheme.width();
        let mut is_tab = false;
        let palette = if trailing {
            &self.trailing_whitespace
        } else {
            &self.whitespace
        };
        let mut shortened_tab = String::new();
        let grapheme = match grapheme.raw {
            Grapheme::Tab { width } => {
                is_tab = true;
                let tab = if is_virtual {
                    &self.virtual_tab
                } else {
                    &palette.tab
                };
                let grapheme_tab_width = char_to_byte_idx(tab, width);
                let prefix = &tab[..grapheme_tab_width];
                // Tabs starting between tab stops have fewer cells. Keep the
                // end marker at the actual stop rather than clipping it away.
                if width > 1
                    && let Some(end) = tab.chars().next_back()
                    && !prefix.ends_with(end)
                {
                    shortened_tab.push_str(&prefix[..char_to_byte_idx(prefix, width - 1)]);
                    shortened_tab.push(end);
                    shortened_tab.as_str()
                } else {
                    prefix
                }
            }
            Grapheme::Other { ref g }
                if is_virtual && matches!(&**g, " " | "\u{00A0}" | "\u{202F}") =>
            {
                " "
            }
            // TODO special rendering for other whitespaces?
            Grapheme::Other { ref g } if g == " " && !grapheme.source.is_eof() => &palette.space,
            Grapheme::Other { ref g } if g == "\u{00A0}" => &palette.nbsp,
            Grapheme::Other { ref g } if g == "\u{202F}" => &palette.nnbsp,
            Grapheme::Other { ref g } => g,
            Grapheme::Newline => &self.whitespace.newline,
        };

        let in_bounds = self.column_in_bounds(position.col, width);

        if in_bounds {
            let grapheme = render_grapheme(grapheme);
            let x = self.viewport.x + (position.col - self.offset.col) as u16;
            let y = self.viewport.y + position.row as u16;
            if is_tab || (is_whitespace && grapheme == " ") {
                // Tabs occupy independent cells so highlights cover every pad.
                // Hidden whitespace also preserves any glyph under the text.
                Self::draw_whitespace(
                    self.surface,
                    x,
                    y,
                    &grapheme,
                    style,
                    grapheme_style.overlay_style,
                );
            } else {
                self.surface.set_grapheme(x, y, &grapheme, width, style);
            }
        } else if is_tab && position.col < self.offset.col + self.viewport.width as usize {
            // Tabs are individual cells, so either edge can clip their marker/padding.
            let start = cut_off_start.min(width);
            let end = width
                .min((self.offset.col + self.viewport.width as usize).saturating_sub(position.col));
            if start < end {
                let from = char_to_byte_idx(grapheme, start);
                let to = char_to_byte_idx(grapheme, end);
                let grapheme = render_grapheme(&grapheme[from..to]);
                Self::draw_whitespace(
                    self.surface,
                    self.viewport.x + position.col.saturating_sub(self.offset.col) as u16,
                    self.viewport.y + position.row as u16,
                    &grapheme,
                    style,
                    grapheme_style.overlay_style,
                );
            }
        } else if cut_off_start != 0 && cut_off_start < width {
            // partially on screen
            let rect = Rect::new(
                self.viewport.x,
                self.viewport.y + position.row as u16,
                (width - cut_off_start) as u16,
                1,
            );
            self.surface.set_style(rect, style);
        }
        if *is_in_indent_area && !is_whitespace {
            *last_indent_level = position.col;
            *is_in_indent_area = false;
        }

        width
    }

    fn draw_whitespace(
        surface: &mut Surface,
        x: u16,
        y: u16,
        whitespace: &str,
        style: Style,
        overlay: Style,
    ) {
        for (offset, ch) in whitespace.chars().enumerate() {
            let cell = &mut surface[(x + offset as u16, y)];
            if ch == ' ' && cell.symbol() != " " {
                // Hidden whitespace lets underlays such as ruler glyphs show
                // through. Keep their foreground unless a cursor/selection
                // explicitly overrides it, and still apply background highlights.
                cell.set_style(Style {
                    fg: overlay.fg,
                    ..style
                });
            } else {
                cell.set_char(ch).set_style(style);
            }
        }
    }

    pub fn column_in_bounds(&self, colum: usize, width: usize) -> bool {
        self.offset.col <= colum && colum + width <= self.offset.col + self.viewport.width as usize
    }

    /// Overlay indentation guides ontop of a rendered line
    /// The indentation level is computed in `draw_lines`.
    /// Therefore this function must always be called afterwards.
    fn draw_indent_guides(&mut self, indent_level: usize, mut row: u16) {
        if !self.draw_indent_guides || self.offset.row > row as usize {
            return;
        }
        row -= self.offset.row as u16;

        // Don't draw indent guides outside of view
        let end_indent = min(
            indent_level,
            // Add indent_width - 1 to round up, since the first visible
            // indent might be a bit after offset.col
            self.offset.col + self.viewport.width as usize + (self.indent_width as usize - 1),
        ) / self.indent_width as usize;

        for i in self.starting_indent..end_indent {
            let x = (self.viewport.x as usize + (i * self.indent_width as usize) - self.offset.col)
                as u16;
            let y = self.viewport.y + row;
            debug_assert!(self.surface.area.contains((x, y).into()));
            self.surface
                .set_string(x, y, &self.indent_guide_char, self.indent_guide_style);
        }
    }

    pub fn set_string(&mut self, x: u16, y: u16, string: &str, style: Style) {
        if (y as usize) < self.offset.row {
            return;
        }
        let y = y - self.offset.row as u16;
        self.surface
            .set_string(x, y + self.viewport.y, string, style)
    }

    pub fn set_stringn(&mut self, x: u16, y: u16, string: &str, width: usize, style: Style) {
        if (y as usize) < self.offset.row {
            return;
        }
        let y = y - self.offset.row as u16;
        self.surface
            .set_stringn(x, y + self.viewport.y, string, width, style);
    }

    /// Sets the style of an area **within the text viewport* this accounts
    /// both for the renderers vertical offset and its viewport
    pub fn set_style(&mut self, mut area: Rect, style: Style) {
        let offset = self.offset.row as u16;
        if area.y < offset {
            area.height = area.height.saturating_sub(offset - area.y);
            area.y = offset;
        }
        area.y = area.y - offset + self.viewport.y;
        self.surface.set_style(area, style);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_string_truncated(
        &mut self,
        x: u16,
        y: u16,
        string: &str,
        width: usize,
        style: impl Fn(usize) -> Style, // Map a grapheme's string offset to a style
        ellipsis: bool,
        truncate_start: bool,
    ) -> (u16, u16) {
        if (y as usize) < self.offset.row {
            return (x, y);
        }
        let y = y - self.offset.row as u16;
        self.surface.set_string_truncated(
            x,
            y + self.viewport.y,
            string,
            width,
            style,
            ellipsis,
            truncate_start,
        )
    }
}

struct OverlayHighlighter<'t> {
    inner: editor_core::highlight::OverlayHighlighter,
    pos: usize,
    theme: &'t Theme,
    style: Style,
}

impl<'t> OverlayHighlighter<'t> {
    fn new(overlays: Vec<OverlayHighlights>, theme: &'t Theme) -> Self {
        let inner = editor_core::highlight::OverlayHighlighter::new(overlays);
        let mut highlighter = Self {
            inner,
            pos: 0,
            theme,
            style: Style::default(),
        };
        highlighter.update_pos();
        highlighter
    }

    fn update_pos(&mut self) {
        self.pos = self.inner.next_event_offset();
    }

    fn advance_to(&mut self, pos: usize) {
        self.style = self
            .inner
            .advance_to(pos)
            .fold(Style::default(), |acc, highlight| {
                acc.patch(self.theme.highlight(highlight))
            });
        self.update_pos();
    }
}
use ui_core::buffer::BufferExt as _;

#[cfg(test)]
mod whitespace_tests {
    use super::*;
    use editor_core::Rope;
    use ratatui_core::style::Color;

    #[test]
    fn control_text_renders_as_visible_cells() {
        let surface = render("a\x01\x1b\x7f\u{80}b", "", 20, false, 0);
        let text: String = (0..6).map(|x| surface[(x, 0)].symbol()).collect();
        assert_eq!(text, "a����b");
    }

    #[test]
    fn controls_keep_their_positions_when_horizontally_clipped() {
        let text = "prefix\0\x1b\x7f\u{80}tail";
        assert_eq!(row(&render(text, "", 4, false, 6), 0), "����");
        assert_eq!(row(&render(text, "", 4, false, 10), 0), "tail");
    }

    #[test]
    fn virtual_controls_render_as_visible_cells() {
        use text_layout::text_annotations::InlineAnnotation;
        let annotations = [InlineAnnotation::new(1, "\x1b\u{80}")];
        let surface = render_with_annotations("ab", "", 4, false, 0, &annotations);
        assert_eq!(row(&surface, 0), "a��b");
    }

    #[test]
    fn collapsed_label_clipping_matches_visible_document_graphemes() {
        use text_layout::text_annotations::Conceal;
        let conceals = [Conceal::new(9..15).with_text("界e\u{301} 😀 label")];
        let mut annotations = TextAnnotations::default();
        annotations.set_conceals(&conceals);
        for wrap in [false, true] {
            for width in [4, 12, 20] {
                for offset in [0, 2, 3, 5, 8] {
                    let folded = render_with_layout_annotations(
                        "before\na[hidden]tail\nnext",
                        "",
                        width,
                        wrap,
                        offset,
                        &annotations,
                        true,
                    );
                    let plain = render(
                        "before\na[界e\u{301} 😀 label]tail\nnext",
                        "",
                        width,
                        wrap,
                        offset,
                    );
                    assert_eq!(folded, plain, "width={width}, offset={offset}, wrap={wrap}");
                }
            }
        }
    }

    #[test]
    fn collapsed_label_spaces_do_not_inherit_source_trailing_whitespace() {
        use text_layout::text_annotations::Conceal;
        for (text, range, visible) in [
            ("header\nhidden\nlast\nnext", 6..18, "headertwo words\nnext"),
            ("a    \nnext", 1..4, "atwo words \nnext"),
        ] {
            let folds = [Conceal::new(range).with_text("two words")];
            let mut annotations = TextAnnotations::default();
            annotations.set_conceals(&folds);
            for mode in ["trailing", "all"] {
                let settings = format!("[whitespace]\nrender = '{mode}'");
                for (width, wrap) in [(12, true), (20, false)] {
                    let folded = render_with_layout_annotations(
                        text,
                        &settings,
                        width,
                        wrap,
                        0,
                        &annotations,
                        true,
                    );
                    let plain = render(visible, &settings, width, wrap, 0);
                    assert_eq!(folded, plain, "text={text:?}, mode={mode}, wrap={wrap}");
                }
            }
        }
    }

    #[test]
    fn tab_end_marks_the_last_cell_and_preserves_single_cell_tabs() {
        let mut config = WhitespaceConfig {
            render: editor_config::WhitespaceRender::Basic(WhitespaceRenderValue::All),
            ..WhitespaceConfig::default()
        };
        config.characters.tabpad = '·';
        config.characters.tabend = Some('←');
        assert_eq!(WhitespacePalette::new(&config, 4, false).tab, "→··←");
        assert_eq!(WhitespacePalette::new(&config, 1, false).tab, "→");
        config.characters.tabend = None;
        assert_eq!(WhitespacePalette::new(&config, 4, false).tab, "→···");
    }

    #[test]
    fn tab_end_follows_actual_tab_stops_and_viewport_clipping() {
        let settings = "[whitespace]\nrender = 'all'\n[whitespace.characters]\ntabend = '←'";
        let surface = render("\tX\nx\tX\nxx\tX\nxxx\tX", settings, 16, false, 0);
        for (row, expected) in ["→··←X", "x→·←X", "xx→←X", "xxx→X"].into_iter().enumerate()
        {
            let actual: String = (0..5)
                .map(|col| surface[(col, row as u16)].symbol())
                .collect();
            assert_eq!(actual, expected, "row {row}");
        }
        let clipped = render("x\tX", settings, 3, false, 0);
        let actual: String = (0..3).map(|col| clipped[(col, 0)].symbol()).collect();
        assert_eq!(actual, "x→·");
        let scrolled = render("x\tX", settings, 10, false, 2);
        let actual: String = (0..3).map(|col| scrolled[(col, 0)].symbol()).collect();
        assert_eq!(actual, "·←X");
    }

    fn render(text: &str, settings: &str, width: u16, wrap: bool, offset: usize) -> Surface {
        render_with_annotations(text, settings, width, wrap, offset, &[])
    }

    fn render_with_annotations(
        text: &str,
        settings: &str,
        width: u16,
        wrap: bool,
        offset: usize,
        inline: &[text_layout::text_annotations::InlineAnnotation],
    ) -> Surface {
        let mut annotations = TextAnnotations::default();
        annotations.add_inline_annotations(inline, None);
        render_with_layout_annotations(text, settings, width, wrap, offset, &annotations, true)
    }

    struct RequireFullTraversal;
    impl crate::Decoration for RequireFullTraversal {}

    fn render_with_layout_annotations(
        text: &str,
        settings: &str,
        width: u16,
        wrap: bool,
        offset: usize,
        annotations: &TextAnnotations,
        allow_skip: bool,
    ) -> Surface {
        let mut config: editor_config::Config = toml::from_str(settings).unwrap();
        config.soft_wrap.enable = Some(wrap);
        config.soft_wrap.wrap_indicator = Some(String::new());
        config.soft_wrap.max_wrap = Some(0);
        config.whitespace.characters.tabpad = '·';
        let text = Rope::from_str(text);
        let theme = Theme::from(toml::from_str::<toml::Value>(
            "\"ui.virtual.whitespace\" = { fg = 'blue' }\n\"ui.virtual.trailing_whitespace\" = { fg = 'red' }",
        ).unwrap());
        let viewport = Rect::new(0, 0, width, 8);
        let mut surface = Surface::empty(viewport);
        let mut renderer = TextRenderer::new(
            &mut surface,
            RenderSettings {
                whitespace: &config.whitespace,
                indent_guides: &config.indent_guides,
                tab_width: 4,
                indent_width: 4,
            },
            &theme,
            DisplayPosition::new(0, offset),
            viewport,
        );
        let mut decorations = DecorationManager::default();
        if !allow_skip {
            decorations.add_decoration(RequireFullTraversal);
        }
        render_text(
            &mut renderer,
            text.slice(..),
            0,
            &TextFormat {
                soft_wrap: wrap && width > 10,
                viewport_width: width,
                max_wrap: 0,
                max_indent_retain: 40.min(width * 2 / 5),
                ..TextFormat::default()
            },
            annotations,
            std::iter::empty(),
            vec![],
            &theme,
            decorations,
        );
        surface
    }

    fn row(surface: &Surface, y: u16) -> String {
        (0..surface.area.width)
            .map(|x| surface[(x, y)].symbol())
            .collect()
    }

    #[test]
    fn invisible_tails_match_full_traversal_and_keep_following_lines() {
        let unicode = "\t界e\u{301}\u{80} ".repeat(150);
        for text in [
            format!("{}\nfollowing\nlast", "x".repeat(10_000)),
            format!("  {unicode}\r\n  next\tline\r\nend"),
            format!("{}\nnext", " ".repeat(1_000)),
            format!("prefix{}", "\t ".repeat(1_000)),
        ] {
            for settings in [
                "",
                "[whitespace]\nrender = 'trailing'",
                "[indent-guides]\nrender = true",
            ] {
                for offset in [0, 7, 101] {
                    for wrap in [false, true] {
                        let annotations = TextAnnotations::default();
                        let actual = render_with_layout_annotations(
                            &text,
                            settings,
                            19,
                            wrap,
                            offset,
                            &annotations,
                            true,
                        );
                        let reference = render_with_layout_annotations(
                            &text,
                            settings,
                            19,
                            wrap,
                            offset,
                            &annotations,
                            false,
                        );
                        assert_eq!(
                            actual, reference,
                            "offset={offset}, wrap={wrap}, settings={settings}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn skipped_styles_resume_correctly_and_pending_offscreen_hooks_are_preserved() {
        use std::cell::Cell;
        struct Anchor<'a> {
            enabled: bool,
            seen: &'a Cell<Option<usize>>,
        }
        impl crate::Decoration for Anchor<'_> {
            fn can_skip_unwrapped_tail(&self) -> bool {
                true
            }
            fn reset_pos(&mut self, _: usize) -> usize {
                if self.enabled {
                    200
                } else {
                    usize::MAX
                }
            }
            fn decorate_grapheme(&mut self, _: &mut TextRenderer, g: &FormattedGrapheme) -> usize {
                self.seen.set(Some(g.visual_pos.col));
                usize::MAX
            }
        }
        let text = Rope::from_str(&format!("{}\nfollowing", "x".repeat(1_000)));
        let theme = Theme::from(
            toml::from_str::<toml::Value>("'ui.selection' = { bg = 'yellow' }").unwrap(),
        );
        let config = editor_config::Config::default();
        for anchored in [false, true] {
            let draw = |skip: bool| {
                let seen = Cell::new(None);
                let viewport = Rect::new(0, 0, 12, 3);
                let mut surface = Surface::empty(viewport);
                let mut renderer = TextRenderer::new(
                    &mut surface,
                    RenderSettings {
                        whitespace: &config.whitespace,
                        indent_guides: &config.indent_guides,
                        tab_width: 4,
                        indent_width: 4,
                    },
                    &theme,
                    DisplayPosition::default(),
                    viewport,
                );
                let mut decorations = DecorationManager::default();
                decorations.add_decoration(Anchor {
                    enabled: anchored,
                    seen: &seen,
                });
                if !skip {
                    decorations.add_decoration(RequireFullTraversal);
                }
                render_text(
                    &mut renderer,
                    text.slice(..),
                    0,
                    &TextFormat::default(),
                    &TextAnnotations::default(),
                    [
                        (0, Style::default().fg(theme::Color::Red)),
                        (400, Style::default().fg(theme::Color::Green)),
                        (1001, Style::default().fg(theme::Color::Blue)),
                    ]
                    .into_iter(),
                    vec![OverlayHighlights::Homogeneous {
                        highlight: theme.find_highlight_exact("ui.selection").unwrap(),
                        ranges: std::iter::once(999..1003).collect(),
                    }],
                    &theme,
                    decorations,
                );
                assert_eq!(seen.get(), anchored.then_some(200));
                assert_eq!(surface[(0, 1)].fg, Color::Blue);
                assert_eq!(surface[(0, 1)].bg, Color::Yellow);
                surface
            };
            assert_eq!(draw(true), draw(false));
        }
    }

    #[test]
    fn line_end_hooks_and_width_decorations_keep_exact_geometry() {
        use std::{cell::RefCell, rc::Rc};

        struct EndGeometry {
            anchor: usize,
            width_dependent: bool,
            hooks: Rc<RefCell<Vec<(usize, usize)>>>,
            widths: Rc<RefCell<Vec<usize>>>,
        }
        impl crate::Decoration for EndGeometry {
            fn can_skip_unwrapped_tail(&self) -> bool {
                !self.width_dependent
            }
            fn reset_pos(&mut self, _: usize) -> usize {
                self.anchor
            }
            fn decorate_grapheme(&mut self, _: &mut TextRenderer, g: &FormattedGrapheme) -> usize {
                self.hooks.borrow_mut().push((g.char_idx, g.visual_pos.col));
                usize::MAX
            }
            fn render_virt_lines(
                &mut self,
                _: &mut TextRenderer,
                _: crate::LinePos,
                offset: DisplayPosition,
            ) -> DisplayPosition {
                if self.width_dependent {
                    self.widths.borrow_mut().push(offset.col);
                }
                DisplayPosition::default()
            }
        }

        let first = format!("{}\t界", "x".repeat(1_000));
        let end = first.chars().count();
        let config = editor_config::Config::default();
        let theme = Theme::default();
        for ending in ["", "\n", "\r\n"] {
            let source = if ending.is_empty() {
                first.clone()
            } else {
                format!("{first}{ending}following")
            };
            let text = Rope::from_str(&source);
            for width_dependent in [false, true] {
                for offset in [0, 7, 101] {
                    let draw = |force_slow| {
                        let hooks = Rc::new(RefCell::new(Vec::new()));
                        let widths = Rc::new(RefCell::new(Vec::new()));
                        let viewport = Rect::new(0, 0, 19, 3);
                        let mut surface = Surface::empty(viewport);
                        let mut renderer = TextRenderer::new(
                            &mut surface,
                            RenderSettings {
                                whitespace: &config.whitespace,
                                indent_guides: &config.indent_guides,
                                tab_width: 4,
                                indent_width: 4,
                            },
                            &theme,
                            DisplayPosition::new(0, offset),
                            viewport,
                        );
                        let mut decorations = DecorationManager::default();
                        decorations.add_decoration(EndGeometry {
                            anchor: if width_dependent { usize::MAX } else { end },
                            width_dependent,
                            hooks: hooks.clone(),
                            widths: widths.clone(),
                        });
                        if force_slow {
                            decorations.add_decoration(RequireFullTraversal);
                        }
                        render_text(
                            &mut renderer,
                            text.slice(..),
                            0,
                            &TextFormat::default(),
                            &TextAnnotations::default(),
                            std::iter::empty(),
                            vec![],
                            &theme,
                            decorations,
                        );
                        let hooks = hooks.borrow().clone();
                        let widths = widths.borrow().clone();
                        if width_dependent {
                            // The newline or synthetic EOF occupies one more cell.
                            assert_eq!(widths[0], 1_007);
                        } else {
                            assert_eq!(hooks, vec![(end, 1_006)]);
                        }
                        (surface, hooks, widths)
                    };
                    assert_eq!(draw(false), draw(true));
                }
            }
        }
    }

    #[test]
    fn tail_skipping_preserves_standalone_controls_and_unicode_separators() {
        for separator in [
            "\r", "\u{85}", "\u{2028}", "\u{2029}", "\x0b", "\x0c", "\0", "\x1b", "\x7f",
        ] {
            let text = format!(
                "{}{separator}{}\nfollowing",
                "x".repeat(1_000),
                "y".repeat(1_000)
            );
            for offset in [0, 7, 101] {
                let annotations = TextAnnotations::default();
                assert_eq!(
                    render_with_layout_annotations(
                        &text,
                        "",
                        19,
                        false,
                        offset,
                        &annotations,
                        true
                    ),
                    render_with_layout_annotations(
                        &text,
                        "",
                        19,
                        false,
                        offset,
                        &annotations,
                        false
                    ),
                    "separator={separator:?}, offset={offset}",
                );
            }
        }
    }

    #[test]
    fn annotated_tails_keep_virtual_lines_overlays_and_folded_suffixes() {
        use text_layout::text_annotations::{Conceal, InlineAnnotation, Overlay};
        let text = format!("{}\nfolded body\nclosing\nfollowing", "x".repeat(200));
        let inline = [InlineAnnotation::new(150, "virtual\nline")];
        let overlays = [Overlay::new(160, "界")];
        let conceals = [Conceal::new(180..220)];
        #[derive(Clone)]
        struct ExtraLine;
        impl text_layout::text_annotations::LineAnnotation for ExtraLine {
            fn insert_virtual_lines(
                &mut self,
                _: usize,
                _: DisplayPosition,
                _: usize,
            ) -> DisplayPosition {
                DisplayPosition::new(1, 0)
            }
        }
        for kind in 0..4 {
            let mut annotations = TextAnnotations::default();
            match kind {
                0 => {
                    annotations.add_inline_annotations(&inline, None);
                }
                1 => {
                    annotations.add_overlay(&overlays, None);
                }
                2 => annotations.set_conceals(&conceals),
                _ => {
                    annotations.add_line_annotation(ExtraLine);
                }
            }
            for offset in [0, 150] {
                assert_eq!(
                    render_with_layout_annotations(
                        &text,
                        "",
                        19,
                        false,
                        offset,
                        &annotations,
                        true
                    ),
                    render_with_layout_annotations(
                        &text,
                        "",
                        19,
                        false,
                        offset,
                        &annotations,
                        false
                    ),
                    "kind={kind}, offset={offset}",
                );
            }
        }
    }

    #[test]
    fn syntax_styles_follow_character_positions_through_virtual_text_and_clipping() {
        use text_layout::text_annotations::InlineAnnotation;
        let text = Rope::from_str("é界x");
        let config = editor_config::Config::default();
        let theme = Theme::from(toml::from_str::<toml::Value>("\"ui.text\" = \"white\"").unwrap());
        let viewport = Rect::new(0, 0, 12, 1);
        let mut surface = Surface::empty(viewport);
        let mut renderer = TextRenderer::new(
            &mut surface,
            RenderSettings {
                whitespace: &config.whitespace,
                indent_guides: &config.indent_guides,
                tab_width: 4,
                indent_width: 4,
            },
            &theme,
            DisplayPosition::new(0, 1),
            viewport,
        );
        let inline = [InlineAnnotation::new(1, "hint")];
        let mut annotations = TextAnnotations::default();
        annotations.add_inline_annotations(&inline, None);
        let style = |color| Style::default().fg(color);
        render_text(
            &mut renderer,
            text.slice(..),
            0,
            &TextFormat::default(),
            &annotations,
            [
                (0, style(theme::Color::Red)),
                (1, style(theme::Color::Blue)),
                (2, style(theme::Color::Green)),
            ]
            .into_iter(),
            vec![],
            &theme,
            DecorationManager::default(),
        );
        assert_eq!(row(&surface, 0), "hint界 x     ");
        assert_eq!(surface[(0, 0)].fg, Color::White);
        assert_eq!(surface[(4, 0)].fg, Color::Blue);
        assert_eq!(surface[(6, 0)].fg, Color::Green);
    }

    #[test]
    fn trailing_spaces_and_unicode_before_crlf_and_eof() {
        for settings in ["", "[whitespace]\nrender = 'trailing'"] {
            let surface = render("a b \u{00a0}\u{202f}\r\nc ", settings, 12, false, 0);
            assert_eq!(row(&surface, 0), "a b·⍽␣      ");
            assert_eq!(row(&surface, 1), "c·          ");
            assert_eq!(surface[(1, 0)].fg, Color::Blue);
            assert_eq!(surface[(3, 0)].fg, Color::Red);
            // The formatter's synthetic EOF space must stay invisible.
            assert_eq!(surface[(2, 1)].symbol(), " ");
        }
    }

    #[test]
    fn trailing_modes_remain_independent() {
        let surface = render(
            "a b\t \n",
            "[whitespace.render]\nspace = 'all'\ntab = 'trailing'\nnewline = 'all'",
            12,
            false,
            0,
        );
        assert_eq!(row(&surface, 0), "a·b→·⏎      ");
        let hidden = render("a \t\u{00a0}\n", "[whitespace.render]\nspace = 'trailing'\ntab = 'none'\nnbsp = 'none'\nnewline = 'trailing'", 12, false, 0);
        assert_eq!(row(&hidden, 0), "a·          ");
    }

    #[test]
    fn viewport_edge_does_not_make_interior_whitespace_trailing() {
        let surface = render("ab   z  ", "[whitespace]\nrender = 'trailing'", 5, false, 0);
        assert_eq!(row(&surface, 0), "ab   ");
        let scrolled = render("ab   z  ", "[whitespace]\nrender = 'trailing'", 5, false, 3);
        assert_eq!(row(&scrolled, 0), "  z··");
    }

    #[test]
    fn clipped_tabs_keep_their_actual_expansion_and_style() {
        let surface = render("a\t\t", "[whitespace]\nrender = 'trailing'", 5, false, 2);
        assert_eq!(row(&surface, 0), "··→··");
        for x in 0..5 {
            assert_eq!(surface[(x, 0)].fg, Color::Red);
        }
    }

    #[test]
    fn virtual_text_does_not_change_trailing_classification() {
        use text_layout::text_annotations::InlineAnnotation;
        let surface = render_with_annotations(
            "a  ",
            "[whitespace]\nrender = 'trailing'",
            12,
            false,
            0,
            &[InlineAnnotation::new(2, "hint ")],
        );
        assert_eq!(row(&surface, 0), "a·hint ·    ");
        assert_eq!(surface[(6, 0)].symbol(), " ");
        assert_eq!(surface[(7, 0)].fg, Color::Red);
    }

    #[test]
    fn soft_wrap_uses_the_document_line_end() {
        // Document::text_format enables soft wrap only for widths above ten.
        let surface = render(
            "abcdefghij   z  ",
            "[whitespace]\nrender = 'trailing'",
            12,
            true,
            0,
        );
        assert_eq!(row(&surface, 0), "abcdefghij  ");
        assert_eq!(row(&surface, 1), " z··        ");
        let trailing_run = render(
            "abcdefghij    ",
            "[whitespace]\nrender = 'trailing'",
            12,
            true,
            0,
        );
        assert_eq!(row(&trailing_run, 0), "abcdefghij··");
        assert_eq!(row(&trailing_run, 1), "··          ");
    }
}
