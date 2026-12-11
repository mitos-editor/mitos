//! Opt-in snapshots of dirty file buffers, owned by a recovery instance.

use super::{
    draft_policy::{DraftAccess, WorkspacePolicy},
    recovery::Instance,
    session::{prepare_checkpoint, remove_checkpoint},
};
use crate::{
    compositor::{Component, Context, DrawContext, Event, EventResult},
    job::Callback,
    key,
    ui::{change_review::ReviewView, overlay::overlaid, Picker, PickerColumn, Popup},
};
use anyhow::{bail, Context as _};
use command_line::Args;
use editor_core::{Rope, Transaction};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs::{self, File},
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};
use tui::{buffer::Buffer, widgets::Cell};
use view::{
    editor::{Action, FileLoader, LoadedFile},
    events::{DocumentDidClose, DocumentDidSave},
    features::change_review::Review,
    graphics::Rect,
    Document, DocumentId, Editor,
};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_RECORD_BYTES: u64 = 8 * MAX_BYTES as u64;
const MAX_DRAFTS: usize = 32;
const PREVIEW_ID: &str = "draft-recovery";

pub(super) struct Drafts {
    access: DraftAccess,
    task: Option<tokio::task::JoinHandle<()>>,
    hooks: Option<[event::HookRegistration; 2]>,
}

#[derive(Clone)]
pub(super) struct DraftWriter(Arc<Writer>);

struct Writer {
    directory: PathBuf,
    workspace: PathBuf,
    policy: WorkspacePolicy,
    state: Mutex<WriteState>,
}

#[derive(Default)]
struct WriteState {
    closed: bool,
    enabled: bool,
    slots: HashMap<DocumentId, Slot>,
}

#[derive(Default)]
struct Slot {
    requested: Option<Version>,
    written: Option<Version>,
}

#[derive(Clone, PartialEq, Eq)]
struct Version {
    change: i32,
    path: PathBuf,
}

struct Capture {
    id: DocumentId,
    version: Version,
    text: Rope,
}

impl Capture {
    fn new(doc: &Document, path: &Path) -> Self {
        Self {
            id: doc.id(),
            version: Version {
                change: doc.version(),
                path: path.to_owned(),
            },
            text: doc.text().clone(),
        }
    }
}

impl Drafts {
    pub(super) fn new(
        directory: PathBuf,
        workspace: PathBuf,
        policy_file: PathBuf,
        default_allow: bool,
    ) -> Self {
        Self {
            access: DraftAccess::load(DraftWriter::new(
                directory,
                workspace,
                WorkspacePolicy::new(policy_file, default_allow),
            )),
            task: None,
            hooks: None,
        }
    }

    pub(super) fn bind(&mut self, editor: &Editor) -> DraftAccess {
        let closed = self.access.writer.clone();
        let saved = self.access.writer.clone();
        self.hooks = Some([
            editor
                .events()
                .register_owned_hook::<DocumentDidClose>(Box::new(move |event| {
                    Ok(closed.expire(event.doc.id(), None)?)
                })),
            editor
                .events()
                .register_owned_hook::<DocumentDidSave>(Box::new(move |event| {
                    Ok(saved.expire(event.write.doc_id, Some(event.write.version))?)
                })),
        ]);
        self.access.clone()
    }

    pub(super) fn checkpoint(&mut self, editor: &Editor) {
        if !self.access.enabled() || self.task.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        let writer = self.access.writer.clone();
        let eligible: Vec<_> = editor
            .documents()
            .filter_map(|doc| {
                let path = draft_path(doc)?;
                writer.accepts(path).then_some((doc, path))
            })
            .collect();
        let wanted: HashSet<_> = eligible.iter().map(|(doc, _)| doc.id()).collect();
        let mut state = writer.0.state.lock().unwrap();
        // Keep eligible drafts when buffer order changes or the limit is reached.
        state.slots.retain(|&id, _| {
            if wanted.contains(&id) {
                return true;
            }
            remove_checkpoint(&checkpoint_path(writer.directory(), id))
                .inspect_err(|error| log::warn!("Could not remove buffer draft: {error}"))
                .is_err()
        });
        let pending: Vec<_> = eligible
            .into_iter()
            .filter_map(|(doc, path)| {
                let capture = Capture::new(doc, path);
                state.request(&capture).then_some(capture)
            })
            .collect();
        drop(state);
        if !pending.is_empty() {
            self.task = Some(tokio::task::spawn_blocking(move || {
                for capture in pending {
                    if let Err(error) = writer.write(capture) {
                        log::warn!("Could not checkpoint buffer draft: {error:#}");
                    }
                }
            }));
        }
    }

