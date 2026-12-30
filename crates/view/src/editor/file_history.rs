//! Recent files and their last cursor positions.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use editor_core::Selection;
use serde::{Deserialize, Serialize};

use super::{
    persistence::{timestamp, StateFile},
    Editor, TextPosition,
};
use crate::{Document, DocumentId, ViewId};

const MAX_FILES: usize = 100;
const MAX_PATH_BYTES: usize = 1024;

fn is_git_edit_file(path: &Path) -> bool {
    // Git reuses these paths for different messages and rebase plans.
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("COMMIT_EDITMSG" | "MERGE_MSG" | "TAG_EDITMSG" | "git-rebase-todo")
    )
}

#[derive(Clone, Deserialize, Serialize)]
struct Entry {
    path: OsString,
    position: TextPosition,
    visited: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    edits: Vec<TextPosition>,
}

pub(super) struct FileHistory {
    store: StateFile,
    saved: Vec<Entry>,
    pending: Vec<Entry>,
}

impl FileHistory {
    fn new(directory: &Path) -> Self {
        let store = StateFile::new(directory, "recent-files-v1.json");
        let saved = store.load().unwrap_or_else(|error| {
            log::warn!("Could not read recent files: {error}");
            Vec::new()
        });
        Self {
            store,
            saved,
            pending: Vec::new(),
        }
    }

    fn remember(&mut self, path: &Path, position: TextPosition, edits: Vec<TextPosition>) {
        let path = path.as_os_str();
        if path.as_encoded_bytes().len() > MAX_PATH_BYTES {
            return;
        }
        merge_entries(
            &mut self.pending,
            [Entry {
                path: path.to_owned(),
                position,
                visited: timestamp(),
                edits,
            }],
        );
    }

    fn flush(self) {
        if !self.pending.is_empty()
            && let Err(error) = self
                .store
                .merge(|entries| merge_entries(entries, self.pending))
        {
            log::warn!("Could not save recent files: {error}");
        }
    }
}

fn merge_entries(entries: &mut Vec<Entry>, pending: impl IntoIterator<Item = Entry>) {
    for entry in pending {
        if let Some(old) = entries.iter_mut().find(|old| old.path == entry.path) {
            if old.visited <= entry.visited {
                *old = entry;
            }
        } else {
            entries.push(entry);
        }
    }
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.visited));
    entries.truncate(MAX_FILES);
}

impl Editor {
    /// Set up file history for an interactive frontend before opening its initial files.
    pub fn enable_file_history(&mut self, directory: &Path) {
        if self.config().files.history {
            self.file_history = Some(FileHistory::new(directory));
        }
    }

    pub fn recent_files(&mut self) -> Vec<(PathBuf, usize)> {
        if let Some(view) = self.tree.try_get(self.tree.focus()) {
            self.remember_file_position(view.document_id(), view.id);
        }
        let Some(history) = &self.file_history else {
            return Vec::new();
        };
        let mut entries = history
            .store
            .load()
            .unwrap_or_else(|_| history.saved.clone());
        merge_entries(&mut entries, history.pending.iter().cloned());
        entries
            .into_iter()
            .map(|entry| (PathBuf::from(entry.path), entry.position.row()))
            .filter(|(path, _)| path.is_absolute() && !is_git_edit_file(path))
            .collect()
    }

    pub(super) fn restore_file_position(&self, document: &mut Document) {
        let Some(history) = &self.file_history else {
            return;
        };
        let Some(path) = document.path() else { return };
        if is_git_edit_file(path) {
            return;
        }
        let entry = history
            .pending
            .iter()
            .chain(&history.saved)
            .find(|entry| entry.path == path.as_os_str());
        if let Some(entry) = entry {
            let position = entry.position.resolve(document.text().slice(..));
            document.pending_navigation = Some(Selection::point(position));
            document.restore_edit_locations(&entry.edits);
        }
    }

    pub(super) fn remember_file_position(&mut self, document: DocumentId, view: ViewId) {
        let Some(history) = &mut self.file_history else {
            return;
        };
        let Some(document) = self.documents.get(&document) else {
            return;
        };
        if document.is_binary() {
            return;
        }
        if let (Some(path), Some(selection)) = (document.path(), document.try_selection(view))
            && !is_git_edit_file(path)
        {
            let text = document.text().slice(..);
            history.remember(
                path,
                TextPosition::capture(text, selection.primary().cursor(text)),
                document.saved_edit_locations(),
            );
        }
    }

