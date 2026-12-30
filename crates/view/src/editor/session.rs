//! Editor view state that can be restored against the current file contents.

use editor_core::{
    coords_at_pos, line_ending::line_end_char_index, pos_at_coords, Position, Range, RopeSlice,
    Selection,
};
use serde::{Deserialize, Serialize};
use stdx::rope::LINE_TYPE;

use std::collections::HashMap;

use crate::{
    editor::Documents,
    tree::LayoutSnapshot,
    view::{JumpList, ViewPosition, JUMP_LIST_CAPACITY},
    DocumentId, Editor, View,
};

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

/// The primary cursor, viewport, and navigation history of a single pane.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewSnapshot {
    cursor: TextPosition,
    anchor: TextPosition,
    horizontal_offset: usize,
    vertical_offset: usize,
    #[serde(default, skip_serializing_if = "JumpListSnapshot::is_empty")]
    jumplist: JumpListSnapshot,
}

impl ViewSnapshot {
    pub fn capture(
        editor: &Editor,
        view: &View,
        file_index: impl Fn(DocumentId) -> Option<usize>,
    ) -> Self {
        let doc = doc!(editor, &view.document_id());
        let text = doc.text().slice(..);
        let cursor = doc.selection(view.id).primary().cursor(text);
        let offset = doc.view_offset(view.id);
        Self {
            cursor: TextPosition::capture(text, cursor),
            anchor: TextPosition::capture(text, offset.anchor),
            horizontal_offset: offset.horizontal_offset,
            vertical_offset: offset.vertical_offset,
            jumplist: JumpListSnapshot::capture(&view.jumps, &editor.documents, file_index),
        }
    }
}

// Bound snapshots even when a command creates thousands of selections.
const MAX_JUMP_RANGES: usize = 64;

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct JumpListSnapshot {
    entries: Vec<JumpSnapshot>,
    current: usize,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct JumpSnapshot {
    file: usize,
    ranges: Vec<(TextPosition, TextPosition)>,
    primary: usize,
}

impl JumpListSnapshot {
    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn capture(
        jumps: &JumpList,
        documents: &Documents,
        file_index: impl Fn(DocumentId) -> Option<usize>,
    ) -> Self {
        let mut snapshot = Self::default();
        let mut changes = HashMap::new();
        for (index, (id, selection)) in jumps.iter().enumerate() {
            let Some((file, doc)) = file_index(*id).zip(documents.get(id)) else {
                continue;
            };
            let mut selection = if selection.len() <= MAX_JUMP_RANGES {
                selection.clone()
            } else {
                let primary = selection.primary();
                Selection::single(primary.anchor, primary.head)
            };
            if let Some(transaction) = changes
                .entry(*id)
                .or_insert_with(|| jumps.changes_since_sync(doc))
                .as_ref()
            {
                selection = selection.map(transaction.changes());
            }
            if !doc.changes().is_empty() {
                selection = selection.map(doc.changes());
            }
            let text = doc.text().slice(..);
            let position = |pos: usize| TextPosition::capture(text, pos.min(text.len_chars()));
            snapshot.current += usize::from(index < jumps.current_index());
            snapshot.entries.push(JumpSnapshot {
                file,
                ranges: selection
                    .ranges()
                    .iter()
                    .map(|range| (position(range.anchor), position(range.head)))
                    .collect(),
                primary: selection.primary_index(),
            });
        }
        snapshot
    }

    fn restore(
        self,
        documents: &Documents,
        resolve_file: impl Fn(usize) -> Option<DocumentId>,
    ) -> Option<JumpList> {
        let skip = self.entries.len().saturating_sub(JUMP_LIST_CAPACITY);
        let mut current = 0;
        let entries = self
            .entries
            .into_iter()
            .enumerate()
            .skip(skip)
            .filter_map(|(index, jump)| {
                let id = resolve_file(jump.file)?;
                let text = documents.get(&id)?.text().slice(..);
                if jump.ranges.len() > MAX_JUMP_RANGES || jump.primary >= jump.ranges.len() {
                    return None;
                }
                let ranges = jump
                    .ranges
                    .into_iter()
                    .map(|(anchor, head)| Range::new(anchor.resolve(text), head.resolve(text)))
                    .collect();
                let selection = Selection::new(ranges, jump.primary).ensure_invariants(text);
                current += usize::from(index < self.current);
                Some((id, selection))
            })
            .collect();
        JumpList::from_restored_entries(entries, current, documents)
    }
}

impl Editor {
    /// Restore views for already loaded documents during startup.
    pub fn restore_view_layout<T>(
        &mut self,
        snapshot: LayoutSnapshot<T>,
        mut unpack: impl FnMut(T) -> (usize, ViewSnapshot),
        resolve_file: impl Fn(usize) -> Option<DocumentId>,
    ) -> bool {
        let gutters = self.config().gutters.clone();
        let redraw = self.redraw().clone();
        let panes = self.tree.restore_snapshot(snapshot, |state| {
            let (file, state) = unpack(state);
            let id = resolve_file(file)?;
            self.documents
                .contains_key(&id)
                .then(|| (View::new(id, gutters.clone(), redraw.clone()), state))
        });
        if panes.is_empty() {
            return false;
        }
        for (id, snapshot) in panes {
            if let Some(jumps) = snapshot.jumplist.restore(&self.documents, &resolve_file) {
                self.tree.get_mut(id).jumps = jumps;
            }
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
        self.refresh_views();
        true
    }
}
