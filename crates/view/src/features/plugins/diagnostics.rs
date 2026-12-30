//! Replace and clear findings by command, hook or shared plugin group.

use std::sync::Arc;
use std::{collections::BTreeSet, path::Path, time::SystemTime};

use super::tool::ToolTarget;
use diagnostics::{DiagnosticProvider, Severity};
use plugins::{BufferFinding, DiagnosticUpdate};
use stdx::rope::RopeExt as _;

use crate::{
    features::diagnostics::{new_diagnostic, FileReport, Finding},
    DocumentId, Editor,
};

impl Editor {
    pub(super) fn publish_plugin_diagnostics(
        &mut self,
        target: &ToolTarget,
        document: Option<DocumentId>,
        group: Option<u8>,
        update: DiagnosticUpdate,
        files: FileReport,
    ) {
        let name = match (group, target.name.split_once('.')) {
            // The extra separator keeps group keys distinct from command and hook names.
            (Some(group), Some((package, _))) => {
                Arc::from(format!("{package}.diagnostics.{group}"))
            }
            _ => Arc::from(target.name.as_str()),
        };
        let provider = DiagnosticProvider::Plugin(name);
        let findings = match update {
            DiagnosticUpdate::Clear => Vec::new(),
            DiagnosticUpdate::Buffer(findings) if document.is_some() => findings,
            DiagnosticUpdate::Files { .. } if target.is_trusted() => {
                if let Some(id) = document {
                    self.replace_buffer_findings(&provider, id, Vec::new());
                }
                self.replace_file_diagnostics(provider, files, &target.documents);
                return;
            }
            _ => return,
        };
        self.replace_file_diagnostics(provider.clone(), FileReport::default(), &target.documents);
        if let Some(id) = document {
            self.replace_buffer_findings(&provider, id, findings);
        }
    }

    fn replace_buffer_findings(
        &mut self,
        provider: &DiagnosticProvider,
        id: DocumentId,
        findings: Vec<BufferFinding>,
    ) {
        let Some(doc) = self.document_mut(id) else {
            return;
        };
        let text = doc.text().slice(..);
        let diagnostics = findings
            .into_iter()
            .map(|finding| {
                new_diagnostic(
                    provider,
                    text.char_to_line_idx(finding.start),
                    finding.start,
                    finding.end,
                    severity(finding.severity),
                    finding.message.into(),
                )
            })
            .collect::<Vec<_>>();
        doc.replace_diagnostics(diagnostics, &[], Some(provider));
        self.notify_diagnostics_changed([id]);
    }

    /// Clear findings for one package, or all plugin findings when no package is given.
    pub(super) fn clear_plugin_diagnostics(&mut self, package: Option<&str>) {
        let belongs = |provider: &DiagnosticProvider| {
            matches!(provider, DiagnosticProvider::Plugin(name) if package.is_none_or(|id| {
                plugins::belongs_to_package(name, id)
            }))
        };
        self.file_reports.retain(|provider, _| !belongs(provider));
        let mut changed = Vec::new();
        for doc in self.documents_mut() {
            let providers: BTreeSet<_> = doc
                .diagnostics()
                .iter()
                .filter(|diagnostic| belongs(&diagnostic.provider))
                .map(|diagnostic| diagnostic.provider.clone())
                .collect();
            if !providers.is_empty() {
                changed.push(doc.id());
            }
            for provider in providers {
                doc.replace_diagnostics([], &[], Some(&provider));
            }
        }
        self.notify_diagnostics_changed(changed);
    }
}

fn severity(severity: plugins::Severity) -> Severity {
    match severity {
        plugins::Severity::Error => Severity::Error,
        plugins::Severity::Warning => Severity::Warning,
        plugins::Severity::Info => Severity::Info,
        plugins::Severity::Hint => Severity::Hint,
    }
}

