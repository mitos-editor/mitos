//! Run configured tools against saved files and publish their plugin-owned findings.

use std::{
    collections::BTreeMap,
    fs::Metadata,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use anyhow::{ensure, Context as _, Result};
use diagnostics::{Diagnostic, DiagnosticProvider, Severity};
use editor_core::line_ending::line_end_char_index;
use event::{cancelable_future, TaskController, TaskHandle};
use plugins::{Completion, Finding, Invocation, Process, ProcessOutput, ToolReport};
use stdx::rope::RopeExt as _;
use workspace::trust::TrustQuery;

use crate::{events::DiagnosticsDidChange, features::process, Document, DocumentId, Editor};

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
    findings: Vec<Finding>,
}

struct Target {
    name: String,
    directory: PathBuf,
    workspace: PathBuf,
    documents: BTreeMap<PathBuf, (DocumentId, i32)>,
    cancel: TaskHandle,
}

pub struct ToolTask {
    target: Target,
    process: Process,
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
            run_process(&self.target.directory, self.process, self.invocation),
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
    pub fn prepare_plugin_tool(&mut self, name: String) -> Result<ToolTask> {
        let command = self
            .plugin_commands()
            .get(&name)
            .context("unknown plugin command")?;
        ensure!(
            self.plugin_command_available(command),
            "plugin command is unavailable for this buffer"
        );
        let mut process = command
            .process
            .clone()
            .context("no tool configured for this command")?;
        let (view, doc) = current_ref!(self);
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
        if let Some(runnable) = &command.runnable {
            let text = doc.text().slice(..);
            let cursor = doc.selection(view.id).primary().cursor(text);
            let byte = text.char_to_byte_idx(cursor) as u32;
            let syntax = doc.syntax().context("buffer syntax is unavailable")?;
            let nearest =
                language::tags::tags_in_range(syntax, doc.syntax_loader(), text, None, byte..=byte)
                    .filter(|tag| {
                        tag.start <= cursor
                            && cursor < tag.end
                            && tag.kind.as_str() == runnable.kind
                            && runnable.name.is_match(&tag.name)
                    })
                    .min_by_key(|tag| tag.end - tag.start)
                    .context("no matching runnable at the cursor")?;
            for arg in &mut process.args {
                if arg.contains(plugins::RUNNABLE_ARG) {
                    *arg = arg.replace(plugins::RUNNABLE_ARG, &nearest.name);
                }
            }
        }
        let invocation = self.plugins.prepare(&name, Vec::new(), None, None)?;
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
                documents,
                cancel,
            },
            process,
            invocation,
        })
    }

    pub fn finish_plugin_tool(&mut self, finished: ToolFinished) -> Result<()> {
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
        self.notify_tool_diagnostics(changed);
        self.set_status(report.status);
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
        let names: Vec<_> = self
            .plugin_tools
            .reports
            .keys()
            .filter(|name| belongs(name))
            .cloned()
            .collect();
        for name in names {
            self.clear_tool_diagnostics(&name);
        }
    }

    pub(super) fn clear_plugin_tools(&mut self) {
        self.plugin_tools.jobs.clear();
        let names = self
            .plugin_tools
            .reports
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for name in names {
            self.clear_tool_diagnostics(&name);
        }
    }

    fn clear_tool_diagnostics(&mut self, name: &str) {
        if self.plugin_tools.reports.remove(name).is_some() {
            let provider = DiagnosticProvider::Plugin(Arc::from(name));
            let changed = self
                .documents_mut()
                .filter(|doc| doc.diagnostics().iter().any(|d| d.provider == provider))
                .map(|doc| {
                    doc.replace_diagnostics([], &[], Some(&provider));
                    doc.id()
                })
                .collect();
            self.notify_tool_diagnostics(changed);
        }
    }

    fn notify_tool_diagnostics(&mut self, docs: Vec<DocumentId>) {
        let events = self.events().clone();
        for doc in docs {
            events
                .dispatch(DiagnosticsDidChange { editor: self, doc })
                .report_to(self.status_sender());
        }
    }
}

async fn run_process(directory: &Path, config: Process, invocation: Invocation) -> Result<Report> {
    let before = file_stamps(directory).await?;
    let mut command = tokio::process::Command::new(&config.program);
    command.current_dir(directory).args(&config.args);
    let output = tokio::time::timeout(
        PROCESS_TIMEOUT,
        process::limited_output(command, OUTPUT_BYTES),
    )
    .await
    .context("plugin tool timed out")?
    .with_context(|| format!("running {}", config.program))?;
    let mut stamps = file_stamps(directory).await?;
    stamps.retain(|path, after| before.get(path) == Some(after));
    let output = ProcessOutput {
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    };
    let completion = tokio::task::spawn_blocking(move || invocation.run_tool(&output)).await?;
    Ok(Report { stamps, completion })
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
            Some(Diagnostic {
                range: diagnostics::Range { start, end },
                ends_at_word: false,
                starts_at_word: false,
                zero_width: start == end,
                line,
                message: finding.message.clone().into_boxed_str(),
                severity: Some(Severity::Error),
                code: None,
                provider: provider.clone(),
                tags: Vec::new(),
                source: match provider {
                    DiagnosticProvider::Plugin(name) => Some(name.as_ref().into()),
                    _ => None,
                },
                data: None,
            })
        })
        .collect::<Vec<_>>();
    doc.replace_diagnostics(diagnostics, &[], Some(provider));
}
