//! Editor view state that can be restored against the current file contents.

use editor_core::{
    coords_at_pos, line_ending::line_end_char_index, pos_at_coords, Position, RopeSlice, Selection,
};
use serde::{Deserialize, Serialize};
use stdx::rope::LINE_TYPE;

use crate::{tree::LayoutSnapshot, view::ViewPosition, Document, DocumentId, Editor, View, ViewId};

/// A character boundary expressed as a line and grapheme column.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextPosition {
    row: usize,
    col: usize,
}

impl TextPosition {
    pub(super) fn row(&self) -> usize {
        self.row
    }
    pub fn capture(text: RopeSlice, position: usize) -> Self {
        let Position { row, col } = coords_at_pos(text, position);
        Self { row, col }
    }

    pub fn resolve(&self, text: RopeSlice) -> usize {
        let row = self.row.min(text.len_lines(LINE_TYPE) - 1);
        pos_at_coords(text, Position::new(row, self.col), false)
            .min(line_end_char_index(&text, row))
    }
}

/// The primary cursor and viewport of a single pane.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewSnapshot {
    cursor: TextPosition,
    anchor: TextPosition,
    horizontal_offset: usize,
    vertical_offset: usize,
}

impl ViewSnapshot {
    pub fn capture(doc: &Document, view: ViewId) -> Self {
        let text = doc.text().slice(..);
        let cursor = doc.selection(view).primary().cursor(text);
        let offset = doc.view_offset(view);
        Self {
            cursor: TextPosition::capture(text, cursor),
            anchor: TextPosition::capture(text, offset.anchor),
            horizontal_offset: offset.horizontal_offset,
            vertical_offset: offset.vertical_offset,
        }
    }
}

impl Editor {
    /// Restore views for already loaded documents during startup.
    pub fn restore_view_layout<T>(
        &mut self,
        snapshot: LayoutSnapshot<T>,
        mut resolve: impl FnMut(T) -> Option<(DocumentId, ViewSnapshot)>,
    ) -> bool {
        let gutters = self.config().gutters.clone();
        let redraw = self.redraw().clone();
        let panes = self.tree.restore_snapshot(snapshot, |state| {
            let (id, state) = resolve(state)?;
            self.documents
                .contains_key(&id)
                .then(|| (View::new(id, gutters.clone(), redraw.clone()), state))
        });
        if panes.is_empty() {
            return false;
        }
        for (id, snapshot) in panes {
            let view = self.tree.get(id);
            let doc = doc_mut!(self, &view.document_id());
            let text = doc.text().slice(..);
            let cursor = snapshot.cursor.resolve(text);
            let offset = ViewPosition {
                anchor: snapshot.anchor.resolve(text),
                // Leave room for viewport dimensions in layout arithmetic.
                horizontal_offset: snapshot.horizontal_offset.min(isize::MAX as usize),
                vertical_offset: snapshot.vertical_offset.min(isize::MAX as usize),
            };
            doc.set_view_offset(id, offset);
            doc.set_open_selection(id, Selection::point(cursor));
            doc.ensure_view_init(id);
        }
        doc_mut!(self).mark_as_focused();
        self._refresh();
        true
    }
}
