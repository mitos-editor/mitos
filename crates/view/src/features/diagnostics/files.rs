//! Saved-file findings use zero-based lines and optional UTF-8 byte columns.
//! Resolve them to character ranges only when a document or preview is loaded.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    time::SystemTime,
};

use ::diagnostics::{Diagnostic, DiagnosticProvider, NumberOrString, Severity};
use editor_core::{line_ending::line_end_char_index, Rope, Uri};
use lsp_client::{lsp, OffsetEncoding};
use stdx::rope::RopeExt as _;

use crate::{Document, DocumentId, Editor};

pub(crate) struct Finding {
    pub line: usize,
    pub column: Option<usize>,
    pub severity: Severity,
    pub message: Box<str>,
}

pub(crate) type FileReports = BTreeMap<DiagnosticProvider, FileReport>;

#[derive(Default)]
pub(crate) struct FileReport(BTreeMap<PathBuf, SavedFile>);

struct SavedFile {
    modified: SystemTime,
    length: u64,
    findings: Vec<Finding>,
}

impl FileReport {
    /// Only stat files named by the report. A change at or after the start
    /// of the check makes it ambiguous which contents the tool examined.
    pub(crate) fn collect(
        started: SystemTime,
        findings: impl Iterator<Item = (PathBuf, Finding)>,
    ) -> Self {
        let mut files = BTreeMap::<PathBuf, SavedFile>::new();
        for (path, finding) in findings {
            if let Some(file) = files.get_mut(&path) {
                file.findings.push(finding);
                continue;
            }
            if let Ok(metadata) = path.symlink_metadata()
                && metadata.is_file()
                && let Ok(modified) = metadata.modified()
                && modified < started
            {
                files.insert(
                    path,
                    SavedFile {
                        modified,
                        length: metadata.len(),
                        findings: vec![finding],
                    },
                );
            }
        }
        Self(files)
    }

    fn for_document(&self, doc: &Document, provider: &DiagnosticProvider) -> Vec<Diagnostic> {
        if doc.is_binary() || doc.is_modified() {
            return Vec::new();
        }
        let Some(path) = doc.path() else {
            return Vec::new();
        };
        let Some(file) = self.0.get(path) else {
            return Vec::new();
        };
        if file.modified != doc.last_saved_time() || !file.is_current(path) {
            return Vec::new();
        }
        file.findings
            .iter()
            .filter_map(|finding| finding.resolve(doc.text(), provider))
            .collect()
    }
}

impl Finding {
    /// A byte column must be on a character boundary. Without a column,
    /// mark the text after indentation.
    fn resolve(&self, text: &Rope, provider: &DiagnosticProvider) -> Option<Diagnostic> {
        let rope = text.slice(..);
        if self.line >= rope.len_lines(stdx::rope::LINE_TYPE) {
            return None;
        }
        let line_start = rope.line_to_char_idx(self.line);
        let end = line_end_char_index(&rope, self.line);
        let (start, end) = if let Some(column) = self.column {
            let byte = rope.char_to_byte_idx(line_start).checked_add(column)?;
            if byte > rope.char_to_byte_idx(end) {
                return None;
            }
            let index = rope.byte_to_char_idx(byte);
            if rope.char_to_byte_idx(index) != byte {
                return None;
            }
            (index, (index + 1).min(end))
        } else {
            let indent = rope
                .slice_chars(line_start..end)
                .chars()
                .take_while(|ch| ch.is_whitespace())
                .count();
            (line_start + indent, end)
        };
        Some(super::new_diagnostic(
            provider,
            self.line,
            start,
            end,
            self.severity,
            self.message.clone(),
        ))
    }
}

/// A workspace diagnostic whose file has no open buffer to supply character offsets.
pub struct UnopenedDiagnostic {
    pub uri: Uri,
    pub range: lsp::Range,
    pub offset_encoding: OffsetEncoding,
    pub provider: DiagnosticProvider,
    pub severity: Option<Severity>,
    pub code: Option<NumberOrString>,
    pub source: Option<Box<str>>,
    pub message: Box<str>,
}

