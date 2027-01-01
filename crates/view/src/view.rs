mod jumps;
mod layout;

pub use jumps::JumpList;
pub(crate) use jumps::JUMP_LIST_CAPACITY;
pub use layout::ViewLayout;

use crate::{
    align_view,
    annotations::diagnostics::{prepare_inline_diagnostics, InlineDiagnostics},
    document::{DocumentColorSwatches, DocumentInlayHints, PresentedDocument},
    features::diagnostics::DiagnosticsHandler,
    graphics::{Rect, RectExt as _},
    Align, Document, DocumentId, ViewId,
};
use editor_config::{GutterConfig, GutterType};
use editor_core::Selection;
use std::fmt;
use stdx::rope::RopeExt as _;
use text_layout::{
    char_idx_at_visual_offset,
    doc_formatter::TextFormat,
    text_annotations::TextAnnotations,
    visual_offset_from_anchor, visual_offset_from_block, DisplayPosition,
    VisualOffsetError::{PosAfterMaxRow, PosBeforeAnchorRow},
};
use theme::Theme;

#[derive(Clone, Debug, PartialEq, Eq, Copy, Default)]
pub struct ViewPosition {
    pub anchor: usize,
    pub horizontal_offset: usize,
    pub vertical_offset: usize,
}

#[derive(Clone)]
pub struct View {
    pub id: ViewId,
    pub area: Rect,
    pub(crate) doc: DocumentId,
    binding_revision: u64,
    pub jumps: JumpList,
    // Accessed buffers, newest last.
    recently_accessed: Vec<DocumentId>,
    // Keep both entries so navigating to the newest still leaves an alternate.
    recently_modified: [Option<DocumentId>; 2],
    /// all gutter-related configuration settings, used primarily for gutter rendering
    pub gutters: GutterConfig,
    // HACKS: there should really only be a global diagnostics handler (the
    // non-focused views should just not have different handling for the cursor
    // line). For that we would need accces to editor everywhere (we want to use
    // the positioning code) so this can only happen by refactoring View and
    // Document into entity component like structure. That is a huge refactor
    // left to future work. For now we treat all views as focused and give them
    // each their own handler.
    pub diagnostics_handler: DiagnosticsHandler,
}

impl fmt::Debug for View {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("View")
            .field("id", &self.id)
            .field("area", &self.area)
            .field("doc", &self.doc)
            .finish()
    }
}

impl View {
    pub fn new(doc: DocumentId, gutters: GutterConfig, redraw: event::Redraw) -> Self {
        Self {
            id: ViewId::default(),
            doc,
            binding_revision: 0,
            area: Rect::default(), // will get calculated upon inserting into tree
            jumps: JumpList::new((doc, Selection::point(0))), // TODO: use actual sel
            recently_accessed: Vec::new(),
            recently_modified: [None, None],
            gutters,
            diagnostics_handler: DiagnosticsHandler::new(redraw),
        }
    }

    /// The document currently displayed in this view.
    /// Rebind it through [`crate::Editor::switch`] so selection state is initialized.
    pub fn document_id(&self) -> DocumentId {
        self.doc
    }

    pub(crate) fn record_document_access(&mut self, modified: bool) {
        self.recently_accessed.retain(|&id| id != self.doc);
        self.recently_accessed.push(self.doc);
        if modified && self.recently_modified[0] != Some(self.doc) {
            self.recently_modified = [Some(self.doc), self.recently_modified[0]];
        }
    }

    pub fn pop_last_accessed_document(&mut self) -> Option<DocumentId> {
        self.recently_accessed.pop()
    }

    pub fn last_modified_document(&self) -> Option<DocumentId> {
        self.recently_modified
            .into_iter()
            .flatten()
            .find(|&id| id != self.doc)
    }

    /// Changes whenever this split is rebound, including switching away and back.
    pub fn binding_revision(&self) -> u64 {
        self.binding_revision
    }

    pub(crate) fn bind_document(&mut self, document: DocumentId) {
        if self.doc != document {
            self.binding_revision = self
                .binding_revision
                .checked_add(1)
                .expect("view revision exhausted");
            self.doc = document;
        }
    }

