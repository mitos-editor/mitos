//! Build bounded replies from editor state without reading files or querying servers.

use ::remote::{Buffer, Diagnostic, QuicklistEntry, Response, SelectionRange};
use anyhow::{ensure, Result};
use diagnostics::Severity;
use std::collections::HashMap;
use view::{
    quicklist::{QuicklistPosition, QuicklistTarget},
    Document, Editor,
};

// Bound work on the editor thread before transferring owned data to the transport.
pub(super) const MAX_ITEMS: usize = 16_384;
const MAX_TEXT: usize = 1024 * 1024;

pub(super) fn buffer(doc: &Document, current: bool) -> Buffer {
    Buffer {
        id: doc.id().to_string(),
        path: doc.path().map(ToOwned::to_owned),
        language: doc.language_name().map(ToOwned::to_owned),
        modified: doc.is_modified(),
        version: doc.version(),
        current,
    }
}

pub(super) fn buffers(editor: &Editor) -> Result<Response> {
    ensure!(editor.documents.len() <= MAX_ITEMS, "too many buffers");
    let (_, current) = current_ref!(editor);
    Ok(Response::Buffers(
        editor
            .documents()
            .map(|doc| buffer(doc, doc.id() == current.id()))
            .collect(),
    ))
}

pub(super) fn selection(editor: &Editor, include_text: bool) -> Result<Response> {
    let (view, doc) = current_ref!(editor);
    let selection = doc.selection(view.id);
    ensure!(selection.len() <= MAX_ITEMS, "too many selections");
    let mut ranges = Vec::with_capacity(selection.len());
    let mut bytes = 0;
    for range in selection {
        let text = if include_text {
            let slice = range.slice(doc.text().slice(..));
            bytes += slice.len();
            ensure!(bytes <= MAX_TEXT, "selected text exceeds 1 MiB");
            Some(slice.to_string())
        } else {
            None
        };
        ranges.push(SelectionRange {
            anchor: range.anchor,
            head: range.head,
            text,
        });
    }
    Ok(Response::Selection {
        buffer: buffer(doc, true),
        ranges,
        primary: selection.primary_index(),
    })
}

pub(super) fn diagnostics(editor: &Editor) -> Result<Response> {
    let mut diagnostics = Vec::new();
    let mut bytes = 0;
    for doc in editor.documents() {
        for diagnostic in doc.diagnostics() {
            bytes += diagnostic.message.len()
                + diagnostic.source.as_deref().map_or(0, str::len)
                + doc.path().map_or(0, |p| p.as_os_str().len());
            ensure!(
                bytes <= MAX_TEXT && diagnostics.len() < MAX_ITEMS,
                "too many diagnostics"
            );
            let start = diagnostic.range.start;
            let position = editor_core::coords_at_pos(doc.text().slice(..), start);
            let severity = match diagnostic.severity() {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Info => "info",
                Severity::Hint => "hint",
            };
            diagnostics.push(Diagnostic {
                buffer: doc.id().to_string(),
                path: doc.path().map(ToOwned::to_owned),
                version: doc.version(),
                start,
                end: diagnostic.range.end,
                line: position.row + 1,
                column: position.col + 1,
                severity: severity.to_owned(),
                source: diagnostic.source.as_deref().map(ToOwned::to_owned),
                message: diagnostic.message.to_string(),
            });
        }
    }
    Ok(Response::Diagnostics(diagnostics))
}

pub(super) fn quicklist(editor: &Editor) -> Result<Response> {
    let entries = editor.quicklist.entries();
    ensure!(entries.len() <= MAX_ITEMS, "too many quicklist entries");
    let documents: HashMap<_, _> = editor
        .documents()
        .filter_map(|doc| Some((doc.path()?, doc)))
        .collect();
    let entries = entries
        .iter()
        .map(|entry| {
            let (path, document) = match &entry.target {
                QuicklistTarget::Path(path) => {
                    (Some(path.clone()), documents.get(path.as_path()).copied())
                }
                QuicklistTarget::Document(id) => {
                    let doc = editor.document(*id);
                    (doc.and_then(Document::path).map(ToOwned::to_owned), doc)
                }
            };
            let text = document.map(|doc| doc.text().slice(..));
            let line = entry
                .position
                .line_range(text)
                .map(|(start, _)| start.saturating_add(1));
            let column = match entry.position {
                QuicklistPosition::Point { column, .. } => Some(column.saturating_add(1)),
                _ => None,
            };
            QuicklistEntry {
                path,
                buffer: document.map(|doc| doc.id().to_string()),
                line,
                column,
            }
        })
        .collect();
    Ok(Response::Quicklist {
        revision: editor.quicklist.revision(),
        current: editor.quicklist.current(),
        entries,
    })
}