    pub(super) async fn quit(mut self) {
        self.access.writer.invalidate();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        for entry in draft_files(self.access.writer.directory()) {
            if let Err(error) = remove_checkpoint(&entry.path()) {
                log::warn!("Could not remove buffer draft: {error}");
            }
        }
    }
}

impl Drop for Drafts {
    fn drop(&mut self) {
        self.access.writer.invalidate();
    }
}

impl WriteState {
    fn request(&mut self, capture: &Capture) -> bool {
        if self.closed
            || !self.enabled
            || (self.slots.len() >= MAX_DRAFTS && !self.slots.contains_key(&capture.id))
        {
            return false;
        }
        let slot = self.slots.entry(capture.id).or_default();
        slot.requested = Some(capture.version.clone());
        slot.written.as_ref() != Some(&capture.version)
    }
}

impl DraftWriter {
    pub(super) fn new(directory: PathBuf, workspace: PathBuf, policy: WorkspacePolicy) -> Self {
        Self(Arc::new(Writer {
            directory,
            workspace,
            policy,
            state: Mutex::new(WriteState::default()),
        }))
    }

    pub(super) fn policy(&self) -> &WorkspacePolicy {
        &self.0.policy
    }

    fn directory(&self) -> &Path {
        &self.0.directory
    }

    pub(super) fn workspace(&self) -> &Path {
        &self.0.workspace
    }

    pub(super) fn accepts(&self, path: &Path) -> bool {
        path.is_absolute() && stdx::path::canonicalize_existing(path).starts_with(self.workspace())
    }

    pub(super) fn set_enabled(&self, enabled: bool) {
        let mut state = self.0.state.lock().unwrap();
        state.enabled = enabled;
        if !enabled {
            state.slots.clear();
            for entry in draft_files(self.directory()) {
                if let Err(error) = remove_checkpoint(&entry.path()) {
                    log::warn!("Could not remove buffer draft: {error}");
                }
            }
        }
    }

    fn invalidate(&self) {
        self.0.state.lock().unwrap().closed = true;
    }

    fn expire(&self, id: DocumentId, saved: Option<i32>) -> io::Result<()> {
        let mut state = self.0.state.lock().unwrap();
        let Some(slot) = state.slots.get_mut(&id) else {
            return Ok(());
        };
        let obsolete =
            |version: &Version| saved.is_none_or(|change| change.wrapping_sub(version.change) >= 0);
        if slot.requested.as_ref().is_some_and(obsolete) {
            slot.requested = None;
        }
        if slot.written.as_ref().is_some_and(obsolete) {
            remove_checkpoint(&checkpoint_path(self.directory(), id))?;
            slot.written = None;
        }
        if slot.requested.is_none() && slot.written.is_none() {
            state.slots.remove(&id);
        }
        Ok(())
    }

    fn write(&self, capture: Capture) -> anyhow::Result<bool> {
        if !self.accepts(&capture.version.path) {
            return Ok(false);
        }
        let Some(_permission) = self.policy().acquire_write_permission()? else {
            return Ok(false);
        };
        let path = checkpoint_path(self.directory(), capture.id);
        let record = Draft {
            path: capture.version.path.as_os_str().to_owned(),
            text: capture.text.to_string(),
        };
        let temporary = prepare_checkpoint(&path, &record)?;
        self.publish(&capture, temporary, &path)
    }

