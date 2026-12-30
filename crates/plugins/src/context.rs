//! Validate guest requests against the invocation's snapshot and stage editor effects.

use anyhow::{ensure, Context as _, Result};
use editor_core::{Range, Rope, Selection, Transaction};
use stdx::rope::{RopeExt as _, LINE_TYPE};

use crate::{
    picker::{validate_spec, PickerSpec},
    runtime::editor_bindings::{self as api, Diagnostic, Location},
    tool::validate_process,
    BackgroundProcess, BufferFinding, CommandOutput, DiagnosticUpdate, DocumentEffect, FileFinding,
    PluginEvent, ProcessOptions, ProcessOutput, RunProcess, SyntaxNode, SyntaxTag, MAX_SELECTIONS,
    MAX_STATUS_BYTES, MAX_TEXT_BYTES,
};

pub use api::{Decoration, DecorationKind};

const MAX_DIAGNOSTICS: usize = 256;
const MAX_BACKGROUND_PROCESSES: usize = 4;

/// Read a syntax tree captured with the document snapshot.
pub trait SyntaxProvider: Send {
    fn tag_at_cursor(
        &self,
        text: editor_core::RopeSlice<'_>,
        cursor: usize,
        kind: &str,
        pattern: &regex::Regex,
    ) -> Option<SyntaxTag>;
    fn nodes(
        &self,
        text: editor_core::RopeSlice<'_>,
        kind: &str,
        span: std::ops::Range<usize>,
    ) -> Result<Vec<SyntaxNode>>;
    fn syntax_path(&self, text: editor_core::RopeSlice<'_>, offset: usize) -> Vec<SyntaxNode>;
}

pub const MAX_OPEN_FILES: usize = 256;

/// A cheap copy of the editor's rope. Only interactive commands get these.
pub struct OpenFileSnapshot {
    pub text: Rope,
    pub language: Option<String>,
    pub modified: bool,
}

/// The triggering document as it was when the callback was prepared.
pub struct DocumentContext {
    pub open_files: std::collections::BTreeMap<String, OpenFileSnapshot>,
    pub mode: Option<String>,
    pub text: Rope,
    /// Selections from the active view, supplied for interactive commands.
    pub selection: Option<Selection>,
    pub language: Option<String>,
    pub file_name: Option<String>,
    pub path: Option<String>,
    pub modified: bool,
    pub binary: bool,
    pub syntax: Option<Box<dyn SyntaxProvider>>,
}

/// Owned context and host tool callbacks supplied by the editor for one invocation.
pub struct ExecutionContext {
    pub jobs: Option<crate::JobHost>,
    /// JSON for this plugin only, captured when the callback or picker starts.
    pub settings: Option<std::sync::Arc<str>>,
    pub document: Option<DocumentContext>,
    pub workspace: Option<String>,
    pub workspace_trusted: bool,
    pub run_process: Box<RunProcess>,
}

impl ExecutionContext {
    fn text_document(&self) -> Result<&DocumentContext> {
        let doc = self
            .document
            .as_ref()
            .context("this invocation has no document")?;
        ensure!(!doc.binary, "plugins require a text document");
        Ok(doc)
    }
}

/// The host enforces the same permissions for Rust and direct WIT callers.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Callback {
    Command,
    Hook(PluginEvent),
    Picker,
    Preview,
    Query,
}

/// The snapshot, cached selections, and effects collected during a single callback.
pub(super) struct Execution {
    pub(super) preview_text: Option<String>,
    pub(super) reader: Option<crate::JobReader>,
    updates: usize,
    last_update: Option<std::time::Instant>,
    context: ExecutionContext,
    callback: Callback,
    selections: Option<Vec<String>>,
    tool_directory: Option<crate::WorkingDirectory>,
    temporary_files: Vec<tempfile::NamedTempFile>,
    output: CommandOutput,
}