    /// Record panes with the focused position winning when a file has multiple views.
    pub fn flush_file_history(&mut self) {
        if self.file_history.is_none() {
            return;
        }
        let focus = self.tree.focus();
        let views: Vec<_> = self
            .tree
            .views()
            .map(|(view, _)| (view.id, view.document_id()))
            .collect();
        for &(view, doc) in views.iter().filter(|(view, _)| *view != focus) {
            self.remember_file_position(doc, view);
        }
        if let Some((view, doc)) = views.into_iter().find(|(view, _)| *view == focus) {
            self.remember_file_position(doc, view);
        }
        if let Some(history) = self.file_history.take() {
            history.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{tests::editor, Action};
    use editor_core::{movement::Direction, Transaction};

    #[tokio::test]
    async fn ignores_saved_history_for_git_edit_files() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = stdx::path::canonicalize(directory.path()).join("COMMIT_EDITMSG");
        let contents = "subject\n\nbody\n";
        std::fs::write(&path, contents)?;
        let position = TextPosition::capture(editor_core::Rope::from(contents).slice(..), 10);
        let mut history = FileHistory::new(directory.path());
        history.remember(&path, position.clone(), vec![position]);
        history.flush();

        let (mut editor, _store) = editor("#[|x]#\n");
        editor.enable_file_history(directory.path());
        editor.open(&path, Action::Replace)?;
        let (view, doc) = current!(editor);
        assert_eq!(
            doc.selection(view.id)
                .primary()
                .cursor(doc.text().slice(..)),
            0
        );
        assert_eq!(doc.edit_location(view.id, Direction::Backward, 1), None);
        assert!(editor.recent_files().is_empty());
        assert!(editor.file_history.as_ref().unwrap().pending.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn remembers_closed_files_without_overwriting_newer_visits_from_another_editor(
    ) -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let first = directory.path().join("first.txt");
        let second = directory.path().join("second.txt");
        std::fs::write(&first, "abc\ndé尾\n")?;
        std::fs::write(&second, "abc\ndef\n")?;

        let (mut original, _store) = editor("#[|x]#\n");
        let (mut newer, _store) = editor("#[|x]#\n");
        original.enable_file_history(directory.path());
        newer.enable_file_history(directory.path());

        original.open(&first, Action::Replace)?;
        let (view, doc) = current!(original);
        doc.set_selection(view.id, Selection::point(2));
        original.open(&second, Action::Replace)?;
        original.new_file(Action::Replace);

        newer.open(&first, Action::Replace)?;
        let (view, doc) = current!(newer);
        doc.set_selection(view.id, Selection::point(6));
        newer.quit();
        original.quit();

        let (mut reopened, _store) = editor("#[|x]#\n");
        reopened.enable_file_history(directory.path());
        let paths: Vec<_> = reopened
            .recent_files()
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        assert_eq!(
            paths,
            [
                stdx::path::canonicalize(&first),
                stdx::path::canonicalize(&second)
            ]
        );
        reopened.open(&first, Action::Replace)?;
        let (view, doc) = current_ref!(reopened);
        assert_eq!(
            doc.selection(view.id)
                .primary()
                .cursor(doc.text().slice(..)),
            6
        );
        Ok(())
    }

    #[tokio::test]
    async fn remembers_recent_edit_locations_when_reopening_a_saved_file() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("notes.txt");
        std::fs::write(&path, "abc\ndef\n")?;

        let (mut original, _store) = editor("#[|x]#\n");
        original.enable_file_history(directory.path());
        let id = original.open(&path, Action::Replace)?;
        for (position, text) in [(1, "X"), (0, "Y")] {
            let doc = doc!(original);
            let edit = Transaction::change(
                doc.text(),
                [(position, position, Some(text.into()))].into_iter(),
            );
            original.apply_document_changes(id, doc.version(), edit.changes())?;
        }
        original.save(id, None::<PathBuf>, false)?;
        original.flush_writes().await?;
        original.quit();

        let (mut reopened, _store) = editor("#[|x]#\n");
        reopened.enable_file_history(directory.path());
        reopened.open(&path, Action::Replace)?;
        let (view, doc) = current!(reopened);
        assert_eq!(doc.edit_location(view.id, Direction::Backward, 1), Some(1));
        assert_eq!(doc.edit_location(view.id, Direction::Backward, 1), Some(3));
        assert_eq!(doc.edit_location(view.id, Direction::Backward, 1), None);
        assert_eq!(doc.edit_location(view.id, Direction::Forward, 1), Some(1));
        Ok(())
    }
}
