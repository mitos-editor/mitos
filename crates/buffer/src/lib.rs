//! Text state and undo groups, independent of document services and views.

use std::sync::{Arc, Weak};

pub mod history;
mod savepoint;
pub use savepoint::{SavePoint, SavePointError};

use editor_core::{ChangeSet, Rope, Transaction};
use history::{History, HistoryStep};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("Changes require {actual} characters, but the buffer has {expected}")]
pub struct InvalidLength {
    pub expected: usize,
    pub actual: usize,
}

pub use history::HistoryAction;

/// Rejections leave text, versions, pending groups, and the history cursor unchanged.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ReplayError {
    #[error("Cannot replay history while edits are pending")]
    PendingChanges,
    #[error("History step is no longer applicable")]
    InvalidStep,
}

/// Opaque navigation path. Each successful step advances this plan's expected state.
/// Text edits, other history navigation, and use with another buffer reject it.
#[derive(Debug)]
pub struct HistoryPlan {
    identity: Weak<()>,
    version: i32,
    revision: usize,
    steps: std::vec::IntoIter<HistoryStep>,
}

/// Text change already applied to a buffer. The caller synchronously updates its
/// derived state before publishing the change to observers.
#[derive(Debug)]
pub struct AppliedChange {
    before: Rope,
    changes: ChangeSet,
}

impl AppliedChange {
    pub fn before(&self) -> &Rope {
        &self.before
    }
    pub fn changes(&self) -> &ChangeSet {
        &self.changes
    }
}

/// Immutable text, version, and committed revision captured from one buffer.
/// Clones share rope storage. Committing an undo group does not invalidate its text;
/// any non-empty edit or history replay does, even when it restores identical text.
#[derive(Clone, Debug)]
pub struct Snapshot {
    text: Rope,
    version: i32,
    revision: usize,
    identity: Arc<()>,
}

impl Snapshot {
    pub fn text(&self) -> &Rope {
        &self.text
    }
    pub fn version(&self) -> i32 {
        self.version
    }
    /// Committed revision at capture; the snapshot may also contain pending edits.
    pub fn revision(&self) -> usize {
        self.revision
    }
    /// Text identity only. Applications separately validate paths, configuration,
    /// protocol sessions, cancellation, and view bindings when publishing results.
    pub fn is_current(&self, buffer: &Buffer) -> bool {
        Arc::ptr_eq(&self.identity, &buffer.identity) && self.version == buffer.version
    }
}

pub struct Buffer {
    identity: Arc<()>,
    text: Rope,
    version: i32,
    changes: ChangeSet,
    pending_original_text: Option<Rope>,
    history: History,
    savepoints: Vec<std::sync::Weak<SavePoint>>,
}

impl std::fmt::Debug for Buffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Buffer")
            .field("text", &self.text)
            .field("version", &self.version)
            .field("changes", &self.changes)
            .field("revision", &self.history.current_revision())
            .finish_non_exhaustive()
    }
}

impl Buffer {
    pub fn new(text: Rope) -> Self {
        Self {
            identity: Arc::new(()),
            changes: ChangeSet::new(text.slice(..)),
            text,
            version: 0,
            pending_original_text: None,
            history: History::default(),
            savepoints: Vec::new(),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            version: self.version,
            revision: self.current_revision(),
            identity: self.identity.clone(),
        }
    }

    pub fn text(&self) -> &Rope {
        &self.text
    }
    pub fn version(&self) -> i32 {
        self.version
    }
    pub fn changes(&self) -> &ChangeSet {
        &self.changes
    }
    pub fn current_revision(&self) -> usize {
        self.history.current_revision()
    }

    /// Exclude existing undo, redo and pending edits from future snapshots
    /// without removing them from the live undo tree.
    pub fn start_undo_persistence(&mut self) {
        self.history.start_persistence(!self.changes.is_empty());
    }

    /// Capture committed undo and redo branches for the current text.
    pub fn undo_snapshot(&self) -> Option<history::UndoSnapshot> {
        self.changes
            .is_empty()
            .then(|| self.history.snapshot())
            .flatten()
    }