    fn publish(
        &self,
        capture: &Capture,
        temporary: tempfile::NamedTempFile,
        path: &Path,
    ) -> anyhow::Result<bool> {
        // Serialize the final rename with save and close cleanup. The expensive
        // serialization and fsync happen before taking this lock.
        let mut state = self.0.state.lock().unwrap();
        if state.closed || !state.enabled {
            return Ok(false);
        }
        let Some(slot) = state
            .slots
            .get_mut(&capture.id)
            .filter(|slot| slot.requested.as_ref() == Some(&capture.version))
        else {
            return Ok(false);
        };
        temporary.persist(path)?;
        slot.written = Some(capture.version.clone());
        Ok(true)
    }

    fn checkpoint_recovered(&self, doc: &Document, path: &Path) -> anyhow::Result<bool> {
        let capture = Capture::new(doc, path);
        if self.0.state.lock().unwrap().request(&capture) {
            self.write(capture)
        } else {
            Ok(false)
        }
    }
}

pub(super) fn draft_path(doc: &Document) -> Option<&Path> {
    doc.path().filter(|path| {
        path.is_absolute() && doc.is_modified() && !doc.is_binary() && doc.text().len() <= MAX_BYTES
    })
}

fn checkpoint_path(directory: &Path, id: DocumentId) -> PathBuf {
    directory.join(checkpoint_name(id))
}

fn checkpoint_name(id: DocumentId) -> OsString {
    format!("draft-{id}.json").into()
}

fn draft_files(directory: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_file())
                && entry.file_name().to_str().is_some_and(|name| {
                    name.strip_prefix("draft-")
                        .and_then(|name| name.strip_suffix(".json"))
                        .is_some_and(|id| id.parse::<usize>().is_ok())
                })
        })
}

#[derive(Deserialize, Serialize)]
struct Draft {
    path: OsString,
    text: String,
}

impl Draft {
    fn read(path: &Path) -> anyhow::Result<Self> {
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > MAX_RECORD_BYTES {
            bail!("Invalid draft file");
        }
        let draft: Self = serde_json::from_reader(BufReader::new(file.take(MAX_RECORD_BYTES)))?;
        if !Path::new(&draft.path).is_absolute() || draft.text.len() > MAX_BYTES {
            bail!("Invalid draft contents");
        }
        Ok(draft)
    }
}

#[derive(Clone)]
struct Candidate {
    file: PathBuf,
    path: PathBuf,
    modified: SystemTime,
}

impl Candidate {
    fn list(writer: &DraftWriter) -> Vec<Self> {
        let current = writer.directory();
        let mut candidates = Vec::new();
        let Some(root) = current.parent() else {
            return candidates;
        };
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            let directory = entry.path();
            if directory == current
                || !entry.file_type().is_ok_and(|kind| kind.is_dir())
                || uuid::Uuid::try_parse_ascii(entry.file_name().as_encoded_bytes()).is_err()
            {
                continue;
            }
            let Ok(Some(instance)) = Instance::try_claim(directory) else {
                continue;
            };
            candidates.extend(draft_files(&instance.directory).filter_map(|entry| {
                let file = entry.path();
                let modified = entry.metadata().ok()?.modified().ok()?;
                let draft = Draft::read(&file).ok()?;
                let path = PathBuf::from(draft.path);
                if !writer.accepts(&path) {
                    return None;
                }
                Some(Self {
                    file,
                    path,
                    modified,
                })
            }));
        }
        candidates.sort_unstable_by_key(|draft| std::cmp::Reverse(draft.modified));
        candidates
    }

    fn claim(&self) -> anyhow::Result<Instance> {
        let directory = self
            .file
            .parent()
            .expect("candidate has an instance directory");
        Instance::try_claim(directory.to_owned())?.context("Draft is in use by another editor")
    }
}

