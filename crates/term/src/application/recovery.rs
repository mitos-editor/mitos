//! Per-process recovery checkpoints. An OS lock distinguishes abandoned
//! checkpoints from files that a live editor is still updating.

use super::{
    draft_policy::DraftAccess,
    drafts::Drafts,
    session::{is_temporary_checkpoint, remove_checkpoint, Session, SessionStore},
};
use crate::ui::{menu, PromptEvent, Select};
use std::{
    cell::{Cell, RefCell},
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
use tokio::time::{self, Interval, MissedTickBehavior};
use uuid::Uuid;
use view::Editor;

const INTERVAL: Duration = Duration::from_secs(2);
const OWNER: &str = "owner.lock";
const LAYOUT: &str = "layout.json";

pub(super) struct Instance {
    pub(super) directory: PathBuf,
    _lock: File,
}

impl Instance {
    pub(super) fn new(root: &Path) -> io::Result<Self> {
        let directory = root.join(Uuid::new_v4().to_string());
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&directory)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(directory.join(OWNER))?;
        lock.try_lock().map_err(io::Error::from)?;
        Ok(Self {
            directory,
            _lock: lock,
        })
    }

    pub(super) fn try_claim(directory: PathBuf) -> io::Result<Option<Self>> {
        let lock = File::options()
            .read(true)
            .write(true)
            .open(directory.join(OWNER))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self {
                directory,
                _lock: lock,
            })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn directories(root: &Path) -> impl Iterator<Item = PathBuf> {
        fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let is_instance = entry.file_type().ok()?.is_dir()
                    && Uuid::try_parse_ascii(entry.file_name().as_encoded_bytes()).is_ok();
                is_instance.then(|| entry.path())
            })
    }

    fn prune_abandoned(root: &Path) {
        for directory in Self::directories(root) {
            let mut temporary = fs::read_dir(&directory)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|entry| {
                    is_temporary_checkpoint(&entry.file_name())
                        && entry.file_type().is_ok_and(|kind| kind.is_file())
                })
                .peekable();
            // An instance can create its owner file just before acquiring its lock.
            if temporary.peek().is_none() {
                continue;
            }
            let Ok(Some(instance)) = Self::try_claim(directory) else {
                continue;
            };
            for entry in temporary {
                if let Err(error) = remove_checkpoint(&entry.path()) {
                    log::warn!("Could not remove temporary recovery checkpoint: {error}");
                }
            }
            instance.clean_if_empty();
        }
    }

    pub(super) fn clean_if_empty(self) {
        let empty = fs::read_dir(&self.directory).is_ok_and(|mut entries| {
            entries.all(|entry| entry.is_ok_and(|entry| entry.file_name() == OWNER))
        });
        if empty {
            let directory = self.directory.clone();
            drop(self);
            let _ = fs::remove_file(directory.join(OWNER));
            let _ = fs::remove_dir(directory);
        }
    }
}

pub(super) struct Recovery {
    // Invalidate queued writes before the instance lock is released on drop.
    drafts: Option<Drafts>,
    instance: Instance,
    store: SessionStore,
    checkpoint_layout: bool,
    saved: Option<Session>,
    waiting: Rc<Cell<bool>>,
    pub(super) timer: Interval,
}

impl Recovery {
    pub(super) fn new(
        session: &SessionStore,
        checkpoint_layout: bool,
        recover_unsaved: bool,
    ) -> io::Result<Self> {
        let directory = session.recovery_directory();
        Instance::prune_abandoned(&directory);
        let instance = Instance::new(&directory)?;
        let store = session.checkpoint(instance.directory.join(LAYOUT));
        let mut timer = time::interval(INTERVAL);
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let drafts = session
            .workspace()
            .filter(|_| recover_unsaved)
            .map(|workspace| {
                Drafts::new(
                    instance.directory.clone(),
                    workspace.to_owned(),
                    session.draft_policy_file(),
                )
            });
        Ok(Self {
            drafts,
            instance,
            store,
            checkpoint_layout,
            saved: None,
            waiting: Rc::new(Cell::new(false)),
            timer,
        })
    }

    pub(super) fn checkpoint(&mut self, editor: &Editor) {
        if let Some(drafts) = &mut self.drafts {
            drafts.checkpoint(editor);
        }
        if !self.checkpoint_layout || self.waiting.get() {
            return;
        }
        let snapshot = self.store.capture(editor);
        if self.saved.as_ref() != Some(&snapshot) {
            match self.store.write_checkpoint(&snapshot) {
                Ok(()) => self.saved = Some(snapshot),
                Err(error) => log::warn!("Could not checkpoint workspace: {error}"),
            }
        }
    }

    pub(super) fn bind_drafts(&mut self, editor: &Editor) -> Option<DraftAccess> {
        let drafts = self.drafts.as_mut()?;
        Some(drafts.bind(editor))
    }

    /// On abnormal exit, keep the latest eligible drafts and layout for the next launch.
    pub(super) async fn preserve(mut self, editor: &Editor) {
        if let Some(mut drafts) = self.drafts.take() {
            // Periodic checkpoints skip busy writers. Finish the previous snapshot
            // before capturing any edits made since it started.
            drafts.wait_for_writes().await;
            drafts.checkpoint(editor);
            drafts.wait_for_writes().await;
        }
        self.checkpoint(editor);
        self.instance.clean_if_empty();
    }