    /// The view's content, excluding its statusline but including breadcrumbs and gutters.
    pub fn content_area(&self, doc: &Document) -> Rect {
        self.area
            .clip_bottom(u16::from(!doc.config.load().statusline.global))
    }

    pub fn statusline_area(&self, doc: &Document) -> Rect {
        let content = self.content_area(doc);
        Rect::new(
            self.area.x,
            content.bottom(),
            self.area.width,
            self.area.height - content.height,
        )
    }

    pub fn inner_area(&self, doc: &Document) -> Rect {
        self.text_viewport(doc.into())
    }

    pub fn inner_height(&self, doc: &Document) -> usize {
        self.text_rows(doc).height.into()
    }

    fn text_rows(&self, doc: &Document) -> Rect {
        self.content_area(doc)
            .clip_top(u16::from(doc.breadcrumb_enabled()))
    }

    fn text_viewport(&self, doc: PresentedDocument<'_>) -> Rect {
        self.text_rows(doc.source())
            .clip_left(self.gutter_offset_presented(doc))
    }

    pub fn gutters(&self) -> &[GutterType] {
        &self.gutters.layout
    }

    pub fn gutters_for(&self, doc: &Document) -> &[GutterType] {
        if doc.review().is_some() {
            &[
                GutterType::LineNumbers,
                GutterType::Spacer,
                GutterType::Diff,
                GutterType::Spacer,
            ]
        } else {
            self.gutters()
        }
    }

    pub fn gutter_offset(&self, doc: &Document) -> u16 {
        self.gutter_offset_presented(doc.into())
    }

    pub fn offset_coords_to_in_view(
        &self,
        doc: &Document,
        scrolloff: usize,
    ) -> Option<ViewPosition> {
        self.offset_coords_to_in_view_center::<false>(doc, scrolloff)
    }

    pub fn offset_coords_to_in_view_center<const CENTERING: bool>(
        &self,
        doc: &Document,
        scrolloff: usize,
    ) -> Option<ViewPosition> {
        let view_offset = doc.get_view_offset(self.id)?;
        let layout = self.layout(doc, None);
        let doc_text = layout.text;
        let viewport = layout.viewport;
        let vertical_viewport_end = view_offset.vertical_offset + viewport.height as usize;
        let text_fmt = &layout.format;
        let annotations = &layout.annotations;

        let (scrolloff_top, scrolloff_bottom) = if CENTERING {
            (0, 0)
        } else {
            (
                // - 1 from the top so we have at least one gap in the middle.
                scrolloff.min(viewport.height.saturating_sub(1) as usize / 2),
                scrolloff.min(viewport.height as usize / 2),
            )
        };
        let (scrolloff_left, scrolloff_right) = if CENTERING {
            (0, 0)
        } else {
            (
                // - 1 from the left so we have at least one gap in the middle.
                scrolloff.min(viewport.width.saturating_sub(1) as usize / 2),
                scrolloff.min(viewport.width as usize / 2),
            )
        };

        let cursor = doc.selection(self.id).primary().cursor(doc_text);
        let mut offset = view_offset;
        let off = visual_offset_from_anchor(
            doc_text,
            offset.anchor,
            cursor,
            text_fmt,
            annotations,
            vertical_viewport_end,
        );

        let (new_anchor, at_top) = match off {
            Ok((visual_pos, _)) if visual_pos.row < scrolloff_top + offset.vertical_offset => {
                if CENTERING {
                    // cursor out of view
                    return None;
                }
                (true, true)
            }
            Ok((visual_pos, _)) if visual_pos.row + scrolloff_bottom >= vertical_viewport_end => {
                (true, false)
            }
            Ok((_, _)) => (false, false),
            Err(_) if CENTERING => return None,
            Err(PosBeforeAnchorRow) => (true, true),
            Err(PosAfterMaxRow) => (true, false),
        };

        if new_anchor {
            let v_off = if at_top {
                scrolloff_top as isize
            } else {
                viewport.height as isize - scrolloff_bottom as isize - 1
            };
            (offset.anchor, offset.vertical_offset) =
                char_idx_at_visual_offset(doc_text, cursor, -v_off, 0, text_fmt, annotations);
        }

        if text_fmt.soft_wrap {
            offset.horizontal_offset = 0;
        } else {
            // determine the current visual column of the text
            let col = off
                .unwrap_or_else(|_| {
                    visual_offset_from_block(doc_text, offset.anchor, cursor, text_fmt, annotations)
                })
                .0
                .col;

            let last_col = offset.horizontal_offset + viewport.width.saturating_sub(1) as usize;
            if col > last_col.saturating_sub(scrolloff_right) {
                // scroll right
                offset.horizontal_offset += col - (last_col.saturating_sub(scrolloff_right))
            } else if col < offset.horizontal_offset + scrolloff_left {
                // scroll left
                offset.horizontal_offset = col.saturating_sub(scrolloff_left)
            };
        }

        // if we are not centering return None if view position is unchanged
        if !CENTERING && offset == view_offset {
            return None;
        }

        Some(offset)
    }

