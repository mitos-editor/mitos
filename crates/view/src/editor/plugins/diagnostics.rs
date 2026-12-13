//! Replace and clear findings by the command or hook that owns them.

use std::collections::BTreeSet;
use std::sync::Arc;

use diagnostics::{Diagnostic, DiagnosticProvider, Severity};
use plugins::BufferFinding;
use stdx::rope::RopeExt as _;

use crate::{events::DiagnosticsDidChange, DocumentId, Editor};

impl Editor {
    /// Replace this callback's findings in the checked buffer.
    pub(super) fn publish_buffer_plugin_diagnostics(
        &mut self,
        name: &str,
        id: DocumentId,
        findings: Vec<BufferFinding>,
    ) {
        let Some(doc) = self.document_mut(id) else {
            return;
        };
        let provider = DiagnosticProvider::Plugin(Arc::from(name));
        let text = doc.text().slice(..);
        let diagnostics = findings
            .into_iter()
            .map(|finding| {
                new_diagnostic(
                    &provider,
                    text.char_to_line_idx(finding.start),
                    finding.start,
                    finding.end,
                    finding.severity,
                    finding.message.into(),
                )
            })
            .collect::<Vec<_>>();
        doc.replace_diagnostics(diagnostics, &[], Some(&provider));
        self.notify_plugin_diagnostics([id]);
    }

    /// Clear findings for one package, or all plugin findings when no package is given.
    pub(super) fn clear_plugin_diagnostics(&mut self, package: Option<&str>) {
        let mut changed = Vec::new();
        for doc in self.documents_mut() {
            let providers: BTreeSet<_> = doc
                .diagnostics()
                .iter()
                .filter_map(|diagnostic| {
                    let DiagnosticProvider::Plugin(name) = &diagnostic.provider else {
                        return None;
                    };
                    package
                        .is_none_or(|id| {
                            name.split_once('.').is_some_and(|(prefix, _)| prefix == id)
                        })
                        .then(|| diagnostic.provider.clone())
                })
                .collect();
            if !providers.is_empty() {
                changed.push(doc.id());
            }
            for provider in providers {
                doc.replace_diagnostics([], &[], Some(&provider));
            }
        }
        self.notify_plugin_diagnostics(changed);
    }

    pub(super) fn notify_plugin_diagnostics(&mut self, docs: impl IntoIterator<Item = DocumentId>) {
        let events = self.events().clone();
        for doc in docs {
            events
                .dispatch(DiagnosticsDidChange { editor: self, doc })
                .report_to(self.status_sender());
        }
    }
}

/// Build a diagnostic from a zero-based line and character offsets.
/// Equal offsets mark a point.
pub(super) fn new_diagnostic(
    provider: &DiagnosticProvider,
    line: usize,
    start: usize,
    end: usize,
    severity: plugins::Severity,
    message: Box<str>,
) -> Diagnostic {
    let source = match provider {
        DiagnosticProvider::Plugin(name) => Some(name.as_ref().into()),
        _ => None,
    };
    let severity = match severity {
        plugins::Severity::Error => Severity::Error,
        plugins::Severity::Warning => Severity::Warning,
        plugins::Severity::Info => Severity::Info,
        plugins::Severity::Hint => Severity::Hint,
    };
    Diagnostic {
        range: diagnostics::Range { start, end },
        ends_at_word: false,
        starts_at_word: false,
        zero_width: start == end,
        line,
        message,
        severity: Some(severity),
        code: None,
        provider: provider.clone(),
        tags: Vec::new(),
        source,
        data: None,
    }
}
