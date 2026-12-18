//! Validate guest requests against the invocation's snapshot and stage editor effects.

use anyhow::{ensure, Context as _, Result};
use editor_core::{Rope, Selection};

use crate::{
    picker::{validate_spec, PickerSpec},
    runtime::editor_bindings::{BufferMetadata, Diagnostic, Location},
    tool::validate_process,
    BackgroundProcess, BufferFinding, CommandOutput, DiagnosticUpdate, FileFinding, PluginEvent,
    ProcessOptions, ProcessOutput, ToolContext, MAX_SELECTIONS, MAX_STATUS_BYTES, MAX_TEXT_BYTES,
};

const MAX_DIAGNOSTICS: usize = 256;
const MAX_BACKGROUND_PROCESSES: usize = 4;

/// The triggering document as it was when the callback was prepared.
pub struct DocumentContext {
    pub text: Rope,
    /// Selections from the active view, supplied for interactive commands.
    pub selection: Option<Selection>,
    pub language: Option<String>,
    pub file_name: Option<String>,
    pub binary: bool,
}

/// Owned context and host tool callbacks supplied by the editor for one invocation.
pub struct ExecutionContext {
    pub document: Option<DocumentContext>,
    pub workspace: Option<String>,
    pub workspace_trusted: bool,
    pub tools: ToolContext,
}

/// The snapshot, cached selections, and effects collected during a single callback.
pub(super) struct Execution {
    pub context: ExecutionContext,
    event: Option<PluginEvent>,
    selections: Option<Vec<String>>,
    ran_process: bool,
    output: CommandOutput,
}

impl Execution {
    pub fn new(context: ExecutionContext, event: Option<PluginEvent>) -> Self {
        Self {
            context,
            event,
            selections: None,
            ran_process: false,
            output: CommandOutput::default(),
        }
    }

    /// Reuse the same nonempty selections for reads and replacement validation.
    fn selected_text(&mut self) -> Result<&Vec<String>> {
        if self.selections.is_none() {
            let doc = self
                .context
                .document
                .as_ref()
                .context("this invocation has no document")?;
            let selection = doc
                .selection
                .as_ref()
                .context("this invocation has no selections")?;
            ensure!(!doc.binary, "plugins require a text document");
            let mut selected = Vec::new();
            let mut bytes_remaining = MAX_TEXT_BYTES;
            for range in selection.iter().filter(|range| !range.is_empty()) {
                let text = range.slice(doc.text.slice(..));
                ensure!(
                    selected.len() < MAX_SELECTIONS && text.len() <= bytes_remaining,
                    "too much selected text for a plugin"
                );
                bytes_remaining -= text.len();
                selected.push(text.to_string());
            }
            self.selections = Some(selected);
        }
        Ok(self.selections.as_ref().unwrap())
    }

    pub fn selections(&mut self) -> Result<Vec<String>> {
        Ok(self.selected_text()?.clone())
    }

    pub fn replace_selections(&mut self, replacements: Vec<String>) -> Result<()> {
        ensure!(
            self.selected_text()?.len() == replacements.len(),
            "expected one replacement per nonempty selection"
        );
        ensure!(
            replacements.iter().map(String::len).sum::<usize>() <= MAX_TEXT_BYTES,
            "plugin replacements exceed their byte limit"
        );
        self.output.replace_selections = Some(replacements);
        Ok(())
    }

    pub fn buffer_info(&self) -> Option<BufferMetadata> {
        self.context.document.as_ref().map(|doc| BufferMetadata {
            language: doc.language.clone(),
            file_name: doc.file_name.clone(),
        })
    }

    pub fn buffer_text(&self) -> Result<String> {
        let doc = self
            .context
            .document
            .as_ref()
            .context("this invocation has no document")?;
        ensure!(!doc.binary, "plugins require a text document");
        ensure!(
            doc.text.len() <= MAX_TEXT_BYTES,
            "document is too large for a plugin snapshot"
        );
        Ok(doc.text.to_string())
    }

