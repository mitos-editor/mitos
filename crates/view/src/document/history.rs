//! Text undo groups with optional, separately stored editor selection snapshots.

use super::Document;
use crate::{editor::TextPosition, ViewId};
use buffer::history::UndoKind;
use buffer::{HistoryAction, HistoryPlan};
use editor_core::movement::Direction;

const MAX_EDIT_LOCATIONS: usize = 32;

impl Document {
    /// Commit pending text as one undo revision. No view or cursor is required.
    pub fn commit_changes(&mut self) -> Option<usize> {
        let revision = self.buffer.commit_changes();
        self.selection_history.commit(revision, |view| {
            self.view_states
                .get(&view)
                .map(|state| state.selection.clone())
        });
        if revision.is_some()
            && let Some(position) = crate::editing::last_edit_pos(self)
            && self.edit_locations.back() != Some(&position)
        {
            if self.edit_locations.len() == MAX_EDIT_LOCATIONS {
                self.edit_locations.pop_front();
            }
            self.edit_locations.push_back(position);
        }
        revision
    }

    pub(crate) fn saved_edit_locations(&self) -> Vec<TextPosition> {
        let text = self.text().slice(..);
        self.edit_locations
            .iter()
            .map(|&position| TextPosition::capture(text, position))
            .collect()
    }

    pub(crate) fn restore_edit_locations(&mut self, positions: &[TextPosition]) {
        let text = self.text().slice(..);
        let start = positions.len().saturating_sub(MAX_EDIT_LOCATIONS);
        self.edit_locations = positions[start..]
            .iter()
            .map(|pos| pos.resolve(text))
            .collect();
    }

    /// Walk through this document's recent edit locations independently in each view.
    pub fn edit_location(
        &mut self,
        view: ViewId,
        direction: Direction,
        count: usize,
    ) -> Option<usize> {
        let len = self.edit_locations.len();
        let last = len.checked_sub(1)?;
        let current = self.view_states.get(&view)?.edit_location;
        let index = match direction {
            Direction::Backward => current.unwrap_or(len).saturating_sub(count.max(1)),
            Direction::Forward => current?.saturating_add(count.max(1)).min(last),
        };
        if Some(index) == current {
            return None;
        }
        let position = self.edit_locations[index];
        self.view_state_mut(view).edit_location = Some(index);
        Some(position)
    }

    /// Undo text without restoring a particular view's cursor.
    pub fn undo(&mut self) -> bool {
        self.change_history(HistoryAction::Undo, None)
    }

    pub fn redo(&mut self) -> bool {
        self.change_history(HistoryAction::Redo, None)
    }

    pub fn earlier(&mut self, kind: UndoKind) -> bool {
        self.change_history(HistoryAction::Earlier(kind), None)
    }

    pub fn later(&mut self, kind: UndoKind) -> bool {
        self.change_history(HistoryAction::Later(kind), None)
    }

    pub(crate) fn change_history(&mut self, action: HistoryAction, origin: Option<ViewId>) -> bool {
        if self.is_binary() || self.is_content_readonly() {
            return false;
        }
        if matches!(action, HistoryAction::Undo | HistoryAction::Earlier(_)) {
            self.commit_changes();
        }
        let plan = self.buffer.prepare_history(action);
        self.replay_history(plan, origin)
    }

    fn replay_history(&mut self, mut plan: HistoryPlan, origin: Option<ViewId>) -> bool {
        let mut applied = false;
        while let Ok(Some((step, change))) = self.buffer.apply_history_step(&mut plan) {
            let selection = origin
                .and_then(|_| self.selection_history.selection(&step))
                .cloned();
            // History replay ends interactive completion and snippet sessions.
            self.accepted_completions.cancel();
            self.clear_snippet();
            self.linked_editing.clear();
            self.publish_change(&change, selection.as_ref(), origin);
            applied = true;
        }
        applied
    }
}
