use stdx::rope::RopeExt as _;
mod layout;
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
use text_layout::DisplayPosition;
use theme::Theme;

use editor_core::{ChangeSet, Selection, Transaction};
use text_layout::{
    char_idx_at_visual_offset, visual_offset_from_anchor, visual_offset_from_block,
    VisualOffsetError::{PosAfterMaxRow, PosBeforeAnchorRow},
};
use text_layout::{doc_formatter::TextFormat, text_annotations::TextAnnotations};

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fmt,
};

pub(crate) const JUMP_LIST_CAPACITY: usize = 30;

type Jump = (DocumentId, Selection);

/// All jumps in a document use the same coordinates. A revision describes the
/// text before an undo group, so only jumps made mid-edit need a live savepoint.
#[derive(Debug, Clone)]
enum JumpOrigin {
    Committed(usize),
    Editing(std::sync::Arc<buffer::SavePoint>),
}

impl JumpOrigin {
    fn at(doc: &Document) -> Self {
        if doc.changes().is_empty() {
            Self::Committed(doc.get_current_revision())
        } else {
            Self::Editing(doc.buffer.savepoint())
        }
    }
}

#[derive(Debug, Clone)]
pub struct JumpList {
    jumps: VecDeque<Jump>,
    current: usize,
    origins: HashMap<DocumentId, JumpOrigin>,
}

impl JumpList {
    pub fn new(initial: Jump) -> Self {
        let mut jumps = VecDeque::with_capacity(JUMP_LIST_CAPACITY);
        jumps.push_back(initial);
        Self {
            jumps,
            current: 0,
            origins: HashMap::new(),
        }
    }

    pub(crate) fn from_restored_entries(
        jumps: VecDeque<Jump>,
        current: usize,
        documents: &crate::editor::Documents,
    ) -> Option<Self> {
        (!jumps.is_empty()).then(|| Self {
            current: current.min(jumps.len()),
            origins: jumps
                .iter()
                .filter_map(|(id, _)| Some((*id, JumpOrigin::at(documents.get(id)?))))
                .collect(),
            jumps,
        })
    }

    pub(crate) fn current_index(&self) -> usize {
        self.current
    }

    /// Return the number of entries evicted from the front.
    fn push(&mut self, doc: &Document, jump: Jump) -> usize {
        assert_eq!(doc.id(), jump.0, "jump belongs to the supplied document");
        self.sync(doc);
        let truncated = self.current < self.jumps.len();
        self.jumps.truncate(self.current);
        let mut evicted = false;
        if self.jumps.back() != Some(&jump) {
            if self.jumps.len() == JUMP_LIST_CAPACITY {
                self.jumps.pop_front();
                evicted = true;
            }
            self.jumps.push_back(jump);
            self.current = self.jumps.len();
        }
        // Release live savepoints as soon as the last jump to a document goes away.
        if truncated || evicted {
            self.origins
                .retain(|id, _| self.jumps.iter().any(|jump| jump.0 == *id));
        }
        usize::from(evicted)
    }

    pub(crate) fn forward(
        &mut self,
        count: usize,
        documents: &crate::editor::Documents,
    ) -> Option<&Jump> {
        if self.current + count < self.jumps.len() {
            self.current += count;
            self.resolve_current(documents)
        } else {
            None
        }
    }

    // Taking view and doc to prevent unnecessary cloning when jump is not required.
    pub(crate) fn backward(
        &mut self,
        view_id: ViewId,
        doc: &Document,
        count: usize,
        documents: &crate::editor::Documents,
    ) -> Option<&Jump> {
        let mut current = self.current.checked_sub(count)?;
        if self.current == self.jumps.len() {
            let jump = (doc.id(), doc.selection(view_id).clone());
            current = current.saturating_sub(self.push(doc, jump));
        }
        self.current = current;

        // Skip a return location that already matches the live selection.
        let (id, selection) = self.resolve_current(documents)?;
        if *id == doc.id() && selection == doc.selection(view_id) {
            self.current = self.current.checked_sub(1)?;
            return self.resolve_current(documents);
        }
        self.jumps.get(self.current)
    }

