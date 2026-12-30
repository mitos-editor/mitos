//! Persist file buffers for an interactive workspace session.

use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fmt::Write,
    fs::{self, File},
    io::{self, BufReader, BufWriter, Write as _},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use editor_core::Selection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use view::{
    editor::{Action, TextPosition, ViewSnapshot},
    events::EditorWillExit,
    quicklist::{QuicklistEntry, QuicklistPosition, QuicklistTarget},
    tree::LayoutSnapshot,
    Editor,
};

#[derive(Clone)]
pub(super) struct SessionStore {
    workspace: Option<PathBuf>,
    file: PathBuf,
    legacy_file: Option<PathBuf>,
}

pub(super) struct SessionHook {
    _registration: event::HookRegistration,
    save_failed: Arc<AtomicBool>,
}

impl SessionHook {
    pub(super) fn save_failed(&self) -> bool {
        self.save_failed.load(Ordering::Relaxed)
    }
}

// Keep versions in separate directories so older binaries cannot replace newer state.
const SESSION_DIRECTORY: &str = "sessions/v2";
const MAX_QUICKLIST_ENTRIES: usize = 1024;
const CHECKPOINT_TEMP_PREFIX: &str = ".mitos-checkpoint-";
const CHECKPOINT_TEMP_RANDOM_LEN: usize = 6;

#[derive(PartialEq, Serialize, Deserialize)]
pub(super) struct Session {
    #[serde(default)]
    sidebar_open: bool,
    files: Vec<FileState>,
    active: Option<usize>,
    #[serde(default)]
    layout: Option<LayoutSnapshot<PaneState>>,
    #[serde(default, skip_serializing_if = "QuicklistState::is_empty")]
    quicklist: QuicklistState,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    macros: HashMap<char, String>,
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
struct QuicklistState {
    entries: Vec<(OsString, QuicklistPosition)>,
    current: Option<usize>,
}

impl QuicklistState {
    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(PartialEq, Serialize, Deserialize)]
struct FileState {
    path: OsString,
    #[serde(flatten)]
    cursor: TextPosition,
}

#[derive(PartialEq, Serialize, Deserialize)]
struct PaneState {
    file: usize,
    view: ViewSnapshot,
}

impl SessionStore {
    pub(super) fn recovery_directory(&self) -> PathBuf {
        self.file.with_extension("recovery")
    }

    pub(super) fn draft_policy_file(&self) -> PathBuf {
        self.file.with_extension("draft-policy.json")
    }

    pub(super) fn workspace(&self) -> Option<&Path> {
        self.workspace.as_deref()
    }

