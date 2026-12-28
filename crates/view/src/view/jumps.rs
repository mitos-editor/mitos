//! Per-view jump history and how saved selections follow document edits.

use super::View;
use crate::{Document, DocumentId, ViewId};
use editor_core::{ChangeSet, Selection, Transaction};
use std::collections::{HashMap, HashSet, VecDeque};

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

impl View {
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
    use super::*;
    use arc_swap::ArcSwap;
    use editor_config::{Config, GutterConfig};
    use editor_core::Rope;
    use language::syntax;
    use std::sync::Arc;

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