    pub fn remove(&mut self, doc_id: &DocumentId) {
        self.origins.remove(doc_id);
        // Count the entries before the navigation cursor so that, after the
        // matching entries are dropped, `current` keeps pointing at the same
        // logical jump. Without this adjustment the cursor drifts onto an
        // unrelated entry, or is left past the end of the list (when it sat at
        // the tip), which breaks subsequent `forward`/`backward` navigation.
        let removed_before_current = self
            .jumps
            .iter()
            .take(self.current)
            .filter(|(other_id, _)| other_id == doc_id)
            .count();
        self.jumps.retain(|(other_id, _)| other_id != doc_id);
        self.current = self
            .current
            .saturating_sub(removed_before_current)
            .min(self.jumps.len());
    }

    /// Cached positions at the last synchronization.
    /// Use [`Self::entries`] when reading locations across multiple documents.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Jump> {
        self.jumps.iter()
    }

    /// Resolve every entry before exposing jump locations to a picker.
    pub fn entries(
        &mut self,
        documents: &crate::editor::Documents,
    ) -> impl DoubleEndedIterator<Item = &Jump> {
        let documents_to_sync: HashSet<_> = self.jumps.iter().map(|jump| jump.0).collect();
        for id in documents_to_sync {
            if let Some(doc) = documents.get(&id) {
                self.sync(doc);
            }
        }
        self.jumps.iter()
    }

    fn resolve_current(&mut self, documents: &crate::editor::Documents) -> Option<&Jump> {
        let doc = documents.get(&self.jumps.get(self.current)?.0)?;
        self.sync(doc);
        self.jumps.get(self.current)
    }

    /// Keep committed-history mapping at edit boundaries. Deferring all mapping
    /// until navigation would change anchors after deletion followed by undo.
    fn sync(&mut self, doc: &Document) {
        if let Some(changes) = self.changes_since_sync(doc) {
            self.map(doc, |selection| changes.map(selection));
        }
        self.origins.insert(doc.id(), JumpOrigin::at(doc));
    }

    pub(crate) fn changes_since_sync<'a>(&self, doc: &'a Document) -> Option<JumpChanges<'a>> {
        let history = match self.origins.get(&doc.id()) {
            Some(JumpOrigin::Editing(point)) => {
                // A live savepoint already includes all subsequent pending edits.
                let changes = point
                    .changes_since(&doc.buffer)
                    .expect("jump belongs to its document");
                return (!changes.is_empty()).then_some(JumpChanges::Live(changes));
            }
            Some(JumpOrigin::Committed(revision)) if *revision != doc.get_current_revision() => {
                doc.buffer.changes_since(*revision)
            }
            _ => None,
        };
        let pending = doc.changes();
        (history.is_some() || !pending.is_empty())
            .then_some(JumpChanges::FromRevision { history, pending })
    }

    /// Map an explicit delta for a derived document without editable history.
    pub(crate) fn apply(&mut self, changes: &ChangeSet, doc: &Document) {
        self.map(doc, |selection| selection.map(changes));
        self.origins.insert(doc.id(), JumpOrigin::at(doc));
    }

    fn map(&mut self, doc: &Document, map: impl Fn(Selection) -> Selection) {
        let text = doc.text().slice(..);
        for (id, selection) in &mut self.jumps {
            if *id == doc.id() {
                *selection = map(selection.clone()).ensure_invariants(text);
            }
        }
    }
}

pub(crate) enum JumpChanges<'a> {
    Live(ChangeSet),
    FromRevision {
        history: Option<Transaction>,
        pending: &'a ChangeSet,
    },
}