pub(crate) fn recover(cx: &mut Context, _args: Args) -> anyhow::Result<()> {
    let access = cx
        .interaction
        .draft_access
        .as_ref()
        .context("Unsaved recovery is disabled for this launch")?;
    if !access.enabled() {
        bail!("Unsaved recovery is disabled in this workspace. Run :recover-policy to change it");
    }
    let writer = access.writer.clone();
    cx.jobs.callback(async move {
        let candidates = tokio::task::spawn_blocking(move || Candidate::list(&writer)).await?;
        Ok(Callback::ui(move |compositor, cx| {
            if !cx
                .interaction
                .draft_access
                .as_ref()
                .is_some_and(DraftAccess::enabled)
            {
                return;
            }
            if candidates.is_empty() {
                cx.editor.set_status("No unsaved drafts to recover");
                return;
            }
            let columns = [PickerColumn::new("file", |item: &Candidate, _| {
                Cell::from(item.path.to_string_lossy())
            })];
            let picker = Picker::new(
                cx.editor.redraw().clone(),
                columns,
                0,
                candidates,
                (),
                |cx, candidate, _| show_preview(cx, candidate.clone()),
            )
            .with_title("Recover unsaved edits");
            compositor.push(Box::new(overlaid(picker)));
        }))
    });
    Ok(())
}

pub(super) fn has_abandoned_drafts(writer: &DraftWriter) -> bool {
    !Candidate::list(writer).is_empty()
}

fn show_preview(cx: &mut Context, candidate: Candidate) {
    let loader = cx.editor.file_loader();
    cx.jobs.callback(async move {
        let preview =
            tokio::task::spawn_blocking(move || RecoveryPreview::new(candidate, &loader)).await??;
        Ok(Callback::ui(move |compositor, _| {
            compositor
                .replace_or_push(PREVIEW_ID, Popup::new(PREVIEW_ID, preview).auto_close(true));
        }))
    });
}

fn load_disk(loader: &FileLoader, path: &Path) -> anyhow::Result<LoadedFile> {
    if path
        .metadata()
        .is_ok_and(|stat| stat.len() > MAX_BYTES as u64)
    {
        bail!("File exceeds the recovery size limit");
    }
    let mut tasks = event::TaskController::new();
    let file = loader.load(path, &tasks.restart())?;
    file.text().context("File is binary")?;
    Ok(file)
}

struct RecoveryPreview {
    candidate: Candidate,
    draft: Draft,
    base: Option<Rope>,
    diff: ReviewView,
}

impl RecoveryPreview {
    fn new(candidate: Candidate, loader: &FileLoader) -> anyhow::Result<Self> {
        let instance = candidate.claim()?;
        let draft = Draft::read(&candidate.file)?;
        drop(instance);
        let path = Path::new(&draft.path);
        let (base, diff) = match load_disk(loader, path) {
            Ok(file) => {
                let base = file.text().expect("validated text file").clone();
                let review = Review::new(base.clone(), Rope::from(draft.text.as_str()), None);
                (
                    Some(base),
                    ReviewView::new(
                        format!("Disk → draft · r recover · d discard · {}", path.display()),
                        review,
                    ),
                )
            }
            Err(error) => {
                let review = Review::new(Rope::new(), Rope::from(draft.text.as_str()), None);
                (
                    None,
                    ReviewView::new(format!("Draft · d discard · {error}"), review),
                )
            }
        };
        Ok(Self {
            candidate,
            draft,
            base,
            diff,
        })
    }

    fn apply(&self, cx: &mut Context) -> anyhow::Result<()> {
        let Some(base) = &self.base else {
            bail!("Disk text is unavailable for recovery review");
        };
        let previous = self.candidate.claim()?;
        let draft = Draft::read(&self.candidate.file)?;
        if draft.path != self.draft.path || draft.text != self.draft.text {
            bail!("Draft changed. Open :recover again");
        }
        let path = Path::new(&draft.path);
        let writer = &cx
            .interaction
            .draft_access
            .as_ref()
            .filter(|access| access.enabled() && access.writer.accepts(path))
            .context("Draft recovery is disabled for this file")?
            .writer;
        let editor = &mut *cx.editor;
        let file = load_disk(&editor.file_loader(), path)?;
        if file.text() != Some(base) {
            bail!("File changed on disk. Open :recover again");
        }
        let id = editor.finish_file_open(file, Action::Replace)?;
        let doc = editor.document(id).expect("file opened for recovery");
        if doc.is_modified() || doc.text() != base {
            bail!("Open buffer differs from disk. Save, reload, or close it before recovery");
        }
        let version = doc.version();
        let text = Rope::from(draft.text.as_str());
        if &text != base {
            let changes = Transaction::change(
                base,
                [(0, base.len_chars(), Some(draft.text.as_str().into()))].into_iter(),
            );
            editor.apply_document_changes(id, version, changes.changes())?;
            // Transfer ownership only after the newly recovered buffer is checkpointed.
            let doc = editor.document(id).expect("recovered buffer is still open");
            if !writer
                .checkpoint_recovered(doc, path)
                .unwrap_or_else(|error| {
                    log::warn!("Could not transfer recovery draft: {error:#}");
                    false
                })
            {
                editor.set_status(
                    "Draft recovered into the buffer. The original checkpoint was retained",
                );
                return Ok(());
            }
            editor.set_status("Draft recovered into the buffer. Write it to save");
        } else {
            editor.set_status("Draft already matches the file on disk");
        }
        remove_checkpoint(&self.candidate.file)?;
        previous.clean_if_empty();
        Ok(())
    }

