//! Portable, bounded representation of the undo tree.

use super::{History, Inversion, Revision};
use editor_core::{ChangeSet, ChangeSetBuilder, Operation, Transaction};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    num::NonZeroUsize,
    time::{Duration, Instant},
};

const MAX_REVISIONS: usize = 1024;
const MAX_OPERATIONS: usize = 16_384;
const MAX_TEXT_BYTES: usize = 256 * 1024;

#[derive(Deserialize, Serialize)]
pub struct UndoSnapshot {
    current: usize,
    root_child: Option<NonZeroUsize>,
    revisions: Vec<SavedRevision>,
}

#[derive(Deserialize, Serialize)]
struct SavedRevision {
    parent: usize,
    last_child: Option<NonZeroUsize>,
    elapsed_ms: u64,
    changes: Vec<Edit>,
    inverse: Vec<Edit>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Edit {
    Retain(usize),
    Delete(usize),
    Insert(String),
}

struct Budget {
    operations: usize,
    text_bytes: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            operations: MAX_OPERATIONS,
            text_bytes: MAX_TEXT_BYTES,
        }
    }
}

impl Budget {
    fn use_operations(&mut self, count: usize) -> Option<()> {
        self.operations = self.operations.checked_sub(count)?;
        Some(())
    }

    fn use_text(&mut self, bytes: usize) -> Option<()> {
        self.text_bytes = self.text_bytes.checked_sub(bytes)?;
        Some(())
    }

    fn capture<T>(
        &mut self,
        operations: &[Operation<T>],
        bytes: impl Fn(&T) -> usize,
        to_string: impl Fn(&T) -> String,
    ) -> Option<Vec<Edit>> {
        self.use_operations(operations.len())?;
        operations
            .iter()
            .map(|operation| {
                Some(match operation {
                    Operation::Retain(n) => Edit::Retain(*n),
                    Operation::Delete(n) => Edit::Delete(*n),
                    Operation::Insert(text) => {
                        self.use_text(bytes(text))?;
                        Edit::Insert(to_string(text))
                    }
                })
            })
            .collect()
    }
}

impl History {
    pub(crate) fn start_persistence(&mut self, pending: bool) {
        // An open undo group can already contain private edits.
        self.persistent_start = self.revisions.len() + usize::from(pending);
    }

    pub(crate) fn snapshot(&self) -> Option<UndoSnapshot> {
        let recent = self.revisions.get(self.persistent_start..)?;
        if recent.is_empty() || recent.len() > MAX_REVISIONS {
            return None;
        }
        // Undo can cross the recording boundary and branch from a different
        // private revision. Keep only the tree connected to the current text.
        let mut root = self.current;
        while root >= self.persistent_start {
            root = self.revisions[root].parent;
        }
        let mut ids = HashMap::from([(root, 0)]);
        let mut branch = Vec::new();
        for (i, revision) in recent.iter().enumerate() {
            if ids.contains_key(&revision.parent) {
                branch.push(revision);
                ids.insert(self.persistent_start + i, branch.len());
            }
        }
        if branch.is_empty() {
            return None;
        }

        let child = |revision: &Revision| NonZeroUsize::new(*ids.get(&revision.last_child?.get())?);
        let root = &self.revisions[root];
        let mut budget = Budget::default();
        let revisions = branch
            .into_iter()
            .map(|revision| {
                let changes = budget.capture(
                    revision.transaction.changes().changes(),
                    |text| text.len(),
                    ToString::to_string,
                )?;
                let inverse = match &revision.inversion {
                    Inversion::Copied(transaction) => budget.capture(
                        transaction.changes().changes(),
                        |text| text.len(),
                        ToString::to_string,
                    )?,
                    Inversion::Shared(operations) => {
                        budget.capture(operations, |text| text.len(), ToString::to_string)?
                    }
                };
                Some(SavedRevision {
                    parent: ids[&revision.parent],
                    last_child: child(revision),
                    elapsed_ms: revision
                        .timestamp
                        .duration_since(root.timestamp)
                        .as_millis()
                        .try_into()
                        .ok()?,
                    changes,
                    inverse,
                })
            })
            .collect::<Option<_>>()?;
        Some(UndoSnapshot {
            current: ids[&self.current],
            root_child: child(root),
            revisions,
        })
    }
}