    pub(super) async fn quit(mut self, keep_layout: bool) {
        if let Some(drafts) = self.drafts.take() {
            drafts.quit().await;
        }
        if !keep_layout && let Err(error) = self.store.remove() {
            log::warn!("Could not remove workspace checkpoint: {error}");
        }
        self.instance.clean_if_empty();
    }

    fn latest(&self) -> Option<(Instance, Session)> {
        let parent = self.instance.directory.parent()?;
        let mut candidates: Vec<_> = Instance::directories(parent)
            .filter(|path| *path != self.instance.directory)
            .filter_map(|path| {
                let modified = path.join(LAYOUT).metadata().ok()?.modified().ok()?;
                Some((modified, path))
            })
            .collect();
        candidates.sort_unstable_by_key(|(modified, _)| std::cmp::Reverse(*modified));
        candidates.into_iter().find_map(|(_, path)| {
            let previous = Instance::try_claim(path).ok()??;
            let store = self.store.checkpoint(previous.directory.join(LAYOUT));
            let snapshot = store.load().ok()??;
            snapshot.has_content().then_some((previous, snapshot))
        })
    }

    pub(super) fn offer(
        &self,
        fallback: SessionStore,
        editor: &mut Editor,
    ) -> Option<Select<Choice>> {
        let previous = RefCell::new(Some(self.latest()?));
        let scratch_doc = editor.new_file_welcome();
        let scratch = editor.tree.focus();
        let target = self.store.checkpoint(self.instance.directory.join(LAYOUT));
        let waiting = self.waiting.clone();
        waiting.set(true);
        Some(Select::new(
            "Mitos found a workspace recovery checkpoint.",
            [Choice::Restore, Choice::UseSaved],
            (),
            move |editor, choice, event| {
                if !matches!(event, PromptEvent::Validate | PromptEvent::Abort) {
                    return;
                }
                waiting.set(false);
                let Some((previous, snapshot)) = previous.take() else {
                    return;
                };
                if editor
                    .tree
                    .try_get(scratch)
                    .is_none_or(|view| view.document_id() != scratch_doc)
                    || editor.tree.views().count() != 1
                {
                    return;
                }
                editor.close(scratch);
                let restored = event == PromptEvent::Validate
                    && matches!(choice, Choice::Restore)
                    && target.open_files(editor, snapshot);
                if !restored && !fallback.restore(editor) {
                    editor.switch(scratch_doc, view::editor::Action::VerticalSplit);
                } else {
                    let _ = editor.close_document(scratch_doc, true);
                }
                if event == PromptEvent::Validate
                    && (matches!(choice, Choice::UseSaved)
                        || (restored && target.write_checkpoint(&target.capture(editor)).is_ok()))
                {
                    let old = target.checkpoint(previous.directory.join(LAYOUT));
                    if let Err(error) = old.remove() {
                        log::warn!("Could not remove previous workspace checkpoint: {error}");
                    }
                    previous.clean_if_empty();
                }
            },
        ))
    }
}

pub(super) enum Choice {
    Restore,
    UseSaved,
}

impl menu::Item for Choice {
    type Data = ();

    fn format(&self, _: &()) -> menu::Row<'_> {
        menu::Row::new([match self {
            Self::Restore => "Restore checkpoint",
            Self::UseSaved => "Use last saved session",
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn startup_cleans_abandoned_temporary_checkpoints() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let store = SessionStore::new(directory.path(), directory.path())?;
        let root = store.recovery_directory();
        let live = Instance::new(&root)?;
        let abandoned = Instance::new(&root)?;
        let empty = Instance::new(&root)?;
        let starting = root.join(Uuid::new_v4().to_string());
        fs::create_dir(&starting)?;
        let starting_owner = starting.join(OWNER);
        File::create(&starting_owner)?;
        let temporary = |instance: &Instance| -> anyhow::Result<PathBuf> {
            let (_, path) = super::super::session::prepare_checkpoint(
                &instance.directory.join(LAYOUT),
                &"unfinished checkpoint",
            )?
            .keep()?;
            Ok(path)
        };
        let live_temporary = temporary(&live)?;
        let abandoned_temporary = temporary(&abandoned)?;
        let legacy_temporary = abandoned.directory.join(".tmpAbC123");
        fs::write(&legacy_temporary, "older interrupted checkpoint")?;
        temporary(&empty)?;
        let empty_directory = empty.directory.clone();
        let kept =
            ["draft-1.json", LAYOUT, ".tmp-keep.txt"].map(|name| abandoned.directory.join(name));
        for path in &kept {
            fs::write(path, "retained file")?;
        }
        drop(abandoned);
        drop(empty);

        let _recovery = Recovery::new(&store, true, false)?;
        assert!(!abandoned_temporary.exists());
        assert!(!legacy_temporary.exists());
        assert!(!empty_directory.exists());
        assert!(kept.iter().all(|path| path.is_file()));
        assert!(live_temporary.is_file());
        assert!(starting_owner.is_file());
        Ok(())
    }

    #[test]
    fn an_active_editor_owns_its_checkpoint_until_it_exits() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let instance = Instance::new(root.path())?;
        let directory = instance.directory.clone();
        assert!(Instance::try_claim(directory.clone())?.is_none());
        drop(instance);

        let claimed = Instance::try_claim(directory.clone())?.unwrap();
        assert!(Instance::try_claim(directory.clone())?.is_none());
        claimed.clean_if_empty();
        assert!(!directory.exists());
        Ok(())
    }
}
