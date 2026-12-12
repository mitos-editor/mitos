//! Run configured tools against saved files and publish their plugin-owned findings.

use std::{
    collections::BTreeMap,
    fs::Metadata,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use ::diagnostics::DiagnosticProvider;
use anyhow::{ensure, Context as _, Result};
use editor_core::line_ending::line_end_char_index;
use event::{cancelable_future, TaskController, TaskHandle};
use plugins::{
    Completion, FileFinding, Invocation, ProcessOutput, RunnableCandidate, ToolContext, ToolReport,
};
use stdx::rope::RopeExt as _;
use tokio::time::Instant;
use workspace::trust::{TrustQuery, WorkspaceTrust};

use super::diagnostics::new_diagnostic;
use crate::{features::process, Document, DocumentId, Editor, ViewId};

const MAX_FILES: usize = 2048;
const OUTPUT_BYTES: u64 = 512 * 1024;
const PROCESS_TIMEOUT: Duration = Duration::from_secs(120);

type Files = BTreeMap<PathBuf, FileFindings>;

#[derive(Default)]
pub(in crate::editor) struct Tools {
    jobs: BTreeMap<String, TaskController>,
    reports: BTreeMap<String, Files>,
}

#[derive(PartialEq, Eq, Clone, Copy)]
struct FileStamp {
    modified: SystemTime,
    len: u64,
}

impl FileStamp {
    fn new(metadata: &Metadata) -> Option<Self> {
        metadata.is_file().then_some(Self {
            modified: metadata.modified().ok()?,
            len: metadata.len(),
        })
    }
}

struct FileFindings {
    stamp: FileStamp,
    findings: Vec<FileFinding>,
}

struct Target {
    name: String,
    directory: PathBuf,
    workspace: PathBuf,
    trust: WorkspaceTrust,
    documents: BTreeMap<PathBuf, (DocumentId, i32)>,
    cancel: TaskHandle,
}

pub struct ToolTask {
    target: Target,
    runnables: Vec<RunnableCandidate>,
    invocation: Invocation,
}

struct Report {
    stamps: BTreeMap<PathBuf, FileStamp>,
    completion: Completion<ToolReport>,
}

pub struct ToolFinished {
    target: Target,
    report: Option<Result<Report>>,
}

impl ToolTask {
    pub async fn run(self) -> ToolFinished {
        let report = cancelable_future(
            run_tool(&self.target, self.runnables, self.invocation),
            &self.target.cancel,
        )
        .await;
        ToolFinished {
            target: self.target,
            report,
        }
    }
}

impl Editor {
    pub fn prepare_plugin_tool(&mut self, name: String, args: Vec<String>) -> Result<ToolTask> {
        let (view, doc) = current_ref!(self);
        self.prepare_plugin_tool_for(name, args, doc.id(), Some(view.id))
    }

    pub(super) fn prepare_plugin_tool_for(
        &mut self,
        name: String,
        args: Vec<String>,
        document: DocumentId,
        view: Option<ViewId>,
    ) -> Result<ToolTask> {
        let command = self
            .plugin_commands()
            .get(&name)
            .context("unknown plugin command")?;
        let doc = self
            .document(document)
            .context("plugin tool document is closed")?;
        ensure!(
            command
                .when
                .as_ref()
                .is_none_or(|when| super::matches_context(when, doc)),
            "plugin command is unavailable for this buffer"
        );
        ensure!(command.tool, "not a plugin tool command");
        let path = doc
            .path()
            .context("open a saved file to run a plugin tool")?;
        ensure!(
            !doc.is_modified(),
            "save the current buffer before running the plugin tool"
        );
        let directory = path
            .parent()
            .context("file has no parent directory")?
            .to_path_buf();
        let workspace = doc.workspace_root().to_path_buf();
        ensure!(
            self.workspace_trust
                .query(&workspace, TrustQuery::PluginProcess)
                .is_trusted(),
            "trust this workspace with :workspace-trust before running a plugin tool"
        );
        let runnables = view.map_or_else(Vec::new, |view| runnables_at_cursor(doc, view));
        let invocation = self.plugins.prepare(&name, args, None, None)?;
        let documents = self
            .documents()
            .filter_map(|doc| Some((doc.path()?.to_path_buf(), (doc.id(), doc.version()))))
            .filter(|(path, _)| path.parent() == Some(directory.as_path()))
            .collect();
        self.clear_tool_diagnostics(&name);
        let cancel = self
            .plugin_tools
            .jobs
            .entry(name.clone())
            .or_default()
            .restart();
        Ok(ToolTask {
            target: Target {
                name,
                directory,
                workspace,
                trust: self.workspace_trust.clone(),
                documents,
                cancel,
            },
            runnables,
            invocation,
        })
    }

    pub fn finish_plugin_tool(&mut self, finished: ToolFinished) -> Result<()> {
        self.finish_plugin_tool_run(finished, true)
    }

    pub(super) fn finish_plugin_tool_run(
        &mut self,
        finished: ToolFinished,
        show_status: bool,
    ) -> Result<()> {
        let ToolFinished { target, report } = finished;
        if target.cancel.is_canceled()
            || !self
                .workspace_trust
                .query(&target.workspace, TrustQuery::PluginProcess)
                .is_trusted()
        {
            return Ok(());
        }
        let Some(report) = report else {
            return Ok(());
        };
        let Report { stamps, completion } = report?;
        let Some(report) = self.plugins.finish(completion).transpose()? else {
            return Ok(());
        };
        let provider = DiagnosticProvider::Plugin(Arc::from(target.name.as_str()));
        let mut files = Files::new();
        for finding in report.diagnostics {
            let path = stdx::path::normalize(target.directory.join(&finding.file));
            if let Some(&stamp) = stamps.get(&path) {
                files
                    .entry(path)
                    .or_insert_with(|| FileFindings {
                        stamp,
                        findings: Vec::new(),
                    })
                    .findings
                    .push(finding);
            }
        }
        let mut changed = Vec::new();
        for doc in self.documents_mut().filter(|doc| !doc.is_modified()) {
            let Some(path) = doc.path() else {
                continue;
            };
            if target
                .documents
                .get(path)
                .is_some_and(|&initial| initial != (doc.id(), doc.version()))
            {
                continue;
            }
            if let Some(findings) = files.get(path) {
                apply_findings(doc, findings, &provider);
                changed.push(doc.id());
            }
        }
        self.plugin_tools.reports.insert(target.name, files);
        self.notify_plugin_diagnostics(changed);
        if show_status {
            self.set_status(report.status);
        }
        Ok(())
    }

    pub(in crate::editor) fn restore_tool_diagnostics(&self, doc: &mut Document) {
        if let Some(path) = doc.path().map(Path::to_path_buf) {
            for (name, files) in &self.plugin_tools.reports {
                if let Some(findings) = files.get(&path) {
                    apply_findings(
                        doc,
                        findings,
                        &DiagnosticProvider::Plugin(Arc::from(name.as_str())),
                    );
                }
            }
        }
    }

    pub(super) fn clear_package_tool_state(&mut self, id: &str) {
        let belongs = |name: &str| {
            name.split_once('.')
                .is_some_and(|(package, _)| package == id)
        };
        self.plugin_tools.jobs.retain(|name, _| !belongs(name));
        self.plugin_tools.reports.retain(|name, _| !belongs(name));
    }

    pub(super) fn clear_plugin_tools(&mut self) {
        self.plugin_tools.jobs.clear();
        self.plugin_tools.reports.clear();
    }

    fn clear_tool_diagnostics(&mut self, name: &str) {
        if self.plugin_tools.reports.remove(name).is_some() {
            let provider = DiagnosticProvider::Plugin(Arc::from(name));
            let changed: Vec<_> = self
                .documents_mut()
                .filter(|doc| doc.diagnostics().iter().any(|d| d.provider == provider))
                .map(|doc| {
                    doc.replace_diagnostics([], &[], Some(&provider));
                    doc.id()
                })
                .collect();
            self.notify_plugin_diagnostics(changed);
        }
    }
}

fn runnables_at_cursor(doc: &Document, view: ViewId) -> Vec<RunnableCandidate> {
    let Some(syntax) = doc.syntax() else {
        return Vec::new();
    };
    let text = doc.text().slice(..);
    let cursor = doc.selection(view).primary().cursor(text);
    let byte = text.char_to_byte_idx(cursor) as u32;
    let mut tags =
        language::tags::tags_in_range(syntax, doc.syntax_loader(), text, None, byte..=byte)
            .filter(|tag| tag.start <= cursor && cursor < tag.end)
            .take(plugins::MAX_SELECTIONS)
            .collect::<Vec<_>>();
    tags.sort_by_key(|tag| tag.end - tag.start);
    tags.into_iter()
        .map(|tag| RunnableCandidate {
            kind: tag.kind.as_str().to_owned(),
            name: tag.name,
        })
        .collect()
}

async fn run_tool(
    target: &Target,
    runnables: Vec<RunnableCandidate>,
    invocation: Invocation,
) -> Result<Report> {
    let before = file_stamps(&target.directory).await?;
    let directory = target.directory.clone();
    let cancel = target.cancel.clone();
    let workspace = target.workspace.clone();
    let trust = target.trust.clone();
    let deadline = Instant::now() + PROCESS_TIMEOUT;
    let runtime = tokio::runtime::Handle::current();
    let context = ToolContext {
        runnables,
        run_process: Box::new(move |program, args| {
            ensure!(
                trust
                    .query(&workspace, TrustQuery::PluginProcess)
                    .is_trusted(),
                "trust this workspace with :workspace-trust before running a plugin tool"
            );
            runtime
                .block_on(cancelable_future(
                    run_process(&directory, program, args, deadline),
                    &cancel,
                ))
                .context("plugin tool was cancelled")?
        }),
    };
    let completion = tokio::task::spawn_blocking(move || invocation.run_tool(context)).await?;
    let mut stamps = file_stamps(&target.directory).await?;
    stamps.retain(|path, after| before.get(path) == Some(after));
    Ok(Report { stamps, completion })
}

async fn run_process(
    directory: &Path,
    program: String,
    args: Vec<String>,
    deadline: Instant,
) -> Result<ProcessOutput> {
    ensure!(Instant::now() < deadline, "plugin tool timed out");
    let mut command = tokio::process::Command::new(&program);
    command.current_dir(directory).args(args);
    let output = tokio::time::timeout_at(deadline, process::limited_output(command, OUTPUT_BYTES))
        .await
        .context("plugin tool timed out")?
        .with_context(|| format!("running {program}"))?;
    Ok(ProcessOutput {
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

async fn file_stamps(directory: &Path) -> Result<BTreeMap<PathBuf, FileStamp>> {
    let mut stamps = BTreeMap::new();
    let mut entries = tokio::fs::read_dir(directory).await?;
    let mut count = 0;
    while let Some(entry) = entries.next_entry().await? {
        count += 1;
        ensure!(
            count <= MAX_FILES,
            "too many entries in the plugin tool directory"
        );
        if entry.file_type().await?.is_file()
            && let Ok(metadata) = entry.metadata().await
            && let Some(stamp) = FileStamp::new(&metadata)
        {
            stamps.insert(entry.path(), stamp);
        }
    }
    Ok(stamps)
}

fn apply_findings(doc: &mut Document, file: &FileFindings, provider: &DiagnosticProvider) {
    if doc
        .path()
        .and_then(|path| path.metadata().ok())
        .and_then(|metadata| FileStamp::new(&metadata))
        != Some(file.stamp)
    {
        return;
    }
    let rope = doc.text().slice(..);
    let diagnostics = file
        .findings
        .iter()
        .filter_map(|finding| {
            let line = finding.line - 1;
            if line >= rope.len_lines(stdx::rope::LINE_TYPE) {
                return None;
            }
            let line_start = rope.line_to_char_idx(line);
            let end = line_end_char_index(&rope, line);
            let start = if let Some(column) = finding.column {
                let byte = rope.char_to_byte_idx(line_start).checked_add(column - 1)?;
                if byte > rope.char_to_byte_idx(end) {
                    return None;
                }
                let index = rope.byte_to_char_idx(byte);
                if rope.char_to_byte_idx(index) != byte {
                    return None;
                }
                index
            } else {
                line_start
                    + rope
                        .slice_chars(line_start..end)
                        .chars()
                        .take_while(|ch| ch.is_whitespace())
                        .count()
            };
            let end = if finding.column.is_some() && start < end {
                start + 1
            } else {
                end
            };
            Some(new_diagnostic(
                provider,
                line,
                start,
                end,
                finding.severity,
                finding.message.as_str().into(),
            ))
        })
        .collect::<Vec<_>>();
    doc.replace_diagnostics(diagnostics, &[], Some(provider));
}