impl UndoSnapshot {
    pub(crate) fn into_history(self, current_len: usize) -> Option<History> {
        let count = self.revisions.len();
        let limit = current_len.checked_add(MAX_TEXT_BYTES)?;
        if count == 0 || count > MAX_REVISIONS || self.current > count {
            return None;
        }
        let last_ms = self.revisions.last()?.elapsed_ms;
        let now = Instant::now();
        let epoch = now.checked_sub(Duration::from_millis(last_ms));
        let mut history = History::default();
        history.revisions[0].timestamp = epoch.unwrap_or(now);
        history.revisions[0].last_child = self.root_child;
        let mut budget = Budget::default();
        let mut lengths = vec![None; count + 1];
        lengths[self.current] = Some(current_len);
        let mut previous_ms = 0;
        for saved in self.revisions {
            let index = history.revisions.len();
            if saved.parent >= index || saved.elapsed_ms < previous_ms || saved.elapsed_ms > last_ms
            {
                return None;
            }
            previous_ms = saved.elapsed_ms;
            let changes = decode(saved.changes, limit, &mut budget)?;
            let inverse = decode(saved.inverse, limit, &mut budget)?;
            if changes.len_before() != inverse.len_after()
                || changes.len_after() != inverse.len_before()
            {
                return None;
            }
            set_length(&mut lengths[saved.parent], changes.len_before())?;
            set_length(&mut lengths[index], changes.len_after())?;
            history.revisions.push(Revision {
                parent: saved.parent,
                last_child: saved.last_child,
                transaction: Transaction::from(changes),
                inversion: Inversion::Copied(Transaction::from(inverse)),
                timestamp: epoch
                    .and_then(|epoch| epoch.checked_add(Duration::from_millis(saved.elapsed_ms)))
                    .unwrap_or(now),
            });
        }
        for (index, revision) in history.revisions.iter().enumerate() {
            if let Some(child) = revision.last_child
                && (child.get() <= index || history.revisions.get(child.get())?.parent != index)
            {
                return None;
            }
        }
        history.current = self.current;
        Some(history)
    }
}

fn set_length(slot: &mut Option<usize>, value: usize) -> Option<()> {
    (*slot.get_or_insert(value) == value).then_some(())
}

fn decode(operations: Vec<Edit>, limit: usize, budget: &mut Budget) -> Option<ChangeSet> {
    budget.use_operations(operations.len())?;
    let mut builder = ChangeSetBuilder::with_capacity(operations.len());
    let (mut before, mut after) = (limit, limit);
    for operation in operations {
        match operation {
            Edit::Retain(count) => {
                before = before.checked_sub(count)?;
                after = after.checked_sub(count)?;
                builder.retain(count);
            }
            Edit::Delete(count) => {
                before = before.checked_sub(count)?;
                builder.delete(count);
            }
            Edit::Insert(text) => {
                budget.use_text(text.len())?;
                after = after.checked_sub(text.chars().count())?;
                builder.insert(text.into());
            }
        }
    }
    Some(builder.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history::UndoKind, Buffer, HistoryAction};
    use editor_core::Rope;

    fn replace(buffer: &mut Buffer, text: &str) {
        let transaction = Transaction::change(
            buffer.text(),
            std::iter::once((0, buffer.text().len_chars(), Some(text.into()))),
        );
        buffer.apply(transaction.changes()).unwrap();
        buffer.commit_changes().unwrap();
    }

    fn replay(buffer: &mut Buffer, action: HistoryAction) {
        let mut plan = buffer.prepare_history(action);
        while buffer.apply_history_step(&mut plan).unwrap().is_some() {}
    }

    #[test]
    fn persistence_excludes_open_groups_and_disconnected_branches() {
        let mut buffer = Buffer::new(Rope::from("first"));
        replace(&mut buffer, "second");
        let change = Transaction::change(buffer.text(), [(0, 6, Some("third".into()))].into_iter());
        buffer.apply(change.changes()).unwrap();
        buffer.start_undo_persistence();
        buffer.commit_changes().unwrap();
        assert!(buffer.undo_snapshot().is_none());

        replace(&mut buffer, "other branch");
        replay(&mut buffer, HistoryAction::Undo);
        replay(&mut buffer, HistoryAction::Undo);
        replace(&mut buffer, "fourth");
        replace(&mut buffer, "fifth");
        replay(&mut buffer, HistoryAction::Undo);

        let snapshot = buffer.undo_snapshot().unwrap();
        assert_eq!(snapshot.revisions.len(), 2);
        let mut reopened = Buffer::new(buffer.text().clone());
        assert!(reopened.restore_undo(snapshot));
        replay(&mut reopened, HistoryAction::Redo);
        assert_eq!(reopened.text().to_string(), "fifth");
        replay(&mut reopened, HistoryAction::Earlier(UndoKind::Steps(10)));
        assert_eq!(reopened.text().to_string(), "second");
    }

    #[test]
    fn restores_branches_and_rejects_an_invalid_parent() {
        let mut buffer = Buffer::new(Rope::from("first"));
        replace(&mut buffer, "second");
        replay(&mut buffer, HistoryAction::Undo);
        replace(&mut buffer, "third");
        let snapshot = buffer.undo_snapshot().unwrap();
        let mut reopened = Buffer::new(buffer.text().clone());
        assert!(reopened.restore_undo(snapshot));
        replay(&mut reopened, HistoryAction::Earlier(UndoKind::Steps(1)));
        assert_eq!(reopened.text().to_string(), "second");
        replay(&mut reopened, HistoryAction::Later(UndoKind::Steps(1)));
        assert_eq!(reopened.text().to_string(), "third");
        replay(&mut reopened, HistoryAction::Undo);
        assert_eq!(reopened.text().to_string(), "first");
        replay(&mut reopened, HistoryAction::Redo);
        assert_eq!(reopened.text().to_string(), "third");

        let mut damaged = buffer.undo_snapshot().unwrap();
        damaged.revisions[0].parent = 1;
        let mut unchanged = Buffer::new(buffer.text().clone());
        assert!(!unchanged.restore_undo(damaged));
        assert_eq!(unchanged.current_revision(), 0);
    }
}
