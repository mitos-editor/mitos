//! Run tools for commands, hooks and pickers under the same editor policy.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{ensure, Context as _, Result};
use event::{cancelable_future, TaskHandle};
use plugins::{OutputMode, ProcessOptions, ProcessOutput};
use tokio::time::Instant;
use workspace::trust::{TrustQuery, WorkspaceTrust};

use crate::{features::process, Document, DocumentId, Editor};

const OUTPUT_BYTES: u64 = 512 * 1024;
const PROCESS_TIMEOUT: Duration = Duration::from_secs(120);

/// The workspace, saved-file directory, and document versions for one invocation.
pub(super) struct ToolTarget {
    pub name: String,
    pub settings: Option<std::sync::Arc<str>>,
    pub directory: Option<PathBuf>,
    pub workspace: PathBuf,
    trust: WorkspaceTrust,
    pub documents: BTreeMap<PathBuf, (DocumentId, i32)>,
    pub cancel: TaskHandle,
}

impl Editor {
    /// Record the open documents next to the saved file and supersede any older task
    /// with the same package-qualified callback name.
    pub(super) fn prepare_plugin_tool_target(
        &mut self,
        name: String,
        document: Option<DocumentId>,
    ) -> ToolTarget {
        let doc = document.and_then(|id| self.document(id));
        let directory = doc
            .filter(|doc| !doc.is_modified())
            .and_then(Document::path)
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let workspace = doc
            .map_or(self.workspace.root(), Document::workspace_root)
            .to_path_buf();
        let documents = directory
            .as_ref()
            .map(|directory| {
                self.documents()
                    .filter_map(|doc| {
                        let path = doc.path()?;
                        (path.parent() == Some(directory.as_path()))
                            .then(|| (path.to_path_buf(), (doc.id(), doc.version())))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let cancel = self
            .plugins
            .jobs
            .entry(name.clone())
            .or_default()
            .restart(&workspace, &self.workspace_trust);
        ToolTarget {
            settings: name
                .split_once('.')
                .and_then(|(id, _)| self.config().plugin_settings.get(id).cloned()),
            name,
            directory,
            workspace,
            trust: self.workspace_trust.clone(),
            documents,
            cancel,
        }
    }
}

impl ToolTarget {
    pub fn is_trusted(&self) -> bool {
        self.trust
            .query(&self.workspace, TrustQuery::PluginProcess)
            .is_trusted()
    }

    pub fn process_runner(&self) -> Box<plugins::RunProcess> {
        process_runner(
            self.directory.clone(),
            self.workspace.clone(),
            self.trust.clone(),
            self.cancel.clone(),
        )
    }
}

/// Each invocation shares one deadline across all host calls. The synchronous
/// WASM worker waits here while the runtime owns process I/O and cancellation.
pub(super) fn process_runner(
    directory: Option<PathBuf>,
    workspace: PathBuf,
    trust: WorkspaceTrust,
    cancel: TaskHandle,
) -> Box<plugins::RunProcess> {
    let runtime = tokio::runtime::Handle::current();
    let deadline = Instant::now() + PROCESS_TIMEOUT;
    Box::new(move |program, args, options| {
        let directory = directory
            .as_ref()
            .context("open a saved file and save changes before running a plugin tool")?;
        ensure!(
            trust
                .query(&workspace, TrustQuery::PluginProcess)
                .is_trusted(),
            "trust this workspace with :workspace-trust before running a plugin tool"
        );
        runtime
            .block_on(cancelable_future(
                run_process(directory, program, args, options, deadline),
                &cancel,
            ))
            .context("plugin tool was cancelled")?
    })
}

async fn run_process(
    directory: &Path,
    program: String,
    args: Vec<String>,
    options: ProcessOptions,
    deadline: Instant,
) -> Result<ProcessOutput> {
    ensure!(Instant::now() < deadline, "plugin tool timed out");
    let mut command = tokio::process::Command::new(&program);
    command.current_dir(directory).args(args);
    let limit = |mode| matches!(mode, OutputMode::Capture).then_some(OUTPUT_BYTES);
    let limits = process::OutputLimits {
        stdout: limit(options.stdout),
        stderr: limit(options.stderr),
    };
    let output = tokio::time::timeout_at(deadline, process::limited_output(command, limits))
        .await
        .context("plugin tool timed out")?
        .with_context(|| format!("running {program}"))?;
    Ok(ProcessOutput {
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::features::plugins::Job;

    #[tokio::test]
    async fn plugin_tool_stops_when_its_workspace_loses_trust() -> Result<()> {
        let root = tempfile::tempdir()?;
        let workspace = root.path().canonicalize()?;
        let trust = WorkspaceTrust::new(Default::default(), workspace.join("trust"));
        trust.trust(&workspace)?;
        let mut job = Job::default();
        let cancel = job.restart(&workspace, &trust);
        let runner = process_runner(
            Some(workspace.clone()),
            workspace.clone(),
            trust.clone(),
            cancel,
        );
        let running = tokio::task::spawn_blocking(move || {
            runner(
                "sh".into(),
                vec!["-c".into(), ": > started && exec sleep 15".into()],
                ProcessOptions {
                    stdout: OutputMode::Discard,
                    stderr: OutputMode::Discard,
                },
            )
        });

        tokio::time::timeout(Duration::from_secs(5), async {
            while !workspace.join("started").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        trust.exclude(&workspace)?;
        job.refresh_trust(&trust);
        let result = tokio::time::timeout(Duration::from_secs(5), running).await??;
        assert!(result
            .err()
            .is_some_and(|error| error.to_string().contains("cancelled")));
        Ok(())
    }
}