/// Accept only direct children of the tool directory, including ./name.
pub(super) fn file_report(
    directory: Option<&Path>,
    started: SystemTime,
    findings: &[plugins::FileFinding],
) -> FileReport {
    FileReport::collect(
        started,
        findings.iter().filter_map(|finding| {
            let directory = directory?;
            let relative = Path::new(&finding.file);
            let path = directory.join(relative);
            if relative.is_absolute() || path.parent()? != directory {
                return None;
            }
            Some((
                path,
                Finding {
                    line: finding.line - 1,
                    column: finding.byte_column.map(|column| column - 1),
                    severity: severity(finding.severity),
                    message: finding.message.as_str().into(),
                },
            ))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{tests::editor, Action};
    use std::{fs, time::Duration};

    fn finding(file: &str, byte_column: Option<usize>) -> plugins::FileFinding {
        plugins::FileFinding {
            file: file.into(),
            line: 1,
            byte_column,
            severity: plugins::Severity::Warning,
            message: "tool finding".into(),
        }
    }

    #[tokio::test]
    async fn diagnostic_groups_are_shared_only_within_one_plugin() {
        let (mut editor, _root) = editor("#[|a]#bc\n");
        let id = crate::doc!(editor).id();
        let mut publish = |command: &str, update| {
            let target = editor.prepare_plugin_tool_target(command.into(), Some(id));
            editor.publish_plugin_diagnostics(
                &target,
                Some(id),
                Some(0),
                update,
                FileReport::default(),
            );
        };
        for command in ["go.test", "other.test"] {
            publish(
                command,
                DiagnosticUpdate::Buffer(vec![BufferFinding {
                    start: 0,
                    end: 1,
                    severity: plugins::Severity::Warning,
                    message: command.into(),
                }]),
            );
        }
        publish("go.retry", DiagnosticUpdate::Clear);
        let diagnostics = editor.document(id).unwrap().diagnostics();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].message.as_ref(), "other.test");
    }

    #[tokio::test]
    async fn saved_findings_follow_files_through_open_edit_and_close() -> anyhow::Result<()> {
        let (mut editor, root) = editor("#[|a]#bc\n");
        let dir = stdx::path::canonicalize(root.path());
        let path = dir.join("sample");
        fs::write(&path, "  界x\n")?;
        let started = path.metadata()?.modified()? + Duration::from_secs(1);
        let findings = [
            finding("./sample", Some(6)),
            finding("sample", None),
            finding("../sample", None),
            finding(path.to_str().unwrap(), None),
        ];
        let report = file_report(Some(&dir), started, &findings);
        let provider = DiagnosticProvider::Plugin("demo.check".into());
        editor.replace_file_diagnostics(provider.clone(), report, &Default::default());
        let unopened: Vec<_> = editor.unopened_diagnostics().collect();
        assert_eq!(editor.workspace_diagnostic_severities().count(), 2);
        assert_eq!(unopened.len(), 2);
        assert_eq!(unopened[0].range.start.character, 5);
        assert_eq!(unopened[0].source.as_deref(), Some("demo.check"));

        let id = editor.open(&path, Action::Replace)?;
        assert!(editor.unopened_diagnostics().next().is_none());
        let doc = editor.document(id).unwrap();
        assert_eq!(editor.workspace_diagnostic_severities().count(), 2);
        let diagnostics = doc.diagnostics();
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(
            diagnostics[0].range,
            diagnostics::Range { start: 2, end: 4 }
        );
        assert_eq!(
            diagnostics[1].range,
            diagnostics::Range { start: 3, end: 4 }
        );
        assert_eq!(editor.diagnostics_for_document(doc).count(), 2);

        editor.insert_char('x')?;
        assert!(editor.document(id).unwrap().diagnostics().is_empty());
        assert!(editor.close_document(id, true).is_ok());
        assert_eq!(editor.unopened_diagnostics().count(), 2);
        fs::write(&path, "changed on disk\n")?;
        assert!(editor.unopened_diagnostics().next().is_none());
        let id = editor.open(&path, Action::Replace)?;
        assert!(editor.document(id).unwrap().diagnostics().is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn reject_changed_files_and_invalid_byte_columns_and_clear_by_package(
    ) -> anyhow::Result<()> {
        let (mut editor, root) = editor("#[|a]#bc\n");
        let dir = stdx::path::canonicalize(root.path());
        let path = dir.join("sample");
        fs::write(&path, "界\n")?;
        let modified = path.metadata()?.modified()?;
        let provider = DiagnosticProvider::Plugin("demo.check".into());
        let findings = [finding("sample", Some(2)), finding("sample", Some(4))];
        let report = file_report(Some(&dir), modified, &findings);
        editor.replace_file_diagnostics(provider.clone(), report, &Default::default());
        assert!(editor.unopened_diagnostics().next().is_none());

        let id = editor.open(&path, Action::Replace)?;
        let started = modified + Duration::from_secs(1);
        let report = file_report(Some(&dir), started, &findings);
        editor.replace_file_diagnostics(provider.clone(), report, &Default::default());
        editor.clear_plugin_diagnostics(Some("other"));
        let diagnostics = editor.document(id).unwrap().diagnostics();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(
            diagnostics[0].range,
            diagnostics::Range { start: 1, end: 1 }
        );
        editor.clear_plugin_diagnostics(Some("demo"));
        assert!(editor.document(id).unwrap().diagnostics().is_empty());
        assert!(editor.file_reports.is_empty());

        let report = file_report(Some(&dir), started, &findings);
        let old = [(path, (id, editor.document(id).unwrap().version() - 1))].into();
        editor.replace_file_diagnostics(provider, report, &old);
        assert!(editor.document(id).unwrap().diagnostics().is_empty());
        Ok(())
    }
}