impl JumpChanges<'_> {
    pub(crate) fn map(&self, mut selection: Selection) -> Selection {
        match self {
            Self::Live(changes) => selection.map(changes),
            Self::FromRevision { history, pending } => {
                if let Some(history) = history {
                    selection = selection.map(history.changes());
                }
                selection.map(pending)
            }
        }
    }
}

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

    // pub fn traverse<F>(&self, text: RopeSlice, start: usize, end: usize, fun: F)
    // where
    //     F: Fn(usize, usize),
    // {
    //     let start = self.screen_coords_at_pos(text, start);
    //     let end = self.screen_coords_at_pos(text, end);

    //     match (start, end) {
    //         // fully on screen
    //         (Some(start), Some(end)) => {
    //             // we want to calculate ends of lines for each char..
    //         }
    //         // from start to end of screen
    //         (Some(start), None) => {}
    //         // from start of screen to end
    //         (None, Some(end)) => {}
    //         // not on screen
    //         (None, None) => return,
    //     }
    // }

    /// Layout also calls this during typing. Only take a live savepoint when
    /// actually reading or recording jumps, never just to refresh a view.
    pub fn sync_changes(&mut self, doc: &Document) {
        if doc.changes().is_empty() && self.jumps.iter().any(|jump| jump.0 == doc.id()) {
            self.jumps.sync(doc);
        }
    }

    pub fn push_jump(&mut self, doc: &Document, jump: (DocumentId, Selection)) {
        self.jumps.push(doc, jump);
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

    /// `JumpList::remove` dropped every entry belonging to a document (e.g. when
    /// a buffer is closed) but left `current` untouched. Because `current` is an
    /// index into the entry list, removing entries that sit *before* it leaves
    /// it pointing at a different entry, or past the end of a now-shorter list.
    /// The next `forward`/`backward` then navigates from the wrong place (or
    /// no-ops). `remove` must shift `current` left by the number of removed
    /// entries that preceded it, and clamp it to the new length.
    #[test]
    fn jumplist_remove_adjusts_current() {
        let doc_a = DocumentId::new(1);
        let doc_b = DocumentId::new(2);

        let entries =
            |jumps: &JumpList| -> Vec<DocumentId> { jumps.iter().map(|(id, _)| *id).collect() };

        // Build [A, B, A, B, A] directly. `push` truncate to
        // `current` and advance it, so we set the fields explicitly to control
        // exactly where the navigation cursor sits.
        let make = |current: usize| -> JumpList {
            let mut jumps = JumpList::new((doc_a, Selection::point(0)));
            jumps.jumps = [
                (doc_a, Selection::point(0)),
                (doc_b, Selection::point(1)),
                (doc_a, Selection::point(2)),
                (doc_b, Selection::point(3)),
                (doc_a, Selection::point(4)),
            ]
            .into_iter()
            .collect();
            jumps.current = current;
            jumps.origins.insert(doc_a, JumpOrigin::Committed(1));
            jumps.origins.insert(doc_b, JumpOrigin::Committed(2));
            jumps
        };

        // `current` in the middle: two A entries (indices 0, 2) precede index 3.
        let mut jumps = make(3);
        jumps.remove(&doc_a);
        assert!(!jumps.origins.contains_key(&doc_a));
        assert!(matches!(
            jumps.origins.get(&doc_b),
            Some(JumpOrigin::Committed(2))
        ));
        assert_eq!(entries(&jumps), vec![doc_b, doc_b]);
        // The B entry that was at index 3 is now at index 1; `current` follows it.
        assert_eq!(jumps.current, 1);
        assert_eq!(
            jumps.iter().nth(jumps.current),
            Some(&(doc_b, Selection::point(3)))
        );

        // `current` at the tip (== len): must stay a valid tip (== new len),
        // not dangle past the end.
        let mut jumps = make(5);
        jumps.remove(&doc_a);
        assert_eq!(jumps.current, jumps.jumps.len());
        assert_eq!(jumps.current, 2);

        // Removing the *only* remaining document empties the list; `current`
        // must clamp to 0 rather than point past the end.
        let mut jumps = make(3);
        jumps.remove(&doc_a);
        jumps.remove(&doc_b);
        assert_eq!(jumps.jumps.len(), 0);
        assert_eq!(jumps.current, 0);

        // `current` at the front with leading removed entries: clamps to 0.
        let mut jumps = make(0);
        jumps.remove(&doc_a);
        assert_eq!(jumps.current, 0);
        assert_eq!(entries(&jumps), vec![doc_b, doc_b]);
    }

    #[tokio::test]
    async fn jumplist_releases_pending_text_on_eviction_and_truncation() {
        let (mut editor, _store) = crate::editor::tests::editor("#[|a]#bc\n");
        let other = editor.new_file(crate::editor::Action::Load);
        editor.insert_char('x').unwrap();
        let doc = doc!(editor);
        let other = editor.document(other).unwrap();
        for truncate in [true, false] {
            let mut jumps = JumpList::new((doc.id(), Selection::point(0)));
            jumps.push(doc, (doc.id(), Selection::point(1)));
            let saved = Arc::downgrade(&doc.buffer.savepoint());
            assert!(saved.upgrade().is_some());
            if truncate {
                jumps.current = 0;
                jumps.push(other, (other.id(), Selection::point(0)));
            } else {
                for i in 0..JUMP_LIST_CAPACITY {
                    jumps.push(other, (other.id(), Selection::point(i % 2)));
                }
            }
            assert!(saved.upgrade().is_none());
        }
    }

    #[tokio::test]
    async fn jumplist_resolves_only_edits_after_a_split_saved_its_jump() {
        use crate::editor::Action;
        let (mut editor, _store) = crate::editor::tests::editor("#[|a]#bc\n");
        let split = editor.tree.focus();
        let id = doc!(editor).id();
        editor.switch(id, Action::VerticalSplit);
        editor.insert_char('x').unwrap();
        let jumps = &mut editor.tree.get_mut(split).jumps;
        jumps.push(&editor.documents[&id], (id, Selection::single(2, 1)));
        editor.insert_char('y').unwrap();
        editor.commit_changes();
        let jumps = &mut editor.tree.get_mut(split).jumps;
        let saved = &jumps.entries(&editor.documents).next_back().unwrap().1;
        assert_eq!(saved, &Selection::single(3, 2));
        assert!(editor.change_history(buffer::HistoryAction::Undo));
        editor.insert_char('界').unwrap();
        let jumps = &mut editor.tree.get_mut(split).jumps;
        let saved = &jumps.entries(&editor.documents).next_back().unwrap().1;
        assert_eq!(saved, &Selection::single(2, 1));
    }

    /// A new jump must not be mapped through edits that predate its selection.
    /// Two views exercise a stale history owner while the shared document grows.
    #[tokio::test]
    async fn jumplist_push_keeps_doc_revisions_in_sync() {
        let config = Arc::new(ArcSwap::new(Arc::new(Config::default())));
        let loader = Arc::new(syntax::Loader::default());

        // Revision 0: a short document.
        let mut doc = Document::from(Rope::from_str("ab"), None, config, loader);

        let mut view1 = View::new(doc.id(), GutterConfig::default(), event::Redraw::default());
        let mut view2 = View::new(doc.id(), GutterConfig::default(), event::Redraw::default());
        doc.ensure_view_init(view1.id);
        doc.ensure_view_init(view2.id);

        // Record the short document at revision 0 in the first history owner.
        view1.sync_changes(&doc);
        assert_eq!(doc.get_current_revision(), 0);

        // Commit an insertion *through view2*, growing the document and advancing
        // its history to revision 1. Only view2's jump history is updated here;
        // view1 still believes the document is at revision 0.
        let insert = Transaction::change(
            doc.text(),
            std::iter::once((2, 2, Some("XXXXXXXXXX".into()))),
        );
        crate::editing::apply(&mut doc, &insert, view2.id).unwrap();
        doc.commit_changes();
        view2.sync_changes(&doc);
        assert_eq!(doc.get_current_revision(), 1);
        let len = doc.text().len_chars();
        assert_eq!(len, 12);

        // Push a jump into view1 at the end of the *current* (revision 1) document.
        // This selection is perfectly valid for the document as it stands now.
        //
        // Pushing synchronizes the history owner's existing entries before
        // appending, so the new entry and its recorded revision agree.
        let jump = (doc.id(), Selection::point(len));
        view1.push_jump(&doc, jump);

        // With the fix in place this is a no-op for the freshly pushed entry and
        // the jump remains a valid, in-bounds selection.
        view1.sync_changes(&doc);

        let (_, selection) = view1.jumps.iter().next_back().unwrap();
        assert!(
            selection.primary().head <= doc.text().len_chars(),
            "jumplist selection must stay within document bounds after sync",
        );
    }
}