    fn discard(&self, editor: &mut Editor) -> anyhow::Result<()> {
        let previous = self.candidate.claim()?;
        fs::remove_file(&self.candidate.file)?;
        previous.clean_if_empty();
        editor.set_status("Draft discarded");
        Ok(())
    }
}

impl Component for RecoveryPreview {
    fn required_size(&mut self, viewport: (u16, u16)) -> Option<(u16, u16)> {
        self.diff.required_size(viewport)
    }

    fn render(&mut self, area: Rect, surface: &mut Buffer, cx: &mut DrawContext) {
        self.diff.render(area, surface, cx);
    }

    fn has_pending_keys(&self) -> bool {
        self.diff.has_pending_keys()
    }

    fn handle_event(&mut self, event: &Event, cx: &mut Context) -> EventResult {
        if self.diff.has_pending_keys() {
            return self.diff.handle_event(event, cx);
        }
        let result = if matches!(event, Event::Key(key) if *key == key!('r')) {
            self.apply(cx)
        } else if matches!(event, Event::Key(key) if *key == key!('d')) {
            self.discard(cx.editor)
        } else {
            return self.diff.handle_event(event, cx);
        };
        if let Err(error) = result {
            cx.editor.set_error(|| error.to_string());
            return EventResult::Consumed(None);
        }
        EventResult::Consumed(Some(Box::new(|compositor, _| {
            compositor.remove(PREVIEW_ID);
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_newly_dirty_buffer_keeps_existing_drafts_at_capacity() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let mut config = crate::config::Config::default();
        config.editor.lsp.enable = false;
        config.editor.files.watch.enable = false;
        let mut app = crate::application::App::with_backend(
            tui::backend::TestBackend::new(80, 24),
            crate::args::Args::default(),
            config,
            language::syntax::Loader::new(
                toml::from_str("language = []")?,
                loader::syntax::Resources::default(),
            )?,
            workspace::WorkspaceTrust::fully_trusted(root.path().join("trust")),
            event::EventHub::default(),
            |_, _| {},
        )?;
        let mut drafts = Drafts::new(
            root.path().to_owned(),
            root.path().canonicalize()?,
            root.path().join("policy.json"),
            true,
        );
        let editor = &mut app.editor;
        let first = editor.open(&root.path().join("first.txt"), Action::Replace)?;
        let edit = |editor: &mut Editor, id| -> anyhow::Result<()> {
            let doc = editor.document(id).unwrap();
            let changes =
                Transaction::change(doc.text(), [(0, 0, Some("draft".into()))].into_iter());
            editor.apply_document_changes(id, doc.version(), changes.changes())?;
            Ok(())
        };
        let mut last = first;
        for index in 0..MAX_DRAFTS {
            last = editor.open(&root.path().join(format!("{index}.txt")), Action::Replace)?;
            edit(editor, last)?;
        }
        drafts.checkpoint(editor);
        drafts.task.take().unwrap().await?;
        let last_file = checkpoint_path(root.path(), last);
        assert!(last_file.is_file());

        edit(editor, first)?;
        drafts.checkpoint(editor);
        if let Some(task) = drafts.task.take() {
            task.await?;
        }
        assert!(last_file.is_file());
        let first_file = checkpoint_path(root.path(), first);
        assert!(!first_file.exists());
        assert_eq!(draft_files(root.path()).count(), MAX_DRAFTS);

        assert!(editor.close_document(last, true).is_ok());
        drafts.checkpoint(editor);
        drafts.task.take().unwrap().await?;
        assert!(first_file.is_file());
        assert!(!last_file.exists());
        assert!(app.close().await.is_empty());
        Ok(())
    }

    #[test]
    fn a_save_expires_old_drafts_without_cancelling_a_newer_write() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let policy = WorkspacePolicy::new(root.path().join("policy.json"), true);
        let writer = DraftWriter::new(root.path().to_owned(), root.path().canonicalize()?, policy);
        writer.set_enabled(true);
        let id = DocumentId::default();
        let capture = |change, text| Capture {
            id,
            version: Version {
                change,
                path: root.path().join("notes.txt"),
            },
            text: Rope::from(text),
        };
        let previous = capture(1, "saved");
        let next = capture(2, "still editing");
        let file = checkpoint_path(root.path(), id);
        assert!(writer.0.state.lock().unwrap().request(&previous));
        assert!(writer.write(capture(1, "saved"))?);
        assert!(writer.0.state.lock().unwrap().request(&next));

        writer.expire(id, Some(1))?;
        assert!(!file.exists());
        assert!(!writer.write(previous)?);
        assert!(writer.write(next)?);
        assert_eq!(Draft::read(&file)?.text, "still editing");

        writer.expire(id, Some(1))?;
        assert!(file.exists());
        writer.expire(id, None)?;
        assert!(!writer.write(capture(2, "still editing"))?);
        assert!(!file.exists());
        Ok(())
    }

    #[test]
    fn a_workspace_denial_stops_pending_writes_from_another_editor() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let instance = Instance::new(root.path())?;
        let workspace = root.path().canonicalize()?;
        let file = root.path().join("policy.json");
        let drafts = Drafts::new(
            instance.directory.clone(),
            workspace.clone(),
            file.clone(),
            true,
        );
        let writer = &drafts.access.writer;
        let other_editor_policy = WorkspacePolicy::new(file, false);
        let id = DocumentId::default();
        let capture = |change, text| Capture {
            id,
            version: Version {
                change,
                path: workspace.join("notes.txt"),
            },
            text: Rope::from(text),
        };
        let original = capture(1, "before denial");
        assert!(writer.0.state.lock().unwrap().request(&original));
        assert!(writer.write(original)?);

        let pending = capture(2, "queued before denial");
        assert!(writer.0.state.lock().unwrap().request(&pending));
        other_editor_policy.remember(false)?;
        assert!(!writer.write(pending)?);
        let checkpoint = checkpoint_path(&instance.directory, id);
        assert_eq!(Draft::read(&checkpoint)?.text, "before denial");
        assert!(!drafts.access.enabled());
        assert!(!checkpoint.exists());

        other_editor_policy.remember(true)?;
        assert!(drafts.access.enabled());
        Ok(())
    }

    #[test]
    fn picker_skips_live_and_invalid_drafts() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let current = Instance::new(root.path())?;
        let previous = Instance::new(root.path())?;
        let policy = WorkspacePolicy::new(root.path().join("policy.json"), true);
        let writer = DraftWriter::new(
            current.directory.clone(),
            root.path().canonicalize()?,
            policy,
        );
        let path = root.path().join("buffer.txt");
        let draft = Draft {
            path: path.clone().into_os_string(),
            text: "unsaved".into(),
        };
        let file = previous.directory.join("draft-1.json");
        super::super::session::write_checkpoint(&file, &draft)?;
        assert!(Candidate::list(&writer).is_empty());

        fs::write(previous.directory.join("draft-2.json"), b"bad JSON")?;
        drop(previous);
        let candidates = Candidate::list(&writer);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].file, file);
        assert_eq!(candidates[0].path, path);
        Ok(())
    }
}