impl Execution {
    pub(super) fn new(context: ExecutionContext, callback: Callback) -> Self {
        Self {
            context,
            callback,
            selections: None,
            reader: None,
            preview_text: None,
            updates: 0,
            last_update: None,
            tool_directory: None,
            temporary_files: Vec::new(),
            output: CommandOutput::default(),
        }
    }

    fn is_command(&self) -> bool {
        self.callback == Callback::Command
    }

    pub(super) fn check_write(&self) -> Result<()> {
        ensure!(
            !matches!(self.callback, Callback::Query | Callback::Preview),
            "this callback is read-only"
        );
        Ok(())
    }

    fn command_document(&self) -> Result<(&DocumentContext, &Selection)> {
        let doc = self.context.text_document()?;
        let selection = doc
            .selection
            .as_ref()
            .context("this invocation has no selections")?;
        Ok((doc, selection))
    }

    pub fn has_selection(&self) -> bool {
        self.context
            .document
            .as_ref()
            .is_some_and(|doc| !doc.binary && doc.selection.is_some())
    }

    pub fn selection(&self) -> Result<api::Selection> {
        let (_, selection) = self.command_document()?;
        ensure!(
            selection.len() <= MAX_SELECTIONS,
            "too many plugin selections"
        );
        let ranges = selection
            .iter()
            .map(|range| {
                Ok(api::SelectionRange {
                    anchor: range.anchor.try_into()?,
                    head: range.head.try_into()?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(api::Selection {
            ranges,
            primary: selection.primary_index() as u32,
        })
    }

    pub fn cursor(&self) -> Result<u32> {
        let (doc, selection) = self.command_document()?;
        Ok(selection.primary().cursor(doc.text.slice(..)).try_into()?)
    }

    pub fn has_syntax(&self) -> bool {
        self.context
            .document
            .as_ref()
            .is_some_and(|doc| !doc.binary && doc.syntax.is_some())
    }

    pub fn tag_at_cursor(&self, kind: &str, name_pattern: &str) -> Result<Option<SyntaxTag>> {
        let (doc, selection) = self.command_document()?;
        ensure!(
            !kind.is_empty()
                && kind.len() <= MAX_STATUS_BYTES
                && name_pattern.len() <= MAX_STATUS_BYTES,
            "invalid syntax tag selector"
        );
        let pattern = regex::Regex::new(name_pattern).context("invalid syntax tag name pattern")?;
        let text = doc.text.slice(..);
        Ok(doc.syntax.as_ref().and_then(|syntax| {
            syntax.tag_at_cursor(text, selection.primary().cursor(text), kind, &pattern)
        }))
    }

    pub fn nodes(&self, kind: &str, span: api::Range) -> Result<Vec<SyntaxNode>> {
        let doc = self.context.text_document()?;
        ensure!(!kind.is_empty() && kind.len() <= 128, "invalid syntax kind");
        let span = span.start as usize..span.end as usize;
        ensure!(
            span.start <= span.end && span.end <= doc.text.len_chars(),
            "invalid syntax range"
        );
        let Some(syntax) = doc.syntax.as_ref() else {
            return Ok(vec![]);
        };
        syntax.nodes(doc.text.slice(..), kind, span)
    }

    pub fn syntax_path(&self, offset: usize) -> Result<Vec<SyntaxNode>> {
        let doc = self.context.text_document()?;
        ensure!(
            offset <= doc.text.len_chars(),
            "syntax offset is out of bounds"
        );
        Ok(doc
            .syntax
            .as_ref()
            .map(|syntax| syntax.syntax_path(doc.text.slice(..), offset))
            .unwrap_or_default())
    }

    fn check_document_effect(&self) -> Result<()> {
        self.check_write()?;
        ensure!(
            self.output.document.is_none(),
            "a callback can queue only one edit, selection change or diagnostic batch"
        );
        Ok(())
    }

    pub fn set_selection(&mut self, value: api::Selection) -> Result<()> {
        ensure!(self.is_command(), "only commands can edit the document");
        self.check_document_effect()?;
        let (doc, _) = self.command_document()?;
        let primary = value.primary as usize;
        ensure!(
            value.ranges.len() <= MAX_SELECTIONS && primary < value.ranges.len(),
            "invalid plugin selection size or primary index"
        );
        let mut previous: Option<Range> = None;
        let ranges = value
            .ranges
            .into_iter()
            .map(|range| {
                let range = Range::new(range.anchor as usize, range.head as usize);
                ensure!(
                    range.to() <= doc.text.len_chars()
                        && range.grapheme_aligned(doc.text.slice(..)) == range,
                    "plugin selection must be on grapheme boundaries within the document"
                );
                ensure!(
                    previous
                        .is_none_or(|prev| prev.from() < range.from() && !prev.overlaps(&range)),
                    "plugin selections must be ordered and disjoint"
                );
                previous = Some(range);
                Ok(range)
            })
            .collect::<Result<_>>()?;
        self.output.document = Some(DocumentEffect::SetSelection(Selection::new(
            ranges, primary,
        )));
        Ok(())
    }

    pub fn edit(&mut self, edits: Vec<api::TextEdit>) -> Result<()> {
        ensure!(self.is_command(), "only commands can edit the document");
        self.check_document_effect()?;
        let (doc, _) = self.command_document()?;
        let transaction = Self::transaction(&doc.text, edits)?;
        self.output.document = Some(DocumentEffect::Edit(transaction));
        Ok(())
    }

    pub fn edit_files(&mut self, files: Vec<api::FileEdit>) -> Result<()> {
        self.check_document_effect()?;
        ensure!(
            (1..=32).contains(&files.len()),
            "expected one to 32 open files"
        );
        let mut prepared = std::collections::BTreeMap::new();
        let mut count = 0;
        let mut bytes = 0;
        for file in files {
            count += file.edits.len();
            bytes += file.edits.iter().map(|edit| edit.text.len()).sum::<usize>();
            ensure!(
                count <= MAX_SELECTIONS && bytes <= MAX_TEXT_BYTES,
                "too many workspace edits or text bytes"
            );
            let snapshot = self.open_file(&file.path)?;
            let transaction = Self::transaction(&snapshot.text, file.edits)?;
            ensure!(
                prepared.insert(file.path, transaction).is_none(),
                "duplicate workspace edit target"
            );
        }
        self.output.document = Some(DocumentEffect::EditFiles(prepared));
        Ok(())
    }

    fn transaction(text: &Rope, edits: Vec<api::TextEdit>) -> Result<Transaction> {
        ensure!(
            !edits.is_empty() && edits.len() <= MAX_SELECTIONS,
            "invalid plugin edit count"
        );
        let mut previous_end = 0;
        let mut bytes = 0;
        for edit in &edits {
            let api::Range { start, end } = edit.range;
            ensure!(
                previous_end <= start && start <= end && end as usize <= text.len_chars(),
                "plugin edits must be ordered, non-overlapping and within the document"
            );
            previous_end = end;
            bytes += edit.text.len();
            ensure!(
                bytes <= MAX_TEXT_BYTES,
                "plugin edits exceed their byte limit"
            );
        }
        let changes = edits.into_iter().map(|edit| {
            (
                edit.range.start as usize,
                edit.range.end as usize,
                (!edit.text.is_empty()).then(|| edit.text.into()),
            )
        });
        Ok(Transaction::change(text, changes))
    }

    /// Reuse the same nonempty selections for reads and replacement validation.
    fn selected_text(&mut self) -> Result<&Vec<String>> {
        if self.selections.is_none() {
            let (doc, selection) = self.command_document()?;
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

    pub fn selected_texts(&mut self) -> Result<Vec<String>> {
        Ok(self.selected_text()?.clone())
    }

    pub fn replace_selections(&mut self, replacements: Vec<String>) -> Result<()> {
        ensure!(self.is_command(), "only commands can edit the document");
        self.check_document_effect()?;
        ensure!(
            self.selected_text()?.len() == replacements.len(),
            "expected one replacement per nonempty selection"
        );
        ensure!(
            replacements.iter().map(String::len).sum::<usize>() <= MAX_TEXT_BYTES,
            "plugin replacements exceed their byte limit"
        );
        self.output.document = Some(DocumentEffect::ReplaceSelections(replacements));
        Ok(())
    }

    pub fn mode(&self) -> Option<String> {
        self.context.document.as_ref()?.mode.clone()
    }

    pub fn document_metadata(&self) -> Option<api::DocumentInfo> {
        self.context.document.as_ref().map(|doc| api::DocumentInfo {
            language: doc.language.clone(),
            file_name: doc.file_name.clone(),
            path: doc.path.clone(),
            modified: doc.modified,
        })
    }

    pub(super) fn document_text(&self) -> Result<editor_core::RopeSlice<'_>> {
        let doc = self.context.text_document()?;
        Ok(doc.text.slice(..))
    }

    pub fn text(&self, span: api::Range) -> Result<String> {
        let text = self.document_text()?;
        ensure!(
            span.start <= span.end && span.end as usize <= text.len_chars(),
            "invalid text range"
        );
        bounded_text(text.slice_chars(span.start as usize..span.end as usize))
    }

    pub fn document_range(&self) -> Result<api::Range> {
        Ok(api::Range {
            start: 0,
            end: self.document_text()?.len_chars().try_into()?,
        })
    }

    pub fn line_range(&self, index: u32) -> Result<api::Range> {
        let text = self.document_text()?;
        let line = index as usize;
        ensure!(line < text.len_lines(LINE_TYPE), "line out of bounds");
        Ok(api::Range {
            start: text.line_to_char_idx(line).try_into()?,
            end: editor_core::line_ending::line_end_char_index(&text, line).try_into()?,
        })
    }

    pub fn line_count(&self) -> Result<u32> {
        Ok(self.document_text()?.len_lines(LINE_TYPE).try_into()?)
    }

    pub fn line(&self, index: u32) -> Result<String> {
        let text = self.document_text()?;
        ensure!(
            (index as usize) < text.len_lines(LINE_TYPE),
            "line out of bounds"
        );
        bounded_text(editor_core::line_ending::line_without_line_ending(
            &text,
            index as usize,
        ))
    }

    pub fn position_at(&self, offset: u32) -> Result<api::Position> {
        Self::snapshot_position(&self.context, offset)
    }

    pub(super) fn snapshot_position(
        context: &ExecutionContext,
        offset: u32,
    ) -> Result<api::Position> {
        let text = &context.text_document()?.text;
        ensure!(offset as usize <= text.len_chars(), "offset out of bounds");
        let line = text.char_to_line_idx(offset as usize);
        Ok(api::Position {
            line: line.try_into()?,
            column: (offset as usize - text.line_to_char_idx(line)).try_into()?,
        })
    }

    pub fn offset_at(&self, pos: api::Position) -> Result<u32> {
        let text = self.document_text()?;
        let line = pos.line as usize;
        ensure!(line < text.len_lines(LINE_TYPE), "line out of bounds");
        let index = text.line_to_char_idx(line) + pos.column as usize;
        ensure!(
            index <= text.len_chars() && text.char_to_line_idx(index) == line,
            "column out of bounds"
        );
        Ok(index.try_into()?)
    }

    pub fn word_at_cursor(&self) -> Result<String> {
        use editor_core::textobject::{textobject_word, TextObject};
        let (doc, selection) = self.command_document()?;
        let text = doc.text.slice(..);
        let range = textobject_word(text, selection.primary(), TextObject::Inside, 1, false);
        bounded_text(range.slice(text))
    }

    pub fn buffer_text(&self) -> Result<String> {
        let doc = self.context.text_document()?;
        ensure!(
            doc.text.len() <= MAX_TEXT_BYTES,
            "document is too large for a plugin snapshot"
        );
        Ok(doc.text.to_string())
    }

    pub fn set_statusline(&mut self, text: String) -> Result<()> {
        ensure!(
            matches!(self.callback, Callback::Command | Callback::Hook(_)),
            "only commands and hooks can set a status line label"
        );
        ensure!(
            text.len() <= 128 && !text.contains(char::is_control),
            "invalid status line label"
        );
        self.output.statusline = Some(text);
        Ok(())
    }

    pub fn message(&mut self, text: String) -> Result<()> {
        ensure!(self.is_command(), "only commands can show a status message");
        ensure!(
            text.len() <= MAX_STATUS_BYTES,
            "plugin message exceeds its byte limit"
        );
        self.output.status = Some(text);
        Ok(())
    }

    pub fn set_decorations(&mut self, layer: u8, items: Vec<Decoration>) -> Result<()> {
        self.check_write()?;
        ensure!(layer < 16, "unknown decoration layer");
        self.validate_decorations(&items)?;
        self.output.decorations.insert(layer, items);
        Ok(())
    }

    pub(super) fn validate_decorations(&self, items: &[Decoration]) -> Result<()> {
        let doc = self.document_text()?;
        ensure!(items.len() <= 1024, "too many plugin decorations");
        let mut bytes = 0;
        for item in items {
            let start = item.span.start as usize;
            let end = item.span.end as usize;
            ensure!(
                start <= end
                    && end <= doc.len_chars()
                    && editor_core::graphemes::ensure_grapheme_boundary_prev(doc, start) == start
                    && editor_core::graphemes::ensure_grapheme_boundary_prev(doc, end) == end,
                "invalid decoration range"
            );
            let inline = matches!(item.kind, DecorationKind::Conceal | DecorationKind::Replace);
            ensure!(
                item.scope.is_empty() == inline
                    && item.scope.len() <= 128
                    && !item.scope.contains(char::is_control)
                    && !item.text.contains(char::is_control),
                "invalid decoration text or scope"
            );
            match item.kind {
                DecorationKind::Conceal | DecorationKind::Replace => ensure!(
                    start < end
                        && doc.char_to_line_idx(start) == doc.char_to_line_idx(end)
                        && item.text.is_empty() == matches!(item.kind, DecorationKind::Conceal)
                        && !item.text.contains(['\u{2028}', '\u{2029}']),
                    "expected a single-line range and a label only for replacement"
                ),
                DecorationKind::Highlight => ensure!(
                    start < end && item.text.is_empty(),
                    "expected a nonempty highlight range"
                ),
                DecorationKind::VirtualText => ensure!(
                    start == end && !item.text.is_empty(),
                    "expected inline text at a single offset"
                ),
                DecorationKind::Gutter => ensure!(
                    start == end
                        && item.text.chars().count() == 1
                        && editor_core::graphemes::grapheme_width(&item.text) == 1,
                    "expected one gutter cell"
                ),
            }
            bytes += item.text.len() + item.scope.len();
            ensure!(bytes <= 64 * 1024, "decoration text exceeds 64 KiB");
        }
        Ok(())
    }

    pub fn refresh_providers(&mut self) -> Result<()> {
        ensure!(
            matches!(self.callback, Callback::Command | Callback::Hook(_)),
            "only commands and hooks can refresh providers"
        );
        self.output.refresh_providers = true;
        Ok(())
    }

    pub fn set_diagnostics(&mut self, group: Option<u8>, findings: Vec<Diagnostic>) -> Result<()> {
        ensure!(
            group.is_none_or(|id| id < 16),
            "diagnostic group must be between 0 and 15"
        );
        ensure!(
            self.context.document.is_some(),
            "only commands and document hooks can report diagnostics"
        );
        self.check_document_effect()?;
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
                    let (start, end) = (range.start as usize, range.end as usize);
                    ensure!(
                        start <= end && end <= self.context.text_document()?.text.len_chars(),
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
        let update = match (buffer_findings.is_empty(), file_findings.is_empty()) {
            (true, true) => DiagnosticUpdate::Clear,
            (false, true) => DiagnosticUpdate::Buffer(buffer_findings),
            (true, false) => DiagnosticUpdate::Files {
                directory: self
                    .tool_directory
                    .context("run a process before reporting file diagnostics")?,
                findings: file_findings,
            },
            (false, false) => {
                anyhow::bail!("use document ranges or file positions in one list")
            }
        };
        self.output.document = Some(DocumentEffect::Diagnostics { group, update });
        Ok(())
    }

    fn check_tool_access(&self) -> Result<()> {
        ensure!(
            !matches!(
                self.callback,
                Callback::Query
                    | Callback::Hook(
                        PluginEvent::DocumentClose
                            | PluginEvent::ConfigChange
                            | PluginEvent::FilesChanged
                            | PluginEvent::WorkspaceClose
                    )
            ),
            "this callback cannot run a process"
        );
        ensure!(
            self.context.workspace_trusted,
            "trust this workspace to use plugin tools"
        );
        Ok(())
    }

    pub fn executable_exists(&self, name: &str) -> Result<bool> {
        self.check_tool_access()?;
        validate_process(name, &[])?;
        Ok(stdx::env::binary_exists(name))
    }

    pub fn temporary_file(&mut self) -> Result<String> {
        self.check_tool_access()?;
        ensure!(
            self.temporary_files.len() < 4,
            "up to four temporary files per callback"
        );
        let file = tempfile::NamedTempFile::new()?;
        let path = file
            .path()
            .to_str()
            .context("temporary path is not UTF-8")?
            .to_owned();
        self.temporary_files.push(file);
        Ok(path)
    }

    pub fn read_temporary_file(&mut self, path: &str) -> Result<String> {
        use std::io::{Read, Seek};
        self.check_tool_access()?;
        // Never reopen a guest-supplied path. Tools may replace it or rename it.
        let file = self
            .temporary_files
            .iter_mut()
            .find(|f| f.path().to_str() == Some(path))
            .context("unknown temporary file")?
            .as_file_mut();
        file.rewind()?;
        let mut text = String::new();
        file.take(MAX_TEXT_BYTES as u64 + 1)
            .read_to_string(&mut text)?;
        ensure!(
            text.len() <= MAX_TEXT_BYTES,
            "temporary output exceeds 256 KiB"
        );
        Ok(text)
    }

    pub fn start_job(&mut self, program: String, args: Vec<String>) -> Result<()> {
        ensure!(
            self.is_command() && self.reader.is_none(),
            "only one streaming job per command at a time"
        );
        ensure!(
            self.context.workspace_trusted,
            "trust this workspace to run a plugin job"
        );
        validate_process(&program, &args)?;
        let host = self
            .context
            .jobs
            .as_ref()
            .context("streaming is unavailable")?;
        self.reader = Some((host.start)(program, args)?);
        self.tool_directory = Some(crate::WorkingDirectory::Current);
        Ok(())
    }

    pub fn read_job(&mut self) -> Result<crate::JobEvent> {
        let reader = self.reader.as_mut().context("no running plugin job")?;
        let chunk = reader();
        if matches!(chunk, Err(_) | Ok(crate::JobEvent::Exited(_))) {
            self.reader = None;
        }
        chunk
    }

    pub fn progress(&mut self, message: String) -> Result<()> {
        ensure!(self.is_command(), "only commands can report progress");
        ensure!(
            message.len() <= MAX_STATUS_BYTES && !message.contains(char::is_control),
            "invalid progress message"
        );
        let jobs = self
            .context
            .jobs
            .as_ref()
            .context("progress is unavailable")?;
        // A fast stream can contain thousands of events. Skip intermediate
        // frames without aborting the job or flooding the editor.
        let now = std::time::Instant::now();
        if self.updates >= 256
            || self.last_update.is_some_and(|last| {
                now.duration_since(last) < std::time::Duration::from_millis(100)
            })
        {
            return Ok(());
        }
        self.last_update = Some(now);
        self.updates += 1;
        (jobs.progress)(message);
        Ok(())
    }

    pub fn run_process(
        &mut self,
        program: String,
        args: Vec<String>,
        options: ProcessOptions,
    ) -> Result<ProcessOutput> {
        ensure!(
            self.reader.is_none(),
            "finish the streaming job before running another tool"
        );
        self.check_tool_access()?;
        ensure!(
            options
                .stdin
                .as_ref()
                .is_none_or(|s| s.len() <= MAX_TEXT_BYTES),
            "plugin tool input exceeds 256 KiB"
        );
        let directory = options.directory;
        let modified = self
            .context
            .document
            .as_ref()
            .is_some_and(|doc| doc.modified);
        ensure!(
            !modified || options.stdin.is_some(),
            "save changes before running a plugin tool"
        );
        validate_process(&program, &args)?;
        let output = (self.context.run_process)(program, args, options)?;
        self.tool_directory = (!modified).then_some(directory);
        Ok(output)
    }

    pub fn settings(&self) -> String {
        self.context.settings.as_deref().unwrap_or("{}").to_owned()
    }

    fn workspace_files(
        &self,
    ) -> Result<(
        &std::collections::BTreeMap<String, OpenFileSnapshot>,
        std::path::PathBuf,
    )> {
        ensure!(
            self.is_command() && self.context.workspace_trusted,
            "open files require a command in a trusted workspace"
        );
        let files = &self.command_document()?.0.open_files;
        ensure!(
            files.len() <= MAX_OPEN_FILES,
            "too many open workspace files"
        );
        Ok((files, std::fs::canonicalize(self.workspace_root()?)?))
    }

    pub fn open_files(&self) -> Result<Vec<api::OpenFile>> {
        let (files, root) = self.workspace_files()?;
        let mut bytes = 0;
        files
            .iter()
            .filter(|(path, _)| file_in_workspace(&root, path))
            .map(|(path, file)| {
                bytes += path.len() + file.language.as_deref().map_or(0, str::len);
                ensure!(bytes <= MAX_TEXT_BYTES, "open file list is too large");
                Ok(api::OpenFile {
                    path: path.clone(),
                    language: file.language.clone(),
                    modified: file.modified,
                })
            })
            .collect()
    }

    fn open_file(&self, path: &str) -> Result<&OpenFileSnapshot> {
        let (files, root) = self.workspace_files()?;
        files
            .get(path)
            .filter(|_| file_in_workspace(&root, path))
            .context("expected an open text file in this workspace")
    }

    pub fn search_workspace(&mut self, query: &str) -> Result<api::SearchResults> {
        ensure!(
            !query.is_empty() && query.len() <= 512 && !query.contains(char::is_control),
            "expected one line of search text up to 512 bytes"
        );
        let search = self
            .context
            .jobs
            .as_mut()
            .and_then(|jobs| jobs.search.take())
            .context("workspace search is available once per command")?;
        let (files, _) = self.workspace_files()?;
        search(query, files)
    }

    pub fn open_file_text(&self, path: &str) -> Result<String> {
        bounded_text(self.open_file(path)?.text.slice(..))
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
            self.callback == Callback::Hook(PluginEvent::WorkspaceOpen),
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

    pub fn set_quicklist(&mut self, files: Vec<crate::runtime::ui::FileTarget>) -> Result<()> {
        ensure!(
            self.is_command() && self.context.workspace_trusted,
            "setting the quicklist requires a command in a trusted workspace"
        );
        ensure!(self.output.quicklist.is_none(), "quicklist already set");
        self.output.quicklist = Some(crate::picker::quicklist(&self.workspace_root()?, files)?);
        Ok(())
    }

    pub fn request_prompt(&mut self, request: crate::PromptRequest) -> Result<()> {
        ensure!(self.is_command(), "only commands can open prompts");
        ensure!(
            self.output.prompt.is_none() && self.output.picker.is_none(),
            "a command can open one picker or prompt"
        );
        ensure!(
            !request.label.trim().is_empty()
                && request.label.len() <= MAX_STATUS_BYTES
                && !request.label.contains(char::is_control),
            "invalid prompt label"
        );
        ensure!(
            request
                .value
                .as_ref()
                .is_none_or(|s| s.len() <= MAX_TEXT_BYTES),
            "prompt value too long"
        );
        self.output.prompt = Some(request);
        Ok(())
    }

    pub fn set_preview_text(&mut self, text: String) -> Result<()> {
        ensure!(
            self.callback == Callback::Preview && self.preview_text.is_none(),
            "expected one result from a preview handler"
        );
        ensure!(
            text.len() <= MAX_TEXT_BYTES
                && !text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')),
            "invalid preview text"
        );
        self.preview_text = Some(text);
        Ok(())
    }

    pub fn open_picker_with_options(
        &mut self,
        spec: PickerSpec,
        options: crate::runtime::ui::PickerOptions,
    ) -> Result<()> {
        let callbacks = crate::PickerCallbacks {
            select: options.select,
            actions: options.actions,
        };
        callbacks.validate()?;
        match options.preview {
            Some(mode) => self.open_preview_picker(spec, mode)?,
            None => self.open_picker(spec)?,
        }
        self.output.picker_callbacks = callbacks;
        Ok(())
    }

    pub fn open_preview_picker(
        &mut self,
        mut spec: PickerSpec,
        mode: crate::PreviewMode,
    ) -> Result<()> {
        match &mode {
            crate::PreviewMode::Files => ensure!(
                self.context.workspace_trusted,
                "file previews require a trusted workspace"
            ),
            crate::PreviewMode::Lazy(crate::runtime::ui::PreviewProvider {
                language: None,
                ..
            }) => (),
            crate::PreviewMode::Lazy(crate::runtime::ui::PreviewProvider {
                language: Some(language),
                ..
            })
            | crate::PreviewMode::Syntax(language) => ensure!(
                !language.trim().is_empty()
                    && language.len() <= 128
                    && !language.contains(char::is_control),
                "invalid preview language"
            ),
        }
        spec.preview = true;
        self.check_picker(&spec)?;
        if matches!(mode, crate::PreviewMode::Files)
            && let crate::runtime::ui::PickerSource::Items(choices) = &mut spec.source
        {
            let root = std::fs::canonicalize(self.workspace_root()?)?;
            for choice in choices {
                if choice.item.location.is_none()
                    && let crate::PickerAction::OpenFile(file) = &choice.action
                {
                    choice.item.location = Some(file.clone());
                }
                crate::picker::resolve_preview(&root, &mut choice.item)?;
            }
        }
        self.output.picker = Some(spec);
        self.output.preview_mode = Some(mode);
        Ok(())
    }

    pub fn open_picker(&mut self, spec: PickerSpec) -> Result<()> {
        self.check_picker(&spec)?;
        self.output.picker = Some(spec);
        Ok(())
    }

    fn check_picker(&self, spec: &PickerSpec) -> Result<()> {
        ensure!(
            self.is_command(),
            "a picker can only be opened by a command"
        );
        ensure!(
            self.output.picker.is_none() && self.output.prompt.is_none(),
            "a command can open one picker or prompt"
        );
        validate_spec(spec)
    }

    pub fn finish(self) -> CommandOutput {
        self.output
    }
}

// Check only paths already captured by the editor. Resolve symlinks on the worker.
fn file_in_workspace(root: &std::path::Path, path: &str) -> bool {
    root.join(path)
        .canonicalize()
        .is_ok_and(|resolved| resolved.starts_with(root))
}

fn bounded_text(text: editor_core::RopeSlice<'_>) -> Result<String> {
    ensure!(
        text.len() <= MAX_TEXT_BYTES,
        "text exceeds the plugin byte limit"
    );
    Ok(text.to_string())
}