    pub fn message(&mut self, text: String) -> Result<()> {
        ensure!(
            self.context
                .document
                .as_ref()
                .is_some_and(|doc| doc.selection.is_some()),
            "only commands can show a status message"
        );
        ensure!(
            text.len() <= MAX_STATUS_BYTES,
            "plugin message exceeds its byte limit"
        );
        self.output.status = Some(text);
        Ok(())
    }

    /// Validate the whole replacement batch before changing the pending findings.
    pub fn set_diagnostics(&mut self, findings: Vec<Diagnostic>) -> Result<()> {
        ensure!(
            findings.len() <= MAX_DIAGNOSTICS,
            "too many plugin diagnostics"
        );
        let mut bytes = 0;
        let mut buffer_findings = Vec::new();
        let mut file_findings = Vec::new();
        for finding in findings {
            ensure!(
                !finding.message.is_empty() && finding.message.len() <= MAX_STATUS_BYTES,
                "invalid plugin diagnostic message length"
            );
            bytes += finding.message.len();
            match finding.location {
                Location::Document(range) => {
                    let doc = self
                        .context
                        .document
                        .as_ref()
                        .context("this invocation has no document")?;
                    let (start, end) = (range.start as usize, range.end as usize);
                    ensure!(
                        start <= end && end <= doc.text.len_chars(),
                        "plugin diagnostic is out of bounds"
                    );
                    buffer_findings.push(BufferFinding {
                        start,
                        end,
                        severity: finding.severity,
                        message: finding.message,
                    });
                }
                Location::File(position) => {
                    ensure!(
                        self.ran_process,
                        "run a process before reporting file diagnostics"
                    );
                    ensure!(
                        !position.file.is_empty()
                            && position.line > 0
                            && position.column != Some(0),
                        "invalid plugin diagnostic file location"
                    );
                    bytes += position.file.len();
                    file_findings.push(FileFinding {
                        file: position.file,
                        line: position.line as usize,
                        column: position.column.map(|value| value as usize),
                        severity: finding.severity,
                        message: finding.message,
                    });
                }
            }
            ensure!(
                bytes <= MAX_TEXT_BYTES,
                "plugin diagnostics exceed their byte limit"
            );
        }
        self.output.diagnostics = Some(
            match (buffer_findings.is_empty(), file_findings.is_empty()) {
                (true, true) => DiagnosticUpdate::Clear,
                (false, true) => DiagnosticUpdate::Buffer(buffer_findings),
                (true, false) => DiagnosticUpdate::Files(file_findings),
                (false, false) => {
                    anyhow::bail!("use document ranges or file positions in one list")
                }
            },
        );
        Ok(())
    }

    pub fn run_process(
        &mut self,
        program: String,
        args: Vec<String>,
        options: ProcessOptions,
    ) -> Result<ProcessOutput> {
        let output = self.context.tools.run_process(program, args, options)?;
        self.ran_process = true;
        Ok(output)
    }

    pub fn workspace_root(&self) -> Result<String> {
        self.context
            .workspace
            .clone()
            .context("workspace path is not representable as UTF-8")
    }

    /// Stage a background launch for the editor to start after the workspace hook succeeds.
    pub fn spawn(&mut self, program: String, args: Vec<String>) -> Result<()> {
        ensure!(
            self.event == Some(PluginEvent::WorkspaceOpen),
            "background processes require a workspace-open hook"
        );
        ensure!(
            self.context.workspace_trusted,
            "trust this workspace with :workspace-trust to start plugin processes"
        );
        ensure!(
            self.output.background_processes.len() < MAX_BACKGROUND_PROCESSES,
            "too many background processes requested by this hook"
        );
        validate_process(&program, &args)?;
        self.output
            .background_processes
            .push(BackgroundProcess { program, args });
        Ok(())
    }

    pub fn open_picker(&mut self, spec: PickerSpec) -> Result<()> {
        ensure!(
            self.event.is_none()
                && self
                    .context
                    .document
                    .as_ref()
                    .is_some_and(|doc| doc.selection.is_some()),
            "a picker can only be opened by a command"
        );
        ensure!(
            self.output.picker.is_none(),
            "a command can open one picker"
        );
        validate_spec(&spec)?;
        self.output.picker = Some(spec);
        Ok(())
    }

    pub fn finish(self) -> CommandOutput {
        self.output
    }
}
