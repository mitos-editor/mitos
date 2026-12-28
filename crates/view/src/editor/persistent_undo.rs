//! Restore undo only when the decoded file matches the text that was saved.

use super::persistence::StateFile;
use buffer::history::UndoSnapshot;
use editor_core::Rope;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fmt::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone)]
pub(super) struct UndoStore {
    directory: PathBuf,
}

#[derive(Deserialize, Serialize)]
struct Record {
    time: SystemTime,
    fingerprint: [u8; 32],
    history: UndoSnapshot,
}

impl UndoStore {
    pub(super) fn new(directory: &Path) -> Self {
        Self {
            directory: directory.join("undo-v1"),
        }
    }

    fn file(&self, path: &Path) -> StateFile {
        let normalized = stdx::path::canonicalize_existing(path);
        let digest = Sha256::digest(normalized.as_os_str().as_encoded_bytes());
        let mut name = String::with_capacity(digest.len() * 2 + ".json".len());
        for byte in digest {
            write!(name, "{byte:02x}").expect("writing to a String is infallible");
        }
        name.push_str(".json");
        StateFile::new(&self.directory, &name)
    }

    pub(super) fn load(&self, path: &Path, text: &Rope) -> Option<UndoSnapshot> {
        let record: Option<Record> = self.file(path).load().unwrap_or_else(|error| {
            log::warn!("Could not read persistent undo for {path:?}: {error}");
            None
        });
        let record = record?;
        (record.fingerprint == fingerprint(text)).then_some(record.history)
    }

    pub(super) fn write(&self, path: &Path, text: &Rope, time: SystemTime, history: UndoSnapshot) {
        let record = Record {
            time,
            fingerprint: fingerprint(text),
            history,
        };
        if let Err(error) = self.file(path).merge(|current: &mut Option<Record>| {
            if current.as_ref().is_none_or(|current| current.time <= time) {
                *current = Some(record);
            }
        }) {
            log::warn!("Could not save persistent undo for {path:?}: {error}");
        }
    }
}

fn fingerprint(text: &Rope) -> [u8; 32] {
    let mut digest = Sha256::new();
    for chunk in text.chunks() {
        digest.update(chunk.as_bytes());
    }
    digest.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{tests::editor_with_config, Action};
    use crate::Editor;
    use editor_core::Transaction;

    fn with_undo(directory: &Path) -> (Editor, tempfile::TempDir) {
        let (mut editor, store) = editor_with_config("#[|x]#\n", |config| {
            config.files.persistent_undo = true;
        });
        editor.set_history_directory(directory);
        (editor, store)
    }

    #[tokio::test]
    async fn save_and_reopen_restores_undo_only_for_matching_text() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let file = directory.path().join("notes.txt");
        std::fs::write(&file, "old\n")?;
        let (mut original, _store) = with_undo(directory.path());
        let id = original.open(&file, Action::Replace)?;
        {
            let (view, doc) = current!(original);
            let edit = Transaction::change(doc.text(), std::iter::once((0, 3, Some("new".into()))));
            crate::editing::apply(doc, &edit, view.id)?;
            doc.commit_changes();
        }
        original.save(id, None::<PathBuf>, false)?;
        original.flush_writes().await?;

        let (mut reopened, _store) = with_undo(directory.path());
        reopened.open(&file, Action::Replace)?;
        let doc = doc_mut!(reopened);
        assert!(!doc.is_modified());
        assert!(doc.undo());
        assert_eq!(doc.text().to_string(), "old\n");
        assert!(doc.is_modified());
        assert!(doc.redo());
        assert!(!doc.is_modified());

        std::fs::write(&file, "alt\n")?;
        let (mut changed, _store) = with_undo(directory.path());
        changed.open(&file, Action::Replace)?;
        assert!(!doc_mut!(changed).undo());
        assert_eq!(doc!(changed).text().to_string(), "alt\n");
        Ok(())
    }
}