    /// Install history for an untouched buffer after its content fingerprint was verified.
    pub fn restore_undo(&mut self, snapshot: history::UndoSnapshot) -> bool {
        if self.version != 0 || !self.changes.is_empty() || self.history.current_revision() != 0 {
            return false;
        }
        let Some(history) = snapshot.into_history(self.text.len_chars()) else {
            return false;
        };
        self.history = history;
        true
    }
    pub fn current_transaction(&self) -> Option<&Transaction> {
        self.history.current_transaction()
    }
    pub fn changes_since(&self, revision: usize) -> Option<Transaction> {
        self.history.changes_since(revision)
    }

    pub fn validate_changes(&self, changes: &ChangeSet) -> Result<(), InvalidLength> {
        if changes.len_before() != self.text.len_chars() {
            return Err(InvalidLength {
                expected: self.text.len_chars(),
                actual: changes.len_before(),
            });
        }
        Ok(())
    }

    /// Apply text and record its pending undo group before returning to the caller.
    pub fn apply(&mut self, changes: &ChangeSet) -> Result<AppliedChange, InvalidLength> {
        let applied = self.apply_changes(changes)?;
        if !changes.is_empty() {
            self.pending_original_text
                .get_or_insert_with(|| applied.before.clone());
            self.changes = std::mem::take(&mut self.changes).compose(changes.clone());
        }
        Ok(applied)
    }

    /// Replace derived content without creating an editable undo history. Text
    /// versions still advance, so snapshots captured before refresh become stale.
    pub fn apply_without_history(
        &mut self,
        changes: &ChangeSet,
    ) -> Result<AppliedChange, InvalidLength> {
        let applied = self.apply_changes(changes)?;
        self.history = History::default();
        self.clear_pending_changes();
        Ok(applied)
    }

    fn apply_changes(&mut self, changes: &ChangeSet) -> Result<AppliedChange, InvalidLength> {
        self.validate_changes(changes)?;
        let before = self.text.clone();
        if !changes.apply(&mut self.text) {
            return Err(InvalidLength {
                expected: self.text.len_chars(),
                actual: changes.len_before(),
            });
        }
        if !changes.is_empty() {
            self.version += 1;
            self.map_savepoints(changes, &before);
        }
        Ok(AppliedChange {
            before,
            changes: changes.clone(),
        })
    }

    /// Apply the next planned step before returning its metadata for observers.
    /// Intervening edits or navigation reject the plan without consuming a step.
    pub fn apply_history_step(
        &mut self,
        plan: &mut HistoryPlan,
    ) -> Result<Option<(HistoryStep, AppliedChange)>, ReplayError> {
        if !self.changes.is_empty() {
            return Err(ReplayError::PendingChanges);
        }
        if !Weak::ptr_eq(&plan.identity, &Arc::downgrade(&self.identity))
            || plan.version != self.version
            || plan.revision != self.current_revision()
        {
            return Err(ReplayError::InvalidStep);
        }
        let Some(&step) = plan.steps.as_slice().first() else {
            return Ok(None);
        };
        let transaction = self.history.replay(step).ok_or(ReplayError::InvalidStep)?;
        plan.steps.next();
        let change = self
            .apply_changes(transaction.changes())
            .expect("planned history changes match the buffer text");
        self.clear_pending_changes();
        plan.version = self.version;
        plan.revision = self.current_revision();
        Ok(Some((step, change)))
    }

    pub fn commit_changes(&mut self) -> Option<usize> {
        if self.changes.is_empty() {
            self.pending_original_text = None;
            return None;
        }
        let changes = std::mem::replace(&mut self.changes, ChangeSet::new(self.text.slice(..)));
        let original = self
            .pending_original_text
            .take()
            .expect("pending changes have original text");
        Some(self.history.commit_revision(&changes, &original))
    }