impl Editor {
    /// A loaded file and a picker preview use the same provider projections.
    pub fn diagnostics_for_document<'a>(
        &'a self,
        document: &Document,
    ) -> impl Iterator<Item = Diagnostic> + 'a + use<'a> {
        let saved = self
            .file_reports
            .iter()
            .flat_map(|(provider, report)| report.for_document(document, provider))
            .collect::<Vec<_>>();
        Self::doc_diagnostics(&self.language_servers, &self.diagnostics, document).chain(saved)
    }

    /// Replace the previous report, clearing documents that disappeared from it.
    pub(crate) fn replace_file_diagnostics(
        &mut self,
        provider: DiagnosticProvider,
        report: FileReport,
        versions: &BTreeMap<PathBuf, (DocumentId, i32)>,
    ) {
        let previous = self.file_reports.remove(&provider);
        if previous.is_none() && report.0.is_empty() {
            return;
        }
        let mut changed = Vec::new();
        for doc in self.documents_mut() {
            let Some(path) = doc.path() else { continue };
            let current = versions
                .get(path)
                .is_none_or(|&before| before == (doc.id(), doc.version()));
            let diagnostics = if current {
                report.for_document(doc, &provider)
            } else {
                Vec::new()
            };
            if !diagnostics.is_empty()
                || previous
                    .as_ref()
                    .is_some_and(|old| old.0.contains_key(path))
            {
                doc.replace_diagnostics(diagnostics, &[], Some(&provider));
                changed.push(doc.id());
            }
        }
        if !report.0.is_empty() {
            self.file_reports.insert(provider, report);
        }
        self.notify_diagnostics_changed(changed);
    }

    /// Open documents already carry their own edit-mapped diagnostics.
    fn unopened_entries(&self, check_files: bool) -> impl Iterator<Item = Stored<'_>> {
        let open = std::rc::Rc::new(
            self.documents()
                .filter_map(Document::path)
                .collect::<HashSet<_>>(),
        );
        let open_paths = open.clone();
        let protocol = self
            .diagnostics
            .iter()
            .filter(move |(uri, _)| uri.as_path().is_none_or(|path| !open_paths.contains(path)))
            .flat_map(|(uri, diagnostics)| {
                diagnostics
                    .iter()
                    .map(move |(diagnostic, provider)| Stored::Lsp(uri, diagnostic, provider))
            });
        let saved = self
            .file_reports
            .iter()
            .flat_map(|(provider, report)| {
                report
                    .0
                    .iter()
                    .map(move |(path, file)| (path, file, provider))
            })
            .filter(move |(path, file, _)| {
                !open.contains(path.as_path()) && (!check_files || file.is_current(path))
            })
            .flat_map(|(path, file, provider)| {
                file.findings
                    .iter()
                    .map(move |finding| Stored::Saved(path, finding, provider))
            });
        protocol.chain(saved)
    }

    /// The status line reads cached severities without touching disk or cloning messages.
    pub fn workspace_diagnostic_severities(&self) -> impl Iterator<Item = Option<Severity>> {
        let open = self
            .documents()
            .flat_map(|doc| doc.diagnostics().iter().map(|diag| diag.severity));
        open.chain(self.unopened_entries(false).map(|entry| match entry {
            Stored::Lsp(_, diagnostic, _) => super::protocol::diagnostic_severity(diagnostic),
            Stored::Saved(_, finding, _) => Some(finding.severity),
        }))
    }

    pub fn unopened_diagnostics(&self) -> impl Iterator<Item = UnopenedDiagnostic> {
        self.unopened_entries(true).filter_map(|entry| match entry {
            Stored::Lsp(uri, diagnostic, provider) => {
                self.unopened_lsp_diagnostic(uri, diagnostic, provider)
            }
            Stored::Saved(path, finding, provider) => {
                let pos = lsp::Position::new(
                    finding.line as u32,
                    finding.column.unwrap_or_default() as u32,
                );
                Some(UnopenedDiagnostic {
                    uri: Uri::from(path),
                    range: lsp::Range::new(pos, pos),
                    offset_encoding: OffsetEncoding::Utf8,
                    severity: Some(finding.severity),
                    code: None,
                    source: super::source(provider),
                    message: finding.message.clone(),
                    provider: provider.clone(),
                })
            }
        })
    }
}

enum Stored<'a> {
    Lsp(&'a Uri, &'a lsp::Diagnostic, &'a DiagnosticProvider),
    Saved(&'a Path, &'a Finding, &'a DiagnosticProvider),
}

/// A successful save supersedes any reports for the previous file contents.
pub(crate) fn register_hooks(events: &event::EventHub) {
    use crate::events::DocumentDidSave;
    event::register_hook!(events => move |event: &mut DocumentDidSave<'_>| {
        for report in event.editor.file_reports.values_mut() {
            report.0.remove(&event.write.path);
        }
        Ok(())
    });
}

impl SavedFile {
    fn is_current(&self, path: &Path) -> bool {
        path.symlink_metadata().is_ok_and(|metadata| {
            metadata.is_file()
                && metadata.len() == self.length
                && metadata.modified().ok() == Some(self.modified)
        })
    }
}