    pub(super) fn checkpoint(&self, file: PathBuf) -> Self {
        Self {
            workspace: self.workspace.clone(),
            file,
            legacy_file: None,
        }
    }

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
            workspace: Some(workspace),
            file,
            legacy_file: Some(legacy_file),
        })
    }

    pub(super) fn resume(directory: &Path, id: uuid::Uuid) -> Self {
        Self {
            workspace: None,
            file: directory.join(format!("{id}.json")),
            legacy_file: None,
        }
    }

    pub(super) fn remove(&self) -> io::Result<()> {
        remove_checkpoint(&self.file)
    }

    pub(super) fn restore(&self, editor: &mut Editor) -> bool {
        match self.load() {
            Ok(Some(session)) => {
                if self.open_files(editor, session) {
                    true
                } else if self.workspace.is_none() {
                    // This instance may have been empty while the workspace had
                    // another saved session.
                    editor.new_file_welcome();
                    true
                } else {
                    false
                }
            }
            Ok(None) => false,
            Err(error) => {
                log::warn!("Could not read session {:?}: {error}", self.file);
                false
            }
        }
    }

    pub(super) fn bind(self, editor: &Editor) -> SessionHook {
        let initial_sidebar = editor.sidebar_open;
        let initial_quicklist = editor.quicklist.revision();
        let had_macros = editor.registers.recorded_macros().next().is_some();
        let save_failed = Arc::new(AtomicBool::new(false));
        let failed = save_failed.clone();
        let registration = editor
            .events()
            .register_owned_hook::<EditorWillExit>(Box::new(move |event| {
                let mut session = self.capture(event.editor);
                if session.files.is_empty() {
                    if session.sidebar_open == initial_sidebar
                        && session.quicklist.is_empty()
                        && event.editor.quicklist.revision() == initial_quicklist
                        && !had_macros
                        && session.macros.is_empty()
                    {
                        return Ok(());
                    }
                    // Keep the saved file layout when only the scratch pane is open.
                    if let Ok(Some(mut previous)) = self.load() {
                        previous.sidebar_open = session.sidebar_open;
                        previous.quicklist = session.quicklist;
                        previous.macros = session.macros;
                        session = previous;
                    }
                }
                let result = self.write(&session);
                failed.store(result.is_err(), Ordering::Relaxed);
                if let Err(error) = result {
                    log::warn!("Could not save session {:?}: {error}", self.file);
                }
                Ok(())
            }));
        SessionHook {
            _registration: registration,
            save_failed,
        }
    }

    pub(super) fn load(&self) -> anyhow::Result<Option<Session>> {
        let file = if self.workspace.is_none() {
            // Windows needs write access to change the checkpoint's timestamp.
            File::options()
                .read(true)
                .write(true)
                .open(&self.file)
                .or_else(|_| File::open(&self.file))
        } else {
            File::open(&self.file).or_else(|error| {
                if error.kind() == io::ErrorKind::NotFound
                    && let Some(file) = &self.legacy_file
                {
                    File::open(file)
                } else {
                    Err(error)
                }
            })
        };
        match file {
            Ok(file) => {
                let session = serde_json::from_reader(BufReader::new(&file))?;
                if self.workspace.is_none()
                    && let Err(error) = file.set_modified(std::time::SystemTime::now())
                {
                    log::debug!("Could not refresh the terminal checkpoint age: {error}");
                }
                Ok(Some(session))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn write(&self, session: &Session) -> anyhow::Result<()> {
        write_checkpoint(&self.file, session)
    }

    pub(super) fn write_checkpoint(&self, session: &Session) -> anyhow::Result<()> {
        if session.has_content() {
            self.write(session)
        } else {
            Ok(self.remove()?)
        }
    }

    pub(super) fn capture(&self, editor: &Editor) -> Session {
        let focused_view = editor.tree.focus();
        let focused_doc = editor
            .tree
            .try_get(focused_view)
            .map(view::View::document_id);
        let mut files = Vec::new();
        let mut indexes = HashMap::new();
        let mut active = None;
        for doc in editor.documents() {
            let Some(path) = doc.path() else {
                continue;
            };
            let Some(path) = self.capture_path(path) else {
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
            files.push(FileState { path, cursor });
        }
        let layout = editor.tree.snapshot(|view| {
            let id = view.document_id();
            Some(PaneState {
                file: *indexes.get(&id)?,
                view: ViewSnapshot::capture(editor, view, |id| indexes.get(&id).copied()),
            })
        });
        Session {
            sidebar_open: editor.sidebar_open,
            files,
            active,
            layout,
            quicklist: self.capture_quicklist(editor),
            macros: editor
                .registers
                .recorded_macros()
                .map(|(name, keys)| (name, keys.to_owned()))
                .collect(),
        }
    }

    pub(super) fn open_files(&self, editor: &mut Editor, session: Session) -> bool {
        editor.sidebar_open = session.sidebar_open;
        let has_quicklist = self.restore_quicklist(editor, session.quicklist);
        editor.registers.restore_macros(session.macros);
        let has_macros = editor.registers.recorded_macros().next().is_some();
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
            let restored = has_quicklist || session.sidebar_open || has_macros;
            if restored {
                editor.new_file_welcome();
            }
            return restored;
        };
        let resolve = |index| documents.get(index).copied().flatten();
        let restored_layout = session.layout.is_some_and(|layout| {
            editor.restore_view_layout(layout, |pane| (pane.file, pane.view), resolve)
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
                doc.set_open_selection(focused, Selection::point(position));
            }
        }
        if !restored_layout {
            let padding = editor.config().scroll.padding;
            let (view, doc) = current!(editor);
            view.ensure_cursor_in_view_center(doc, padding);
        }
        true
    }

    fn capture_path(&self, path: &Path) -> Option<OsString> {
        let Some(workspace) = &self.workspace else {
            return Some(path.as_os_str().to_owned());
        };
        let path = path.canonicalize().ok().filter(|path| path.is_file())?;
        Some(path.strip_prefix(workspace).ok()?.as_os_str().to_owned())
    }

    fn capture_quicklist(&self, editor: &Editor) -> QuicklistState {
        let mut state = QuicklistState::default();
        let mut paths = HashMap::new();
        for (index, entry) in editor.quicklist.entries().iter().enumerate() {
            let QuicklistTarget::Path(path) = &entry.target else {
                continue;
            };
            let Some(path) = paths.entry(path).or_insert_with(|| self.capture_path(path)) else {
                continue;
            };
            if Some(index) == editor.quicklist.current() {
                state.current = Some(state.entries.len());
            }
            state.entries.push((path.clone(), entry.position.clone()));
            if state.entries.len() >= MAX_QUICKLIST_ENTRIES {
                break;
            }
        }
        state
    }

    fn restore_quicklist(&self, editor: &mut Editor, state: QuicklistState) -> bool {
        let mut current = None;
        let mut entries = Vec::new();
        let mut paths = HashMap::new();
        for (index, (path, position)) in state
            .entries
            .into_iter()
            .take(MAX_QUICKLIST_ENTRIES)
            .enumerate()
        {
            let Some(path) = paths.entry(path.clone()).or_insert_with(|| {
                self.existing_file(Path::new(&path))
                    .map(stdx::path::normalize)
            }) else {
                continue;
            };
            if Some(index) == state.current {
                current = Some(entries.len());
            }
            entries.push(QuicklistEntry {
                target: QuicklistTarget::Path(path.clone()),
                position,
            });
        }
        let has_entries = !entries.is_empty();
        if has_entries {
            editor.replace_quicklist(entries);
            editor.quicklist.set_current(current);
        }
        has_entries
    }

    fn existing_file(&self, path: &Path) -> Option<PathBuf> {
        if let Some(workspace) = &self.workspace {
            if path.as_os_str().is_empty()
                || !path
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
            {
                return None;
            }
            let path = workspace.join(path).canonicalize().ok()?;
            (path.starts_with(workspace) && path.is_file()).then_some(path)
        } else {
            (path.is_absolute() && path.is_file()).then(|| path.to_owned())
        }
    }
}

pub(super) fn write_checkpoint(file: &Path, value: &impl Serialize) -> anyhow::Result<()> {
    prepare_checkpoint(file, value)?.persist(file)?;
    Ok(())
}

pub(super) fn prepare_checkpoint(
    file: &Path,
    value: &impl Serialize,
) -> anyhow::Result<tempfile::NamedTempFile> {
    let directory = file.parent().expect("checkpoint has a state directory");
    fs::create_dir_all(directory)?;
    let mut temporary = tempfile::Builder::new()
        .prefix(CHECKPOINT_TEMP_PREFIX)
        .rand_bytes(CHECKPOINT_TEMP_RANDOM_LEN)
        .tempfile_in(directory)?;
    let mut writer = BufWriter::new(temporary.as_file_mut());
    serde_json::to_writer(&mut writer, value)?;
    writer.flush()?;
    drop(writer);
    temporary.as_file().sync_all()?;
    Ok(temporary)
}

pub(super) fn is_temporary_checkpoint(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    // Older releases used tempfile's default prefix and six random characters.
    name.strip_prefix(CHECKPOINT_TEMP_PREFIX)
        .or_else(|| name.strip_prefix(".tmp"))
        .is_some_and(|suffix| {
            suffix.len() == CHECKPOINT_TEMP_RANDOM_LEN
                && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
}

pub(super) fn remove_checkpoint(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

impl Session {
    pub(super) fn has_content(&self) -> bool {
        self.sidebar_open
            || !self.files.is_empty()
            || !self.quicklist.is_empty()
            || !self.macros.is_empty()
    }
}

#[cfg(test)]
mod startup_tests;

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
            sidebar_open: false,
            files: Vec::new(),
            active: None,
            layout: None,
            quicklist: QuicklistState::default(),
            macros: HashMap::new(),
        })?;
        assert!(store.load()?.unwrap().files.is_empty());
        assert!(other.load()?.is_none());
        Ok(())
    }

    #[test]
    fn legacy_snapshots_are_loaded_until_a_new_snapshot_is_saved() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let store = SessionStore::new(directory.path(), directory.path())?;
        let legacy_file = store.legacy_file.as_ref().unwrap();
        fs::create_dir_all(legacy_file.parent().unwrap())?;
        let legacy = serde_json::json!({
            "files": [{ "path": OsString::from("first.txt"), "row": 1, "col": 2 }],
            "active": 0
        });
        fs::write(legacy_file, legacy.to_string())?;
        let loaded = store.load()?.unwrap();
        assert!(loaded.macros.is_empty());
        assert_eq!(loaded.active, Some(0));
        assert!(loaded.layout.is_none());
        assert!(!loaded.sidebar_open);
        let text = editor_core::Rope::from("abc\ndef\n");
        assert_eq!(loaded.files[0].cursor.resolve(text.slice(..)), 6);

        store.write(&Session {
            sidebar_open: false,
            files: Vec::new(),
            active: None,
            layout: None,
            quicklist: QuicklistState::default(),
            macros: HashMap::new(),
        })?;
        assert!(store.load()?.unwrap().files.is_empty());
        assert_eq!(fs::read_to_string(legacy_file)?, legacy.to_string());
        Ok(())
    }

    #[test]
    fn loading_a_terminal_checkpoint_refreshes_its_age() -> anyhow::Result<()> {
        use std::time::{Duration, SystemTime};

        let directory = tempfile::tempdir()?;
        let store = SessionStore::resume(directory.path(), uuid::Uuid::new_v4());
        store.write(&Session {
            sidebar_open: false,
            files: Vec::new(),
            active: None,
            layout: None,
            quicklist: QuicklistState::default(),
            macros: HashMap::new(),
        })?;
        let old = SystemTime::now() - Duration::from_secs(60 * 60);
        File::options()
            .write(true)
            .open(&store.file)?
            .set_modified(old)?;
        assert!(store.load()?.is_some());
        assert!(fs::metadata(&store.file)?.modified()? > old + Duration::from_secs(60));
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
