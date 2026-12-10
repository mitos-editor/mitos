//! Persist file buffers for an interactive workspace session.

use std::{
    collections::HashMap,
    ffi::OsString,
    fmt::Write,
    fs::{self, File},
    io::{self, BufReader, BufWriter, Write as _},
    path::{Component, Path, PathBuf},
};

use editor_core::Selection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use view::{
    editor::{Action, TextPosition, ViewSnapshot},
    events::EditorWillExit,
    tree::LayoutSnapshot,
    Editor,
};

pub(super) struct SessionStore {
    workspace: PathBuf,
    file: PathBuf,
    legacy_file: PathBuf,
}

// Keep versions in separate directories so older binaries cannot replace newer state.
const SESSION_DIRECTORY: &str = "sessions/v2";

#[derive(Serialize, Deserialize)]
struct Session {
    files: Vec<FileState>,
    active: Option<usize>,
    #[serde(default)]
    layout: Option<LayoutSnapshot<PaneState>>,
}

#[derive(Serialize, Deserialize)]
struct FileState {
    path: OsString,
    #[serde(flatten)]
    cursor: TextPosition,
}

#[derive(Serialize, Deserialize)]
struct PaneState {
    file: usize,
    view: ViewSnapshot,
}

impl SessionStore {
    pub(super) fn new(state_dir: &Path, workspace: &Path) -> io::Result<Self> {
        let workspace = workspace.canonicalize()?;
        let digest = Sha256::digest(workspace.as_os_str().as_encoded_bytes());
        let mut filename = String::with_capacity(digest.len() * 2 + ".json".len());
        for byte in digest {
            write!(filename, "{byte:02x}").expect("writing to a String is infallible");
        }
        filename.push_str(".json");
        let file = state_dir.join(SESSION_DIRECTORY).join(&filename);
        let legacy_file = state_dir.join("sessions/v1").join(filename);
        Ok(Self {
            workspace,
            file,
            legacy_file,
        })
    }

    pub(super) fn restore(&self, editor: &mut Editor) -> bool {
        match self.load() {
            Ok(Some(session)) => self.open_files(editor, session),
            Ok(None) => false,
            Err(error) => {
                log::warn!("Could not read session {:?}: {error}", self.file);
                false
            }
        }
    }

    pub(super) fn bind(self, editor: &Editor) -> event::HookRegistration {
        editor
            .events()
            .register_owned_hook::<EditorWillExit>(Box::new(move |event| {
                if let Err(error) = self.write(&self.capture(event.editor)) {
                    log::warn!("Could not save session {:?}: {error}", self.file);
                }
                Ok(())
            }))
    }

