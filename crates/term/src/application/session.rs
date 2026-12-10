//! Persist file buffers for an interactive workspace session.

use std::{
    ffi::OsString,
    fmt::Write,
    fs::{self, File},
    io::{self, BufReader, BufWriter, Write as _},
    path::{Component, Path, PathBuf},
};

use editor_core::{
    coords_at_pos, line_ending::line_end_char_index, pos_at_coords, Position, Selection,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stdx::rope::LINE_TYPE;
use view::{editor::Action, events::EditorWillExit, Editor};

pub(super) struct SessionStore {
    workspace: PathBuf,
    file: PathBuf,
}

// Keep versions in separate directories so older binaries cannot replace newer state.
const SESSION_DIRECTORY: &str = "sessions/v1";

#[derive(Serialize, Deserialize)]
struct Session {
    files: Vec<FileState>,
    active: Option<usize>,
}

#[derive(Serialize, Deserialize)]
struct FileState {
    path: OsString,
    row: usize,
    col: usize,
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
        let file = state_dir.join(SESSION_DIRECTORY).join(filename);
        Ok(Self { workspace, file })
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
        match File::open(&self.file) {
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
            let position = selection.map_or(Position::default(), |selection| {
                coords_at_pos(text, selection.primary().cursor(text))
            });

            if focused_doc == Some(doc.id()) {
                active = Some(files.len());
            }
            files.push(FileState {
                path: path.as_os_str().to_owned(),
                row: position.row,
                col: position.col,
            });
        }
        Session { files, active }
    }

    fn open_files(&self, editor: &mut Editor, session: Session) -> bool {
        let mut first = true;
        let mut active = None;
        for (index, file) in session.files.into_iter().enumerate() {
            let Some(path) = self.existing_file(Path::new(&file.path)) else {
                continue;
            };
            let action = if first {
                Action::VerticalSplit
            } else {
                Action::Load
            };
            let id = match editor.open(&path, action) {
                Ok(id) => id,
                Err(error) => {
                    log::warn!("Could not restore file {path:?}: {error}");
                    continue;
                }
            };
            first = false;
            let doc = doc_mut!(editor, &id);
            let text = doc.text().slice(..);
            let row = file.row.min(text.len_lines(LINE_TYPE) - 1);
            let position = pos_at_coords(text, Position::new(row, file.col), false)
                .min(line_end_char_index(&text, row));
            doc.set_selection(editor.tree.focus(), Selection::point(position));
            if session.active == Some(index) {
                active = Some(id);
            }
        }
        if let Some(id) = active.filter(|id| view!(editor).document_id() != *id) {
            editor.switch(id, Action::Replace);
        }
        if !first {
            let padding = editor.config().scroll.padding;
            let (view, doc) = current!(editor);
            view.ensure_cursor_in_view_center(doc, padding);
        }
        !first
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
        })?;
        assert!(store.load()?.unwrap().files.is_empty());
        assert!(other.load()?.is_none());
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