    pub fn ensure_cursor_in_view(&self, doc: &mut Document, scrolloff: usize) {
        if let Some(offset) = self.offset_coords_to_in_view_center::<false>(doc, scrolloff) {
            doc.set_view_offset(self.id, offset);
        }
    }

    pub fn ensure_cursor_in_view_center(&self, doc: &mut Document, scrolloff: usize) {
        if let Some(offset) = self.offset_coords_to_in_view_center::<true>(doc, scrolloff) {
            doc.set_view_offset(self.id, offset);
        } else {
            align_view(doc, self, Align::Center);
        }
    }

    pub fn is_cursor_in_view(&mut self, doc: &Document, scrolloff: usize) -> bool {
        self.offset_coords_to_in_view(doc, scrolloff).is_none()
    }

    /// Estimates the last visible document line on screen.
    /// This estimate is an upper bound obtained by calculating the first
    /// visible line and adding the viewport height.
    /// The actual last visible line may be smaller if softwrapping occurs
    /// or virtual text lines are visible
    #[inline]
    pub fn estimate_last_doc_line(&self, doc: &Document) -> usize {
        self.layout(doc, None).last_document_line()
    }

    /// Translate a document character position to a visible position relative to the text viewport.
    pub fn screen_coords_at_pos(&self, doc: &Document, pos: usize) -> Option<DisplayPosition> {
        self.layout(doc, None).display_position_at_pos(pos)
    }

