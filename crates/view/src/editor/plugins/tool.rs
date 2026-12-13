//! Run plugin tools on the host. File findings belong to the saved files the
//! tool examined and can be restored when those files are opened later.

use std::{
    collections::BTreeMap,
    fs::Metadata,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime},
};

use ::diagnostics::DiagnosticProvider;
use anyhow::{ensure, Context as _, Result};
use editor_core::line_ending::line_end_char_index;
use event::{cancelable_future, TaskController, TaskHandle};
use plugins::{FileFinding, OutputMode, ProcessOptions, ProcessOutput};
use stdx::rope::RopeExt as _;
use tokio::time::Instant;
use workspace::trust::{TrustQuery, WorkspaceTrust};

use super::diagnostics::new_diagnostic;
use crate::{features::process, Document, DocumentId, Editor};

const MAX_FILES: usize = 2048;
const OUTPUT_BYTES: u64 = 512 * 1024;
const PROCESS_TIMEOUT: Duration = Duration::from_secs(120);

pub(super) type FileStamps = BTreeMap<PathBuf, FileStamp>;

type Files = BTreeMap<PathBuf, FileFindings>;

/// Cancel in-flight tool requests by callback name and retain their latest file reports.
#[derive(Default)]
pub(in crate::editor) struct Tools {
    jobs: BTreeMap<String, TaskController>,
    reports: BTreeMap<String, Files>,
    pub(super) picker: TaskController,
}

/// On-disk size and modification time used to check whether a report still applies.
#[derive(PartialEq, Eq, Clone, Copy)]
pub(super) struct FileStamp {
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

/// The workspace, saved-file directory, and document versions for one invocation.
pub(super) struct ToolTarget {
    pub name: String,
    directory: Option<PathBuf>,
    pub workspace: PathBuf,
    trust: WorkspaceTrust,
    documents: BTreeMap<PathBuf, (DocumentId, i32)>,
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
            .plugin_tools
            .jobs
            .entry(name.clone())
            .or_default()
            .restart();
        ToolTarget {
            name,
            directory,
            workspace,
            trust: self.workspace_trust.clone(),
            documents,
            cancel,
        }
    }

    /// Replace the callback's file report using only files that passed the disk
    /// checks. Check open document versions before applying findings.
    pub(super) fn publish_plugin_file_findings(
        &mut self,
        target: ToolTarget,
        stamps: FileStamps,
        findings: Vec<FileFinding>,
    ) {
        self.clear_tool_diagnostics(&target.name);
        let Some(directory) = target.directory else {
            return;
        };
        let provider = DiagnosticProvider::Plugin(Arc::from(target.name.as_str()));
        let mut files = Files::new();
        for finding in findings {
            let path = stdx::path::normalize(directory.join(&finding.file));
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
            let Some(path) = doc.path() else { continue };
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
    }

    /// Restore cached findings on open when the file still matches the report.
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
        self.plugin_tools.picker.cancel();
        let belongs = |name: &str| {
            name.split_once('.')
                .is_some_and(|(package, _)| package == id)
        };
        self.plugin_tools.jobs.retain(|name, _| !belongs(name));
        self.plugin_tools.reports.retain(|name, _| !belongs(name));
    }

    pub(super) fn clear_plugin_tools(&mut self) {
        self.plugin_tools.picker.cancel();
        self.plugin_tools.jobs.clear();
        self.plugin_tools.reports.clear();
    }

    /// Remove the callback's cached file report and its findings in open buffers.
    pub(super) fn clear_tool_diagnostics(&mut self, name: &str) {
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

/// Records file metadata lazily, just before the invocation's first tool starts.
pub(super) struct ProcessCapture {
    directory: Option<PathBuf>,
    before: Arc<OnceLock<FileStamps>>,
}

impl ProcessCapture {
    /// Check the saved files again after the callback completes.
    pub async fn unchanged_files(self) -> Result<FileStamps> {
        if let (Some(directory), Some(before)) = (&self.directory, self.before.get()) {
            let mut stamps = file_stamps(directory).await?;
            stamps.retain(|path, after| before.get(path) == Some(after));
            Ok(stamps)
        } else {
            Ok(FileStamps::new())
        }
    }
}

impl ToolTarget {
    pub fn is_trusted(&self) -> bool {
        self.trust
            .query(&self.workspace, TrustQuery::PluginProcess)
            .is_trusted()
    }

    /// Give the WASM worker a synchronous host call that waits on async process I/O.
    /// All calls in the invocation share one deadline.
    pub fn process_runner(&self) -> (Box<plugins::RunProcess>, ProcessCapture) {
        let directory = self.directory.clone();
        let capture = ProcessCapture {
            directory: directory.clone(),
            before: Arc::default(),
        };
        let before = capture.before.clone();
        let cancel = self.cancel.clone();
        let workspace = self.workspace.clone();
        let trust = self.trust.clone();
        let deadline = Instant::now() + PROCESS_TIMEOUT;
        let runtime = tokio::runtime::Handle::current();
        let run = move |program, args, options| {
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
                    async {
                        if before.get().is_none() {
                            let stamps = file_stamps(directory).await?;
                            let _ = before.set(stamps);
                        }
                        run_process(directory, program, args, options, deadline).await
                    },
                    &cancel,
                ))
                .context("plugin tool was cancelled")?
        };
        (Box::new(run), capture)
    }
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

/// Run picker tools from the workspace root with the request's cancellation handle.
/// Pickers return rows, so this path skips the file scan.
pub(super) fn picker_process_runner(
    workspace: PathBuf,
    trust: WorkspaceTrust,
    cancel: TaskHandle,
) -> Box<plugins::RunProcess> {
    let runtime = tokio::runtime::Handle::current();
    let deadline = Instant::now() + PROCESS_TIMEOUT;
    Box::new(move |program, args, options| {
        ensure!(
            trust
                .query(&workspace, TrustQuery::PluginProcess)
                .is_trusted(),
            "trust this workspace with :workspace-trust before running a plugin tool"
        );
        runtime
            .block_on(cancelable_future(
                run_process(&workspace, program, args, options, deadline),
                &cancel,
            ))
            .context("plugin picker tool was cancelled")?
    })
}

/// Scan direct entries only. The limit also counts entries that are skipped.
async fn file_stamps(directory: &Path) -> Result<FileStamps> {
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

/// Convert one-based file positions into editor ranges after checking disk metadata.
/// A byte column can mark a character or the end of the line. Without one,
/// mark the text after indentation.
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