    fn load(&self) -> anyhow::Result<Option<Session>> {
        let file = File::open(&self.file).or_else(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                File::open(&self.legacy_file)
            } else {
                Err(error)
            }
        });
        match file {
            Ok(file) => Ok(Some(serde_json::from_reader(BufReader::new(file))?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn write(&self, session: &Session) -> anyhow::Result<()> {
        let directory = self
            .file
            .parent()
            .expect("session file has a state directory");
        fs::create_dir_all(directory)?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        let mut writer = BufWriter::new(temporary.as_file_mut());
        serde_json::to_writer(&mut writer, session)?;
        writer.flush()?;
        drop(writer);
        temporary.as_file().sync_all()?;
        temporary.persist(&self.file)?;
        Ok(())
    }

    fn capture(&self, editor: &Editor) -> Session {
        let focused_view = editor.tree.focus();
        let focused_doc = editor
            .tree
            .try_get(focused_view)
            .map(view::View::document_id);
        let mut files = Vec::new();
        let mut indexes = HashMap::new();
        let mut active = None;
        for doc in editor.documents() {
            let Some(path) = doc
                .path()
                .and_then(|path| path.canonicalize().ok())
                .filter(|path| path.is_file())
            else {
                continue;
            };
            let Ok(path) = path.strip_prefix(&self.workspace) else {
                continue;
            };
            let selection = editor
                .tree
                .views()
                .filter_map(|(view, focused)| {
                    let priority = (view.document_id() == doc.id(), focused);
                    Some((priority, doc.try_selection(view.id)?))
                })
                .max_by_key(|(priority, _)| *priority)
                .map(|(_, selection)| selection);
            let text = doc.text().slice(..);
            let cursor = selection.map_or(TextPosition::default(), |selection| {
                TextPosition::capture(text, selection.primary().cursor(text))
            });

            if focused_doc == Some(doc.id()) {
                active = Some(files.len());
            }
            indexes.insert(doc.id(), files.len());
            files.push(FileState {
                path: path.as_os_str().to_owned(),
                cursor,
            });
        }
        let layout = editor.tree.snapshot(|view| {
            let id = view.document_id();
            Some(PaneState {
                file: *indexes.get(&id)?,
                view: ViewSnapshot::capture(editor.document(id)?, view.id),
            })
        });
        Session {
            files,
            active,
            layout,
        }
    }

    fn open_files(&self, editor: &mut Editor, session: Session) -> bool {
        let documents: Vec<_> = session
            .files
            .iter()
            .map(|file| {
                let path = self.existing_file(Path::new(&file.path))?;
                editor
                    .open(&path, Action::Load)
                    .inspect_err(|error| log::warn!("Could not restore file {path:?}: {error}"))
                    .ok()
            })
            .collect();
        let Some(first) = documents.iter().flatten().next().copied() else {
            return false;
        };
        let resolve = |index| documents.get(index).copied().flatten();
        let restored_layout = session.layout.is_some_and(|layout| {
            editor.restore_view_layout(layout, |pane| Some((resolve(pane.file)?, pane.view)))
        });
        if !restored_layout {
            let active = session.active.and_then(resolve).unwrap_or(first);
            editor.switch(active, Action::VerticalSplit);
        }

        let focused = editor.tree.focus();
        for (id, file) in documents.into_iter().zip(session.files) {
            let Some(id) = id else { continue };
            let doc = doc_mut!(editor, &id);
            // A restored pane has its own cursor. Use the file cursor for hidden buffers
            // and for a session created by an earlier release.
            if !restored_layout || doc.try_selection(focused).is_none() {
                let position = file.cursor.resolve(doc.text().slice(..));
                doc.set_selection(focused, Selection::point(position));
            }
        }
        if !restored_layout {
            let padding = editor.config().scroll.padding;
            let (view, doc) = current!(editor);
            view.ensure_cursor_in_view_center(doc, padding);
        }
        true
    }

    fn existing_file(&self, relative: &Path) -> Option<PathBuf> {
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return None;
        }
        let path = self.workspace.join(relative).canonicalize().ok()?;
        (path.starts_with(&self.workspace) && path.is_file()).then_some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_are_isolated_by_workspace_and_can_replace_invalid_state() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let state = directory.path().join("state");
        let root = directory.path().join("workspace");
        fs::create_dir(&root)?;
        let store = SessionStore::new(&state, &root)?;
        let other = SessionStore::new(&state, directory.path())?;
        assert!(store.load()?.is_none());
        fs::create_dir_all(store.file.parent().unwrap())?;
        fs::write(&store.file, "{")?;
        assert!(store.load().is_err());
        store.write(&Session {
            files: Vec::new(),
            active: None,
            layout: None,
        })?;
        assert!(store.load()?.unwrap().files.is_empty());
        assert!(other.load()?.is_none());
        Ok(())
    }

    #[test]
    fn legacy_snapshots_are_loaded_until_a_new_snapshot_is_saved() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let store = SessionStore::new(directory.path(), directory.path())?;
        fs::create_dir_all(store.legacy_file.parent().unwrap())?;
        let legacy = serde_json::json!({
            "files": [{ "path": OsString::from("first.txt"), "row": 1, "col": 2 }],
            "active": 0
        });
        fs::write(&store.legacy_file, legacy.to_string())?;
        let loaded = store.load()?.unwrap();
        assert_eq!(loaded.active, Some(0));
        assert!(loaded.layout.is_none());
        let text = editor_core::Rope::from("abc\ndef\n");
        assert_eq!(loaded.files[0].cursor.resolve(text.slice(..)), 6);

        store.write(&Session {
            files: Vec::new(),
            active: None,
            layout: None,
        })?;
        assert!(store.load()?.unwrap().files.is_empty());
        assert_eq!(fs::read_to_string(&store.legacy_file)?, legacy.to_string());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn session_paths_cannot_escape_through_parent_components_or_symlinks() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("workspace");
        fs::create_dir(&root)?;
        let outside = directory.path().join("outside");
        fs::write(&outside, "")?;
        std::os::unix::fs::symlink(&outside, root.join("link"))?;
        let store = SessionStore::new(directory.path(), &root)?;
        assert!(store.existing_file(Path::new("../outside")).is_none());
        assert!(store.existing_file(&outside).is_none());
        assert!(store.existing_file(Path::new("link")).is_none());
        Ok(())
    }
}