    /// Plan history without advancing its revision or materializing inverse text.
    /// Apply one step at a time with `apply_history_step`, notifying observers between steps.
    /// Undo/earlier commit pending text; redo/later refuse to discard pending edits.
    pub fn prepare_history(&mut self, action: HistoryAction) -> HistoryPlan {
        if matches!(action, HistoryAction::Undo | HistoryAction::Earlier(_)) {
            self.commit_changes();
        }
        let steps = if self.changes.is_empty() {
            self.history.plan(action)
        } else {
            Vec::new()
        };
        HistoryPlan {
            identity: Arc::downgrade(&self.identity),
            version: self.version,
            revision: self.current_revision(),
            steps: steps.into_iter(),
        }
    }

    fn clear_pending_changes(&mut self) {
        self.changes = ChangeSet::new(self.text.slice(..));
        self.pending_original_text = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_deletion_replay_publishes_normal_changes_and_preserves_snapshots() {
        let original = Rope::from("α😀界 words\r\n".repeat(20_000));
        let mut buffer = Buffer::new(original.clone());
        let snapshot = buffer.snapshot();
        let transaction = Transaction::change(
            buffer.text(),
            [(0, original.len_chars(), Some("new".into()))].into_iter(),
        );
        buffer.apply(transaction.changes()).unwrap();
        buffer.commit_changes().unwrap();
        let after_delete = buffer.snapshot();
        let mut undo = buffer.prepare_history(HistoryAction::Undo);
        let (_, applied) = buffer.apply_history_step(&mut undo).unwrap().unwrap();
        assert_eq!(applied.before(), "new");
        let mut consumer = applied.before().clone();
        assert!(applied.changes().apply(&mut consumer));
        assert_eq!(consumer, original);
        assert_eq!(buffer.text(), &original);
        assert_eq!(snapshot.text(), &original);
        assert_eq!(after_delete.text(), "new");
        assert!(!snapshot.is_current(&buffer));
        assert!(!after_delete.is_current(&buffer));
        let mut redo = buffer.prepare_history(HistoryAction::Redo);
        buffer.apply_history_step(&mut redo).unwrap().unwrap();
        assert_eq!(buffer.text(), "new");
    }

    #[test]
    fn derived_replacement_invalidates_snapshots_without_undo_or_pending_edits() {
        let mut buffer = Buffer::new(Rope::from("before\n"));
        let old = buffer.snapshot();
        let transaction =
            Transaction::change(buffer.text(), std::iter::once((0, 6, Some("after".into()))));
        buffer.apply_without_history(transaction.changes()).unwrap();
        assert_eq!(buffer.text(), "after\n");
        assert!(!old.is_current(&buffer));
        assert_eq!(buffer.version(), old.version() + 1);
        assert!(buffer.changes().is_empty());
        let mut plan = buffer.prepare_history(HistoryAction::Undo);
        assert!(buffer.apply_history_step(&mut plan).unwrap().is_none());
        assert_eq!(buffer.commit_changes(), None);
    }
    use crate::history::UndoKind;

    fn replace(buffer: &mut Buffer, from: usize, to: usize, text: &str) -> AppliedChange {
        let transaction =
            Transaction::change(buffer.text(), [(from, to, Some(text.into()))].into_iter());
        buffer.apply(transaction.changes()).unwrap()
    }

    fn navigate(buffer: &mut Buffer, action: HistoryAction) {
        let mut plan = buffer.prepare_history(action);
        while buffer.apply_history_step(&mut plan).unwrap().is_some() {}
    }

    #[test]
    fn successive_edits_share_an_undo_group_and_replay_without_pending_changes() {
        let mut buffer = Buffer::new(Rope::from("abc"));
        let change = replace(&mut buffer, 0, 1, "α");
        assert_eq!(change.before(), "abc");
        let mut original = change.before().clone();
        assert!(change.changes().apply(&mut original));
        assert_eq!(&original, buffer.text());
        replace(&mut buffer, 1, 2, "界");
        assert_eq!(buffer.version(), 2);
        let revision = buffer.commit_changes().unwrap();
        assert_eq!(buffer.current_revision(), revision);
        navigate(&mut buffer, HistoryAction::Undo);
        assert_eq!(buffer.text(), "abc");
        assert!(buffer.changes().is_empty());
        navigate(&mut buffer, HistoryAction::Redo);
        assert_eq!(buffer.text(), "α界c");
        assert_eq!(buffer.version(), 4);
        assert_eq!(buffer.commit_changes(), None);
    }

    #[test]
    fn rejected_changes_and_empty_edits_preserve_text_version_and_pending_group() {
        let mut buffer = Buffer::new(Rope::from("abc"));
        replace(&mut buffer, 0, 0, "x");
        let pending = buffer.changes().clone();
        let invalid = ChangeSet::new(Rope::from("wrong length").slice(..));
        assert_eq!(
            buffer.apply(&invalid).unwrap_err(),
            InvalidLength {
                expected: 4,
                actual: 12
            }
        );
        let identity = ChangeSet::new(buffer.text().slice(..));
        buffer.apply(&identity).unwrap();
        assert_eq!(buffer.text(), "xabc");
        assert_eq!(buffer.version(), 1);
        assert_eq!(buffer.changes(), &pending);
        navigate(&mut buffer, HistoryAction::Undo);
        assert_eq!(buffer.text(), "abc");
    }

    #[test]
    fn chronological_history_crosses_branches_without_views() {
        let mut buffer = Buffer::new(Rope::from("abc"));
        replace(&mut buffer, 0, 1, "A");
        buffer.commit_changes();
        replace(&mut buffer, 1, 2, "B");
        buffer.commit_changes();
        navigate(&mut buffer, HistoryAction::Undo);
        replace(&mut buffer, 1, 2, "Z");
        buffer.commit_changes();
        navigate(&mut buffer, HistoryAction::Earlier(UndoKind::Steps(1)));
        assert_eq!(buffer.text(), "ABc");
        navigate(&mut buffer, HistoryAction::Later(UndoKind::Steps(1)));
        assert_eq!(buffer.text(), "AZc");
        assert!(buffer.changes().is_empty());
    }
    #[test]
    fn snapshots_keep_captured_text_and_survive_history_commits() {
        let mut buffer = Buffer::new(Rope::from("abc"));
        replace(&mut buffer, 0, 1, "A");
        let snapshot = buffer.snapshot();
        assert_eq!(snapshot.text(), "Abc");
        assert_eq!(snapshot.version(), 1);
        assert_eq!(snapshot.revision(), 0);
        buffer.commit_changes();
        assert!(snapshot.is_current(&buffer));
        replace(&mut buffer, 1, 2, "B");
        assert_eq!(snapshot.text(), "Abc");
        assert!(!snapshot.is_current(&buffer));
    }

    #[test]
    fn equal_text_and_versions_cannot_revive_or_cross_buffer_snapshots() {
        let mut buffer = Buffer::new(Rope::from("abc"));
        replace(&mut buffer, 0, 1, "A");
        let snapshot = buffer.snapshot();
        let mut other = Buffer::new(Rope::from("abc"));
        replace(&mut other, 0, 1, "A");
        assert_eq!(snapshot.version(), other.version());
        assert_eq!(snapshot.text(), other.text());
        assert!(!snapshot.is_current(&other));
        navigate(&mut buffer, HistoryAction::Undo);
        navigate(&mut buffer, HistoryAction::Redo);
        assert_eq!(snapshot.text(), buffer.text());
        assert!(!snapshot.is_current(&buffer));
    }
    #[test]
    fn planned_replay_keeps_each_text_snapshot_at_its_own_revision() {
        let mut buffer = Buffer::new(Rope::from("abc"));
        replace(&mut buffer, 0, 1, "A");
        let first = buffer.commit_changes().unwrap();
        replace(&mut buffer, 1, 2, "B");
        let second = buffer.commit_changes().unwrap();
        navigate(&mut buffer, HistoryAction::Undo);
        replace(&mut buffer, 1, 2, "Z");
        let branch = buffer.commit_changes().unwrap();
        let mut plan = buffer.prepare_history(HistoryAction::Earlier(UndoKind::Steps(1)));
        assert_eq!(buffer.snapshot().revision(), branch);
        assert_eq!(buffer.text(), "AZc");
        buffer.apply_history_step(&mut plan).unwrap().unwrap();
        assert_eq!(buffer.snapshot().revision(), first);
        assert_eq!(buffer.text(), "Abc");
        buffer.apply_history_step(&mut plan).unwrap().unwrap();
        assert_eq!(buffer.snapshot().revision(), second);
        assert_eq!(buffer.text(), "ABc");
    }

    #[test]
    fn interrupted_replay_preserves_pending_edits_and_rejects_stale_steps() {
        let mut buffer = Buffer::new(Rope::from("abc"));
        replace(&mut buffer, 0, 1, "A");
        let revision = buffer.commit_changes().unwrap();
        let mut plan = buffer.prepare_history(HistoryAction::Undo);
        replace(&mut buffer, 0, 1, "Q");
        assert_eq!(
            buffer.apply_history_step(&mut plan).unwrap_err(),
            ReplayError::PendingChanges
        );
        assert_eq!(buffer.text(), "Qbc");
        assert_eq!(buffer.current_revision(), revision);
        buffer.commit_changes();
        let current = buffer.snapshot();
        assert_eq!(
            buffer.apply_history_step(&mut plan).unwrap_err(),
            ReplayError::InvalidStep
        );
        assert!(current.is_current(&buffer));
        assert_eq!(buffer.current_revision(), current.revision());
    }
    #[test]
    fn history_plans_cannot_cross_buffers_or_resume_after_returning_to_the_same_revision() {
        let mut buffer = Buffer::new(Rope::from("abc"));
        replace(&mut buffer, 0, 1, "A");
        buffer.commit_changes();
        let mut plan = buffer.prepare_history(HistoryAction::Undo);
        let mut other = Buffer::new(Rope::from("abc"));
        replace(&mut other, 0, 1, "A");
        other.commit_changes();
        assert_eq!(
            other.apply_history_step(&mut plan).unwrap_err(),
            ReplayError::InvalidStep
        );
        assert_eq!(other.text(), "Abc");
        // Foreign rejection must not consume the original plan's step.
        let (step, _) = buffer.apply_history_step(&mut plan).unwrap().unwrap();
        assert_eq!(step.revision, 1);
        assert_eq!(step.direction, history::HistoryDirection::Undo);
        assert!(buffer.apply_history_step(&mut plan).unwrap().is_none());
        let mut stale = buffer.prepare_history(HistoryAction::Redo);
        navigate(&mut buffer, HistoryAction::Redo);
        navigate(&mut buffer, HistoryAction::Undo);
        assert_eq!(buffer.current_revision(), 0);
        assert_eq!(
            buffer.apply_history_step(&mut stale).unwrap_err(),
            ReplayError::InvalidStep
        );
        assert_eq!(buffer.text(), "abc");
    }

    #[test]
    fn resetting_derived_history_rejects_a_plan_even_when_text_version_does_not_change() {
        let mut buffer = Buffer::new(Rope::from("abc"));
        replace(&mut buffer, 0, 1, "A");
        navigate(&mut buffer, HistoryAction::Undo);
        let mut plan = buffer.prepare_history(HistoryAction::Redo);
        let snapshot = buffer.snapshot();
        let identity = ChangeSet::new(buffer.text().slice(..));
        buffer.apply_without_history(&identity).unwrap();
        assert!(snapshot.is_current(&buffer));
        assert_eq!(
            buffer.apply_history_step(&mut plan).unwrap_err(),
            ReplayError::InvalidStep
        );
        assert_eq!(buffer.current_revision(), 0);
        assert_eq!(buffer.text(), "abc");
    }
}
