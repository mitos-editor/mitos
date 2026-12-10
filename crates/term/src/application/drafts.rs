//! Opt-in snapshots of dirty file buffers, owned by a recovery instance.

use super::{
    recovery::Instance,
    session::{remove_checkpoint, write_checkpoint},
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
    io::{BufReader, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};
use tui::{buffer::Buffer, widgets::Cell};
use view::{
    editor::{Action, FileLoader, LoadedFile},
    events::DocumentDidClose,
    features::change_review::Review,
    graphics::Rect,
    Document, DocumentId, Editor,
};

const MAX_BYTES: usize = 1024 * 1024;
const MAX_RECORD_BYTES: u64 = 8 * MAX_BYTES as u64;
const MAX_DRAFTS: usize = 32;
const PREVIEW_ID: &str = "draft-recovery";

#[derive(Default)]
pub(super) struct Drafts {
    saved: HashMap<DocumentId, (i32, PathBuf)>,
    close_hook: Option<event::HookRegistration>,
}

impl Drafts {
    pub(super) fn bind(&mut self, directory: &Path, editor: &Editor) {
        let directory = directory.to_owned();
        self.close_hook = Some(
            editor
                .events()
                .register_owned_hook::<DocumentDidClose>(Box::new(move |event| {
                    remove_checkpoint(&checkpoint_path(&directory, event.doc.id()))?;
                    Ok(())
                })),
        );
    }

    pub(super) fn checkpoint(&mut self, directory: &Path, editor: &Editor) {
        let dirty: Vec<_> = editor
            .documents()
            .filter_map(|doc| Some((doc, draft_path(doc)?, checkpoint_name(doc.id()))))
            .collect();
        let names: HashSet<_> = dirty.iter().map(|(_, _, name)| name).collect();
        self.saved
            .retain(|&id, _| editor.document(id).and_then(draft_path).is_some());
        let mut count = 0;
        // Include drafts written directly by the recovery picker in cleanup and limits.
        for entry in draft_files(directory) {
            if names.contains(&entry.file_name()) {
                count += 1;
            } else if let Err(error) = remove_checkpoint(&entry.path()) {
                log::warn!("Could not remove buffer draft: {error}");
                count += 1;
            }
        }
        for (doc, path, name) in dirty {
            if self
                .saved
                .get(&doc.id())
                .is_some_and(|(version, saved_path)| {
                    *version == doc.version() && saved_path == path
                })
            {
                continue;
            }
            let file = directory.join(name);
            let existing = file.is_file();
            if count >= MAX_DRAFTS && !existing {
                continue;
            }
            let record = Draft {
                path: path.as_os_str().to_owned(),
                text: doc.text().to_string(),
            };
            match record.write(&file) {
                Ok(()) => {
                    if !existing {
                        count += 1;
                    }
                    self.saved
                        .insert(doc.id(), (doc.version(), path.to_owned()));
                }
                Err(error) => log::warn!("Could not checkpoint buffer draft: {error:#}"),
            }
        }
    }

    pub(super) fn clear(directory: &Path) {
        for entry in draft_files(directory) {
            if let Err(error) = remove_checkpoint(&entry.path()) {
                log::warn!("Could not remove buffer draft: {error}");
            }
        }
    }
}

fn draft_path(doc: &Document) -> Option<&Path> {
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

    fn write(&self, file: &Path) -> anyhow::Result<()> {
        write_checkpoint(file, self)
    }
}

#[derive(Clone)]
struct Candidate {
    file: PathBuf,
    path: PathBuf,
    modified: SystemTime,
}

impl Candidate {
    fn list(current: &Path) -> Vec<Self> {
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
                Some(Self {
                    file,
                    path: draft.path.into(),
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
    let directory = cx.interaction.draft_directory.clone().context(
        "Unsaved recovery requires editor.files.recover-unsaved and a launch without --no-restore",
    )?;
    cx.jobs.callback(async move {
        let candidates = tokio::task::spawn_blocking(move || Candidate::list(&directory)).await?;
        Ok(Callback::ui(move |compositor, cx| {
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
            let directory = cx
                .interaction
                .draft_directory
                .as_deref()
                .context("Recovery is disabled")?;
            let checkpoint = checkpoint_path(directory, id);
            let changes = Transaction::change(
                base,
                [(0, base.len_chars(), Some(draft.text.as_str().into()))].into_iter(),
            );
            editor.apply_document_changes(id, version, changes.changes())?;
            // Transfer ownership only after the newly recovered buffer is checkpointed.
            if (!checkpoint.is_file() && draft_files(directory).count() >= MAX_DRAFTS)
                || draft.write(&checkpoint).is_err()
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

    #[test]
    fn picker_skips_live_and_invalid_drafts() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let current = Instance::new(root.path())?;
        let previous = Instance::new(root.path())?;
        let path = root.path().join("buffer.txt");
        let draft = Draft {
            path: path.clone().into_os_string(),
            text: "unsaved".into(),
        };
        let file = previous.directory.join("draft-1.json");
        draft.write(&file)?;
        assert!(Candidate::list(&current.directory).is_empty());

        fs::write(previous.directory.join("draft-2.json"), b"bad JSON")?;
        drop(previous);
        let candidates = Candidate::list(&current.directory);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].file, file);
        assert_eq!(candidates[0].path, path);
        Ok(())
    }
}
