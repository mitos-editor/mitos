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
    origin: Option<DocumentId>,
    callbacks: crate::callbacks::EditorCallbackSender,
    pub name: String,
    pub settings: Option<std::sync::Arc<str>>,
    modified: bool,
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
        let modified = doc.is_some_and(Document::is_modified);
        let directory = doc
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
                        (path.parent() == Some(directory.as_path())
                            || path.parent() == Some(workspace.as_path()))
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
            origin: document,
            callbacks: self.callback_sender().clone(),
            modified,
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

    fn stream(&self, cancel: TaskHandle) -> Box<dyn Fn(plugins::StreamEvent) + Send> {
        let callbacks = self.callbacks.clone();
        let lifetime = self.cancel.clone();
        let workspace = self.workspace.clone();
        let origin = self.origin;
        let package = self
            .name
            .split_once('.')
            .map(|(id, _)| id.to_owned())
            .unwrap_or_default();
        let destination = std::sync::Arc::new(std::sync::OnceLock::new());
        Box::new(move |event| {
            if cancel.is_canceled() {
                return;
            }
            let lifetime = lifetime.clone();
            let destination = destination.clone();
            let workspace = workspace.clone();
            let package = package.clone();
            callbacks.send_blocking(move |editor| {
                if lifetime.is_canceled() {
                    return;
                }
                match event {
                    plugins::StreamEvent::Open(content) => {
                        let Some(view) = editor.tree.try_get(editor.tree.focus()) else {
                            return;
                        };
                        if Some(view.document_id()) != origin {
                            return;
                        }
                        match editor.open_plugin_stream(&package, workspace, content) {
                            Ok(id) => {
                                let _ = destination.set(id);
                            }
                            Err(error) => editor.set_error(|| error.to_string()),
                        }
                    }
                    plugins::StreamEvent::Append(text) => {
                        if let Some(id) = destination.get()
                            && let Some(doc) = editor.document_mut(*id)
                            && let Err(error) = doc.append_plugin_stream(text)
                        {
                            editor.set_error(|| error.to_string());
                        }
                    }
                }
            });
        })
    }

    pub fn jobs(&self, cancel: TaskHandle) -> plugins::JobHost {
        let directory = self.directory.clone().filter(|_| !self.modified);
        let workspace = self.workspace.clone();
        let trust = self.trust.clone();
        let callbacks = self.callbacks.clone();
        let lifetime = cancel.clone();
        let deadline = Instant::now() + PROCESS_TIMEOUT;
        let name = self.name.clone();
        plugins::JobHost {
            stream: self.stream(cancel.clone()),
            progress: Box::new(move |message| {
                let token = lifetime.clone();
                let text = format!("{name}: {message}");
                callbacks.send_blocking(move |editor| {
                    if !token.is_canceled() {
                        editor.set_status(text);
                    }
                });
            }),
            start: Box::new(move |program, args| {
                let directory = directory
                    .as_ref()
                    .context("open a saved file and save changes before running a plugin tool")?;
                ensure!(
                    trust
                        .query(&workspace, TrustQuery::PluginProcess)
                        .is_trusted(),
                    "trust this workspace before running plugin tools"
                );
                ensure!(
                    !cancel.is_canceled() && Instant::now() < deadline,
                    "plugin job expired"
                );
                let mut command = tokio::process::Command::new(program);
                command.current_dir(directory).args(args);
                Ok(stream_job(command, deadline, cancel.clone()))
            }),
        }
    }

    pub fn process_runner(&self, cancel: TaskHandle) -> Box<plugins::RunProcess> {
        process_runner(
            self.directory.clone(),
            self.workspace.clone(),
            self.trust.clone(),
            cancel,
        )
    }
}

/// Backpressure keeps an unread job bounded. Closing the reader drops the
/// native process future, which owns and terminates the child.
fn stream_job(
    command: tokio::process::Command,
    deadline: Instant,
    cancel: TaskHandle,
) -> plugins::JobReader {
    use plugins::JobEvent;
    use process::OutputChunk;
    let (sender, mut chunks) = tokio::sync::mpsc::channel(8);
    let (finish, receiver) = tokio::sync::oneshot::channel::<Result<Option<i32>>>();
    tokio::spawn(async move {
        let output = process::output_with_stream(
            command,
            process::OutputLimits::capture(OUTPUT_BYTES),
            Some(sender.clone()),
            None,
        );
        let result = tokio::select! {
            biased;
            _ = cancel.canceled() => Err(anyhow::anyhow!("plugin job was cancelled")),
            _ = sender.closed() => return,
            result = tokio::time::timeout_at(deadline, output) => result
                .context("plugin job timed out")
                .and_then(|output| output.map(|o| o.status.code())),
        };
        let _ = finish.send(result);
    });
    let mut result = Some(receiver);
    Box::new(move || {
        Ok(match chunks.blocking_recv() {
            Some(OutputChunk::Stdout(data)) => JobEvent::Stdout(data),
            Some(OutputChunk::Stderr(data)) => JobEvent::Stderr(data),
            None => JobEvent::Exited(result.take().context("job finished")?.blocking_recv()??),
        })
    })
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
        let directory = if matches!(options.directory, plugins::WorkingDirectory::Workspace) {
            &workspace
        } else {
            directory
                .as_ref()
                .context("open a saved file before running a plugin tool")?
        };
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
    let output = tokio::time::timeout_at(
        deadline,
        process::output_with_stream(command, limits, None, options.stdin),
    )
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
    async fn plugin_stream_separates_output_and_stops_on_cancel() -> Result<()> {
        use plugins::JobEvent;
        let mut controller = event::TaskController::new();
        let launch = |script: &str, token| {
            let mut command = tokio::process::Command::new("sh");
            command.args(["-c", script]);
            stream_job(command, Instant::now() + Duration::from_secs(10), token)
        };
        let mut read = launch("printf out; printf err >&2; exit 7", controller.restart());
        tokio::task::spawn_blocking(move || -> Result<()> {
            let (mut stdout, mut stderr) = (vec![], vec![]);
            loop {
                match read()? {
                    JobEvent::Stdout(data) => stdout.extend(data),
                    JobEvent::Stderr(data) => stderr.extend(data),
                    JobEvent::Exited(code) => {
                        assert_eq!(code, Some(7));
                        break;
                    }
                }
            }
            assert_eq!(stdout, b"out");
            assert_eq!(stderr, b"err");
            Ok(())
        })
        .await??;
        let mut read = launch("printf ready; exec sleep 15", controller.restart());
        let mut read = tokio::task::spawn_blocking(move || {
            assert!(matches!(read().unwrap(),JobEvent::Stdout(data) if data==b"ready"));
            read
        })
        .await?;
        controller.cancel();
        let error = tokio::time::timeout(
            Duration::from_secs(3),
            tokio::task::spawn_blocking(move || read().unwrap_err()),
        )
        .await??;
        assert!(error.to_string().contains("cancelled"));
        Ok(())
    }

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
                    directory: plugins::WorkingDirectory::Current,
                    stdin: None,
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
