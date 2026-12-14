//! Policy for keeping plaintext recovery drafts for the launch workspace.

use super::{
    drafts::{has_abandoned_drafts, DraftWriter},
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
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Decision {
    Skip,
    Allow,
    Deny,
}

impl WorkspacePolicy {
    pub(super) fn new(file: PathBuf) -> Self {
        Self { file }
    }

    fn decision(&self) -> anyhow::Result<Decision> {
        Ok(match read_decision(&self.file)? {
            Some(true) | None => Decision::Allow,
            Some(false) => Decision::Deny,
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
            Decision::Deny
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
        if self.state.decision.get() == Decision::Skip {
            return false;
        }
        let decision = self.writer.policy().decision().unwrap_or(Decision::Deny);
        self.set_decision(decision);
        decision == Decision::Allow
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
            Decision::Skip => {}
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
        if self.state.decision.get() != Decision::Allow || self.state.hint_requested.replace(true) {
            return;
        }
        let writer = self.writer.clone();
        jobs.callback(async move {
            let found = tokio::task::spawn_blocking(move || has_abandoned_drafts(&writer)).await?;
            Ok(job::Callback::ui(move |_, cx| {
                if found
                    && cx
                        .interaction
                        .draft_access
                        .as_ref()
                        .is_some_and(DraftAccess::enabled)
                {
                    cx.editor
                        .set_status("Unsaved drafts available. Run :recover to review them");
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
        let launch = || {
            DraftAccess::load(DraftWriter::new(
                drafts.clone(),
                workspace.clone(),
                WorkspacePolicy::new(file.clone()),
            ))
        };
        let first = launch();
        assert!(first.enabled());
        first.choose(Decision::Skip)?;
        assert!(!first.enabled());
        assert!(launch().enabled());
        first.choose(Decision::Deny)?;
        assert!(!launch().enabled());
        first.choose(Decision::Allow)?;
        assert!(launch().enabled());
        Ok(())
    }
}
