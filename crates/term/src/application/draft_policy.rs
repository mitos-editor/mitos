//! User consent to keep plaintext recovery drafts for the launch workspace.

use super::{
    drafts::{draft_path, has_abandoned_drafts, DraftWriter},
    session::prepare_checkpoint,
};
use crate::{
    compositor::{Callback, Context},
    job::{self, Jobs},
    ui::{menu, PromptEvent, Select},
};
use anyhow::Context as _;
use command_line::Args;
use std::{
    cell::Cell,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    rc::Rc,
};
use view::{document::Mode, Editor};

#[derive(Clone)]
pub(crate) struct DraftAccess {
    pub(super) writer: DraftWriter,
    state: Rc<State>,
}

struct State {
    decision: Cell<Decision>,
    hint_requested: Cell<bool>,
}

pub(super) struct WorkspacePolicy {
    file: PathBuf,
    default_allow: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Decision {
    Ask,
    Skip,
    Allow,
    Deny,
}

impl WorkspacePolicy {
    pub(super) fn new(file: PathBuf, default_allow: bool) -> Self {
        Self {
            file,
            default_allow,
        }
    }

    fn decision(&self) -> anyhow::Result<Decision> {
        Ok(match read_decision(&self.file)? {
            Some(true) => Decision::Allow,
            Some(false) => Decision::Deny,
            None if self.default_allow => Decision::Allow,
            None => Decision::Ask,
        })
    }

    fn open_lock(&self) -> io::Result<File> {
        // Keep a stable lock file while policy updates atomically replace the JSON file.
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.file.with_extension("lock"))
    }

    pub(super) fn remember(&self, allow: bool) -> anyhow::Result<()> {
        let temporary = prepare_checkpoint(&self.file, &allow)?;
        let lock = self.open_lock()?;
        lock.lock()?;
        temporary.persist(&self.file)?;
        Ok(())
    }

    pub(super) fn acquire_write_permission(&self) -> anyhow::Result<Option<File>> {
        // A revocation and any in-flight plaintext write must finish in a defined order.
        let lock = self.open_lock()?;
        lock.lock_shared()?;
        Ok((self.decision()? == Decision::Allow).then_some(lock))
    }
}

impl DraftAccess {
    pub(super) fn load(writer: DraftWriter) -> Self {
        let decision = writer.policy().decision().unwrap_or_else(|error| {
            log::warn!("Could not read draft policy: {error:#}");
            Decision::Ask
        });
        writer.set_enabled(decision == Decision::Allow);
        Self {
            writer,
            state: Rc::new(State {
                decision: Cell::new(decision),
                hint_requested: Cell::new(false),
            }),
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.refresh() == Decision::Allow
    }

    fn refresh(&self) -> Decision {
        if self.state.decision.get() == Decision::Skip {
            return Decision::Skip;
        }
        let decision = self.writer.policy().decision().unwrap_or(Decision::Ask);
        self.set_decision(decision);
        decision
    }

    pub(super) fn offer(&self, editor: &Editor) -> Option<Select<Decision>> {
        if self.state.decision.get() != Decision::Ask
            || editor.mode() != Mode::Normal
            || !editor
                .documents()
                .any(|doc| draft_path(doc).is_some_and(|path| self.writer.accepts(path)))
            || self.refresh() != Decision::Ask
        {
            return None;
        }
        self.state.decision.set(Decision::Skip);
        Some(self.prompt())
    }

    fn prompt(&self) -> Select<Decision> {
        let access = self.clone();
        Select::new(
            format!(
                "Keep recovery drafts for {}? Mitos stores unsaved edits as local plaintext.",
                self.writer.workspace().display()
            ),
            [Decision::Skip, Decision::Allow, Decision::Deny],
            (),
            move |editor, choice, event| {
                if event == PromptEvent::Validate
                    && let Err(error) = access.choose(*choice)
                {
                    editor.set_error(|| format!("Could not save draft policy: {error:#}"));
                }
            },
        )
    }

    fn choose(&self, decision: Decision) -> anyhow::Result<()> {
        match decision {
            Decision::Allow | Decision::Deny => {
                self.writer.policy().remember(decision == Decision::Allow)?;
            }
            Decision::Ask | Decision::Skip => {}
        }
        self.set_decision(decision);
        Ok(())
    }

    fn set_decision(&self, decision: Decision) {
        if self.state.decision.replace(decision) != decision {
            self.writer.set_enabled(decision == Decision::Allow);
            self.state.hint_requested.set(false);
        }
    }

    pub(super) fn hint(&self, jobs: &mut Jobs) {
        if !matches!(self.state.decision.get(), Decision::Ask | Decision::Allow)
            || self.state.hint_requested.replace(true)
        {
            return;
        }
        let writer = self.writer.clone();
        jobs.callback(async move {
            let found = tokio::task::spawn_blocking(move || has_abandoned_drafts(&writer)).await?;
            Ok(job::Callback::ui(move |_, cx| {
                if found && let Some(access) = &cx.interaction.draft_access {
                    match access.refresh() {
                        Decision::Allow => cx
                            .editor
                            .set_status("Unsaved drafts available. Run :recover to review them"),
                        Decision::Ask => cx.editor.set_status(
                            "Unsaved drafts available. Run :recover-policy to enable recovery",
                        ),
                        Decision::Skip | Decision::Deny => {}
                    }
                }
            }))
        });
    }
}

fn read_decision(file: &Path) -> anyhow::Result<Option<bool>> {
    match File::open(file) {
        Ok(file) => Ok(Some(serde_json::from_reader(file.take(32))?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

impl menu::Item for Decision {
    type Data = ();

    fn format(&self, _: &()) -> menu::Row<'_> {
        menu::Row::new([match self {
            Self::Skip => "Skip for this run",
            Self::Allow => "Keep drafts for this workspace",
            Self::Deny => "Disable drafts for this workspace",
            Self::Ask => unreachable!("undecided is not a menu item"),
        }])
    }
}

pub(crate) fn recover_policy(cx: &mut Context, _args: Args) -> anyhow::Result<Callback> {
    let prompt = cx
        .interaction
        .draft_access
        .as_ref()
        .context("Unsaved recovery is disabled for this launch")?
        .prompt();
    Ok(Box::new(move |compositor, _| {
        compositor.push(Box::new(prompt))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_workspace_choices_and_forgets_a_one_run_skip() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let workspace = directory.path().canonicalize()?;
        let drafts = workspace.join("drafts");
        std::fs::create_dir(&drafts)?;
        let file = workspace.join("policy.json");
        let launch = |default_allow| {
            DraftAccess::load(DraftWriter::new(
                drafts.clone(),
                workspace.clone(),
                WorkspacePolicy::new(file.clone(), default_allow),
            ))
        };
        let first = launch(false);
        assert!(!first.enabled());
        first.choose(Decision::Skip)?;
        assert!(launch(false).state.decision.get() == Decision::Ask);
        first.choose(Decision::Allow)?;
        assert!(launch(false).enabled());
        first.choose(Decision::Deny)?;
        assert!(!launch(true).enabled());
        Ok(())
    }
}