    /// Prepare geometry, text formatting, and feature annotations once for an operation.
    pub fn layout<'a>(&self, doc: &'a Document, theme: Option<&Theme>) -> ViewLayout<'a> {
        self.layout_presented(doc.into(), theme)
    }

    fn gutter_offset_presented(&self, doc: PresentedDocument<'_>) -> u16 {
        let width = self
            .gutters_for(doc.source())
            .iter()
            .map(|gutter| crate::gutter::width(*gutter, self, doc) as u16)
            .sum();
        if width < self.area.width {
            width
        } else {
            0
        }
    }

    pub fn layout_presented<'a>(
        &self,
        doc: PresentedDocument<'a>,
        theme: Option<&Theme>,
    ) -> ViewLayout<'a> {
        let viewport = self.text_viewport(doc);
        let format = doc.source().text_format(viewport.width);
        let annotations = self.prepare_text_annotations(doc, theme, &format, viewport.width);
        ViewLayout {
            text: doc.text().slice(..),
            viewport,
            offset: doc.view_offset(self.id),
            format,
            annotations,
        }
    }

    /// rows between two offsets
    pub fn rows_between(
        &self,
        doc: &Document,
        from: ViewPosition,
        to: ViewPosition,
    ) -> Option<isize> {
        let layout = self.layout(doc, None);

        let down = |top: ViewPosition, bottom: ViewPosition| {
            let (pos, _) = visual_offset_from_anchor(
                layout.text,
                top.anchor,
                bottom.anchor,
                &layout.format,
                &layout.annotations,
                usize::MAX,
            )
            .ok()?;

            Some((pos.row + bottom.vertical_offset) as isize - top.vertical_offset as isize)
        };

        if from.anchor <= to.anchor {
            down(from, to)
        } else {
            down(to, from).map(|rows| -rows)
        }
    }

    pub fn offset_by_rows(&self, doc: &Document, from: ViewPosition, rows: isize) -> ViewPosition {
        let layout = self.layout(doc, None);
        let (anchor, vertical_offset) = char_idx_at_visual_offset(
            layout.text,
            from.anchor,
            from.vertical_offset as isize + rows,
            0,
            &layout.format,
            &layout.annotations,
        );

        ViewPosition {
            anchor,
            vertical_offset,
            ..from
        }
    }

    fn prepare_text_annotations<'a>(
        &self,
        doc: PresentedDocument<'a>,
        theme: Option<&Theme>,
        format: &TextFormat,
        width: u16,
    ) -> TextAnnotations<'a> {
        let mut text_annotations = TextAnnotations::default();
        text_annotations.set_conceals(doc.folded_ranges(self.id));
        doc.annotate_conflicts(theme, &mut text_annotations);
        if doc.is_live() {
            doc.source()
                .annotate_plugins(self.id, theme, &mut text_annotations);
        }

        if let Some(labels) = doc.jump_labels(self.id) {
            let style = theme.and_then(|t| t.find_highlight("ui.virtual.jump-label"));
            text_annotations.add_overlay(labels, style);
        }

        if let Some(DocumentInlayHints {
            id: _,
            type_inlay_hints,
            parameter_inlay_hints,
            other_inlay_hints,
            padding_before_inlay_hints,
            padding_after_inlay_hints,
        }) = doc.inlay_hints(self.id)
        {
            let type_style = theme.and_then(|t| t.find_highlight("ui.virtual.inlay-hint.type"));
            let parameter_style =
                theme.and_then(|t| t.find_highlight("ui.virtual.inlay-hint.parameter"));
            let other_style = theme.and_then(|t| t.find_highlight("ui.virtual.inlay-hint"));

            // Overlapping annotations are ignored apart from the first so the order here is not random:
            // types -> parameters -> others should hopefully be the "correct" order for most use cases,
            // with the padding coming before and after as expected.
            text_annotations
                .add_inline_annotations(padding_before_inlay_hints, None)
                .add_inline_annotations(type_inlay_hints, type_style)
                .add_inline_annotations(parameter_inlay_hints, parameter_style)
                .add_inline_annotations(other_inlay_hints, other_style)
                .add_inline_annotations(padding_after_inlay_hints, None);
        };
        let config = doc.source().config.load();

        if config.lsp.color_swatches.enable
            && let Some(DocumentColorSwatches {
                color_swatches,
                colors,
                color_swatches_padding,
            }) = doc.color_swatches()
        {
            text_annotations
                .add_inline_annotations_with_highlights(color_swatches, colors)
                .add_inline_annotations(color_swatches_padding, None);
        }

        if let Some(completion) = doc.inline_completion(self.id) {
            let line = doc.text().char_to_line_idx(completion.cursor);
            let line_end =
                editor_core::line_ending::line_end_char_index(&doc.text().slice(..), line);
            text_annotations.add_line_annotation(
                crate::annotations::inline_completion::InlineCompletionLines::new(
                    completion.cursor,
                    &completion.lines,
                    format.clone(),
                    line_end,
                ),
            );
        }
        let enable_cursor_line = self
            .diagnostics_handler
            .show_cursorline_diagnostics(doc, self.id);
        let config =
            prepare_inline_diagnostics(&config.diagnostics.inline, width, enable_cursor_line);
        if !config.disabled() && !doc.diagnostics().is_empty() {
            let cursor = doc
                .selection(self.id)
                .primary()
                .cursor(doc.text().slice(..));
            text_annotations.add_line_annotation(InlineDiagnostics::new(
                doc.diagnostics(),
                cursor,
                width,
                doc.view_offset(self.id).horizontal_offset,
                config,
            ));
        }

        text_annotations
    }

    pub fn pos_at_screen_coords(
        &self,
        doc: &Document,
        row: u16,
        column: u16,
        ignore_virtual_text: bool,
    ) -> Option<usize> {
        self.layout(doc, None)
            .position_at_screen_coords(row, column, ignore_virtual_text)
    }

    pub fn pos_at_visual_coords(
        &self,
        doc: &Document,
        row: u16,
        column: u16,
        ignore_virtual_text: bool,
    ) -> Option<usize> {
        self.layout(doc, None)
            .position_at_view_coords(row, column, ignore_virtual_text)
    }

    pub fn gutter_coords_at_screen_coords(
        &self,
        doc: &Document,
        row: u16,
        column: u16,
    ) -> Option<DisplayPosition> {
        let inner = self.inner_area(doc);
        if row < inner.top() || row >= inner.bottom() {
            return None;
        }

        if column < self.area.left() || column >= inner.left() {
            return None;
        }

        Some(DisplayPosition::new(
            (row - inner.top()) as usize,
            (column - self.area.left()) as usize,
        ))
    }

    pub fn remove_document(&mut self, doc_id: &DocumentId) {
        self.jumps.remove(doc_id);
        self.recently_accessed.retain(|doc| doc != doc_id);
        let [latest, previous] = &mut self.recently_modified;
        if *latest == Some(*doc_id) {
            *latest = previous.take();
        } else if *previous == Some(*doc_id) {
            *previous = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};

    use super::*;
    use arc_swap::ArcSwap;
    use editor_core::{Rope, Transaction};
    use language::syntax;

    // 1 diagnostic + 1 spacer + 3 linenr (< 1000 lines) + 1 spacer + 1 diff
    const DEFAULT_GUTTER_OFFSET: u16 = 7;

    // 1 diagnostics + 1 spacer + 1 gutter
    const DEFAULT_GUTTER_OFFSET_ONLY_DIAGNOSTICS: u16 = 3;

    use crate::document::Document;
    use editor_config::{Config, GutterConfig, GutterLineNumbersConfig, GutterType};

    #[test]
    fn breadcrumbs_reduce_only_the_top_of_file_backed_view_content() {
        let mut config = Config::default();
        config.breadcrumb.enable = true;
        let mut view = View::new(
            DocumentId::default(),
            GutterConfig::default(),
            event::Redraw::default(),
        );
        view.area = Rect::new(40, 40, 40, 40);
        let mut doc = Document::from(
            Rope::from_str("first\nsecond\n"),
            None,
            Arc::new(ArcSwap::new(Arc::new(config))),
            Arc::new(syntax::Loader::default()),
        );
        doc.set_path(Some(Path::new("test.rs")));

        assert_eq!(
            view.inner_area(&doc),
            Rect::new(
                40 + DEFAULT_GUTTER_OFFSET,
                41,
                40 - DEFAULT_GUTTER_OFFSET,
                38,
            )
        );
        assert_eq!(view.inner_height(&doc), 38);
        assert_eq!(view.gutter_coords_at_screen_coords(&doc, 40, 40), None);
        assert_eq!(
            view.gutter_coords_at_screen_coords(&doc, 41, 40),
            Some(DisplayPosition::new(0, 0))
        );
    }

    #[test]
    fn breadcrumbs_do_not_reduce_scratch_buffer_content() {
        let mut config = Config::default();
        config.breadcrumb.enable = true;
        let mut view = View::new(
            DocumentId::default(),
            GutterConfig::default(),
            event::Redraw::default(),
        );
        view.area = Rect::new(40, 40, 40, 40);
        let doc = Document::from(
            Rope::from_str("first\nsecond\n"),
            None,
            Arc::new(ArcSwap::new(Arc::new(config))),
            Arc::new(syntax::Loader::default()),
        );

        assert_eq!(
            view.inner_area(&doc),
            Rect::new(
                40 + DEFAULT_GUTTER_OFFSET,
                40,
                40 - DEFAULT_GUTTER_OFFSET,
                39,
            )
        );
    }

    #[test]
    fn proposed_text_sizes_line_numbers_and_hides_gutters_that_do_not_fit() {
        let mut view = View::new(
            DocumentId::default(),
            GutterConfig {
                layout: vec![GutterType::LineNumbers],
                line_numbers: GutterLineNumbersConfig { min_width: 1 },
            },
            event::Redraw::default(),
        );
        let mut doc = crate::document::test_document("first\n");
        doc.ensure_view_init(view.id);
        let transaction = Transaction::change(
            doc.text(),
            [(0, 0, Some("one\n".repeat(9).into()))].into_iter(),
        );
        let proposal = doc.presentation(&transaction, view.id);
        let proposed = PresentedDocument::proposed(&doc, &proposal);
        view.area = Rect::new(4, 3, 3, 4);

        assert_eq!(view.inner_area(&doc), Rect::new(5, 3, 2, 3));
        assert_eq!(
            view.layout_presented(proposed, None).viewport,
            Rect::new(6, 3, 1, 3)
        );

        view.area.width = 2;
        assert_eq!(
            view.layout_presented(proposed, None).viewport,
            Rect::new(4, 3, 2, 3)
        );
    }

    #[tokio::test]
    async fn statusline_reserves_content_and_rejects_mouse_input_until_made_global() {
        let config = Arc::new(ArcSwap::from_pointee(Config::default()));
        let mut view = View::new(
            DocumentId::default(),
            GutterConfig::default(),
            event::Redraw::default(),
        );
        view.area = Rect::new(3, 5, 40, 3);
        let mut doc = Document::from(
            Rope::from_str("first\nsecond\nthird\n"),
            None,
            config.clone(),
            Arc::new(syntax::Loader::default()),
        );
        doc.ensure_view_init(view.id);

        assert_eq!(view.content_area(&doc), Rect::new(3, 5, 40, 2));
        assert_eq!(view.statusline_area(&doc), Rect::new(3, 7, 40, 1));
        assert_eq!(view.inner_height(&doc), 2);
        assert_eq!(view.pos_at_screen_coords(&doc, 7, 10, true), None);
        assert_eq!(view.gutter_coords_at_screen_coords(&doc, 7, 3), None);
        assert_eq!(view.screen_coords_at_pos(&doc, 13), None);

        let mut updated = (**config.load()).clone();
        updated.statusline.global = true;
        config.store(Arc::new(updated));

        assert_eq!(view.content_area(&doc), view.area);
        assert!(view.statusline_area(&doc).is_empty());
        assert_eq!(view.inner_height(&doc), 3);
        assert_eq!(view.pos_at_screen_coords(&doc, 7, 10, true), Some(13));
        assert_eq!(
            view.gutter_coords_at_screen_coords(&doc, 7, 3),
            Some(DisplayPosition::new(2, 0))
        );
        assert_eq!(
            view.screen_coords_at_pos(&doc, 13),
            Some(DisplayPosition::new(2, 0))
        );

        for global in [false, true] {
            let mut updated = (**config.load()).clone();
            updated.statusline.global = global;
            config.store(Arc::new(updated));
            for height in [0, 1] {
                view.area.height = height;
                assert_eq!(
                    view.content_area(&doc).height,
                    height.saturating_sub(u16::from(!global))
                );
                assert_eq!(
                    view.statusline_area(&doc).height,
                    u16::from(!global).min(height)
                );
            }
        }
    }

    #[tokio::test]
    async fn test_text_pos_at_screen_coords() {
        let mut view = View::new(
            DocumentId::default(),
            GutterConfig::default(),
            event::Redraw::default(),
        );
        view.area = Rect::new(40, 40, 40, 40);
        let rope = Rope::from_str("abc\n\tdef");
        let mut doc = Document::from(
            rope,
            None,
            Arc::new(ArcSwap::new(Arc::new(Config::default()))),
            Arc::new(syntax::Loader::default()),
        );
        doc.ensure_view_init(view.id);

        assert_eq!(view.pos_at_screen_coords(&doc, 40, 2, true), None);

        assert_eq!(view.pos_at_screen_coords(&doc, 40, 41, true), None);

        assert_eq!(view.pos_at_screen_coords(&doc, 0, 2, true), None);

        assert_eq!(view.pos_at_screen_coords(&doc, 0, 49, true), None);

        assert_eq!(view.pos_at_screen_coords(&doc, 0, 41, true), None);

        assert_eq!(view.pos_at_screen_coords(&doc, 40, 81, true), None);

        assert_eq!(view.pos_at_screen_coords(&doc, 78, 41, true), None);

        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET + 3, true),
            Some(3)
        );

        assert_eq!(view.pos_at_screen_coords(&doc, 40, 79, true), Some(3));
        assert_eq!(view.pos_at_screen_coords(&doc, 40, 80, true), None);

        assert_eq!(
            view.pos_at_screen_coords(&doc, 41, 40 + DEFAULT_GUTTER_OFFSET + 1, true),
            Some(4)
        );

        assert_eq!(
            view.pos_at_screen_coords(&doc, 41, 40 + DEFAULT_GUTTER_OFFSET + 4, true),
            Some(5)
        );

        assert_eq!(
            view.pos_at_screen_coords(&doc, 41, 40 + DEFAULT_GUTTER_OFFSET + 7, true),
            Some(8)
        );

        assert_eq!(view.pos_at_screen_coords(&doc, 41, 79, true), Some(8));
        assert_eq!(view.pos_at_screen_coords(&doc, 41, 80, true), None);
    }

    #[tokio::test]
    async fn test_text_pos_at_screen_coords_without_line_numbers_gutter() {
        let mut view = View::new(
            DocumentId::default(),
            GutterConfig {
                layout: vec![GutterType::Diagnostics],
                line_numbers: GutterLineNumbersConfig::default(),
            },
            event::Redraw::default(),
        );
        view.area = Rect::new(40, 40, 40, 40);
        let rope = Rope::from_str("abc\n\tdef");
        let mut doc = Document::from(
            rope,
            None,
            Arc::new(ArcSwap::new(Arc::new(Config::default()))),
            Arc::new(syntax::Loader::default()),
        );
        doc.ensure_view_init(view.id);
        assert_eq!(
            view.pos_at_screen_coords(
                &doc,
                41,
                40 + DEFAULT_GUTTER_OFFSET_ONLY_DIAGNOSTICS + 1,
                true
            ),
            Some(4)
        );
    }

    #[tokio::test]
    async fn test_text_pos_at_screen_coords_without_any_gutters() {
        let mut view = View::new(
            DocumentId::default(),
            GutterConfig {
                layout: vec![],
                line_numbers: GutterLineNumbersConfig::default(),
            },
            event::Redraw::default(),
        );
        view.area = Rect::new(40, 40, 40, 40);
        let rope = Rope::from_str("abc\n\tdef");
        let mut doc = Document::from(
            rope,
            None,
            Arc::new(ArcSwap::new(Arc::new(Config::default()))),
            Arc::new(syntax::Loader::default()),
        );
        doc.ensure_view_init(view.id);
        assert_eq!(view.pos_at_screen_coords(&doc, 41, 40 + 1, true), Some(4));
    }

    #[tokio::test]
    async fn test_text_pos_at_screen_coords_cjk() {
        let mut view = View::new(
            DocumentId::default(),
            GutterConfig::default(),
            event::Redraw::default(),
        );
        view.area = Rect::new(40, 40, 40, 40);
        let rope = Rope::from_str("Hi! こんにちは皆さん");
        let mut doc = Document::from(
            rope,
            None,
            Arc::new(ArcSwap::new(Arc::new(Config::default()))),
            Arc::new(syntax::Loader::default()),
        );
        doc.ensure_view_init(view.id);

        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET, true),
            Some(0)
        );

        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET + 4, true),
            Some(4)
        );
        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET + 5, true),
            Some(4)
        );

        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET + 6, true),
            Some(5)
        );

        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET + 7, true),
            Some(5)
        );

        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET + 8, true),
            Some(6)
        );
    }

    #[tokio::test]
    async fn test_text_pos_at_screen_coords_graphemes() {
        let mut view = View::new(
            DocumentId::default(),
            GutterConfig::default(),
            event::Redraw::default(),
        );
        view.area = Rect::new(40, 40, 40, 40);
        let rope = Rope::from_str("Hèl̀l̀ò world!");
        let mut doc = Document::from(
            rope,
            None,
            Arc::new(ArcSwap::new(Arc::new(Config::default()))),
            Arc::new(syntax::Loader::default()),
        );
        doc.ensure_view_init(view.id);

        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET, true),
            Some(0)
        );

        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET + 1, true),
            Some(1)
        );

        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET + 2, true),
            Some(3)
        );

        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET + 3, true),
            Some(5)
        );

        assert_eq!(
            view.pos_at_screen_coords(&doc, 40, 40 + DEFAULT_GUTTER_OFFSET + 4, true),
            Some(7)
        );
    }
}
