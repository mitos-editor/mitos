use anyhow::{ensure, Context as _, Result};
use editor_core::{Rope, Selection};

use crate::{
    runtime::editor_bindings::{BufferSnapshot, Diagnostic, Location},
    tool::validate_process,
    BackgroundProcess, BufferFinding, CommandOutput, DiagnosticUpdate, FileFinding, PluginEvent,
    ProcessOutput, ToolContext, MAX_SELECTIONS, MAX_STATUS_BYTES, MAX_TEXT_BYTES,
};

const MAX_DIAGNOSTICS: usize = 256;
const MAX_BACKGROUND_PROCESSES: usize = 4;

pub struct DocumentContext {
    pub text: Rope,
    pub selection: Option<Selection>,
    pub language: Option<String>,
    pub file_name: Option<String>,
    pub binary: bool,
}

pub struct ExecutionContext {
    pub document: Option<DocumentContext>,
    pub workspace: Option<String>,
    pub workspace_trusted: bool,
    pub tools: ToolContext,
}

pub(super) struct Execution {
    pub context: ExecutionContext,
    event: Option<PluginEvent>,
    selections: Option<Vec<String>>,
    replacement_bytes: usize,
    diagnostic_bytes: usize,
    ran_process: bool,
    output: CommandOutput,
}

impl Execution {
    pub fn new(context: ExecutionContext, event: Option<PluginEvent>) -> Self {
        Self {
            context,
            event,
            selections: None,
            replacement_bytes: 0,
            diagnostic_bytes: 0,
            ran_process: false,
            output: CommandOutput::default(),
        }
    }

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
            self.replacement_bytes = MAX_TEXT_BYTES - bytes_remaining;
            self.selections = Some(selected);
        }
        Ok(self.selections.as_ref().unwrap())
    }

    pub fn selections(&mut self) -> Result<Vec<String>> {
        Ok(self.selected_text()?.clone())
    }

    pub fn replace_selection(&mut self, index: usize, text: String) -> Result<()> {
        self.selected_text()?;
        let originals = self.selections.as_ref().unwrap();
        let previous = self
            .output
            .replace_selections
            .as_ref()
            .unwrap_or(originals)
            .get(index)
            .context("selection index out of bounds")?;
        let bytes = self.replacement_bytes - previous.len() + text.len();
        ensure!(
            bytes <= MAX_TEXT_BYTES,
            "plugin replacements exceed their byte limit"
        );
        self.output
            .replace_selections
            .get_or_insert_with(|| originals.clone())[index] = text;
        self.replacement_bytes = bytes;
        Ok(())
    }

    pub fn buffer(&self) -> Result<BufferSnapshot> {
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
        Ok(BufferSnapshot {
            text: doc.text.to_string(),
            language: doc.language.clone(),
            file_name: doc.file_name.clone(),
        })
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

    pub fn clear_diagnostics(&mut self) {
        self.output.diagnostics = Some(DiagnosticUpdate::Clear);
        self.diagnostic_bytes = 0;
    }

    pub fn report_diagnostic(&mut self, finding: Diagnostic) -> Result<()> {
        let count = match &self.output.diagnostics {
            Some(DiagnosticUpdate::Buffer(findings)) => findings.len(),
            Some(DiagnosticUpdate::Files(findings)) => findings.len(),
            _ => 0,
        };
        ensure!(count < MAX_DIAGNOSTICS, "too many plugin diagnostics");
        ensure!(
            !finding.message.is_empty() && finding.message.len() <= MAX_STATUS_BYTES,
            "invalid plugin diagnostic message length"
        );
        let bytes = self.diagnostic_bytes
            + finding.message.len()
            + match &finding.location {
                Location::Document(_) => 0,
                Location::File(position) => position.file.len(),
            };
        ensure!(
            bytes <= MAX_TEXT_BYTES,
            "plugin diagnostics exceed their byte limit"
        );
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
                let findings = match &mut self.output.diagnostics {
                    Some(DiagnosticUpdate::Files(_)) => {
                        anyhow::bail!("report document ranges or file positions in one invocation")
                    }
                    Some(DiagnosticUpdate::Buffer(findings)) => findings,
                    update => {
                        let DiagnosticUpdate::Buffer(findings) =
                            update.insert(DiagnosticUpdate::Buffer(Vec::new()))
                        else {
                            unreachable!()
                        };
                        findings
                    }
                };
                findings.push(BufferFinding {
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
                    !position.file.is_empty() && position.line > 0 && position.column != Some(0),
                    "invalid plugin diagnostic file location"
                );
                let findings = match &mut self.output.diagnostics {
                    Some(DiagnosticUpdate::Buffer(_)) => {
                        anyhow::bail!("report document ranges or file positions in one invocation")
                    }
                    Some(DiagnosticUpdate::Files(findings)) => findings,
                    update => {
                        let DiagnosticUpdate::Files(findings) =
                            update.insert(DiagnosticUpdate::Files(Vec::new()))
                        else {
                            unreachable!()
                        };
                        findings
                    }
                };
                findings.push(FileFinding {
                    file: position.file,
                    line: position.line as usize,
                    column: position.column.map(|value| value as usize),
                    severity: finding.severity,
                    message: finding.message,
                });
            }
        }
        self.diagnostic_bytes = bytes;
        Ok(())
    }

    pub fn run_process(&mut self, program: String, args: Vec<String>) -> Result<ProcessOutput> {
        let output = self.context.tools.run_process(program, args)?;
        self.ran_process = true;
        Ok(output)
    }

    pub fn workspace_root(&self) -> Result<String> {
        self.context
            .workspace
            .clone()
            .context("workspace path is not representable as UTF-8")
    }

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

    pub fn finish(self) -> CommandOutput {
        self.output
    }
}
