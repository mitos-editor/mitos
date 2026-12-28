//! Publish text returned by a successful plugin command through the normal editor.
use crate::{editor::Action, Document, Editor};
use editor_core::{Rope, Selection, Transaction};
use std::{path::PathBuf, sync::Arc};

/// Lives only as long as the pathless document. Never store a second copy of its text.
pub(crate) struct PluginDocument {
    pub workspace: PathBuf,
    pub title: String,
    pub read_only: bool,
    pub(super) package: String,
    pub(super) kind: Option<String>,
    key: Option<String>,
    pub(super) data: Option<Arc<str>>,
}

impl PluginDocument {
    fn matches(&self, other: &Self) -> bool {
        self.key.is_some()
            && self.key == other.key
            && self.kind == other.kind
            && self.package == other.package
            && self.workspace == other.workspace
    }
}

impl Document {
    pub(super) fn append_plugin_stream(&mut self, text: String) -> anyhow::Result<()> {
        let end = self.text().len_chars();
        let update =
            Transaction::change(self.text(), std::iter::once((end, end, Some(text.into()))));
        self.replace_readonly_content(update.changes(), false)?;
        Ok(())
    }
}

impl Editor {
    pub(super) fn open_plugin_stream(
        &mut self,
        package: &str,
        workspace: PathBuf,
        spec: plugins::DocumentSpec,
    ) -> anyhow::Result<crate::DocumentId> {
        anyhow::ensure!(
            spec.read_only && spec.key.is_none(),
            "expected a fresh read-only log"
        );
        let origin = self.tree.focus();
        let log =
            self.present_plugin_document(package, workspace, spec, Action::HorizontalSplit)?;
        self.focus(origin);
        Ok(log)
    }

    pub(super) fn open_plugin_document(
        &mut self,
        package: &str,
        workspace: PathBuf,
        spec: plugins::DocumentSpec,
    ) -> anyhow::Result<()> {
        self.present_plugin_document(package, workspace, spec, Action::Replace)?;
        Ok(())
    }

    fn present_plugin_document(
        &mut self,
        package: &str,
        workspace: PathBuf,
        spec: plugins::DocumentSpec,
        action: Action,
    ) -> anyhow::Result<crate::DocumentId> {
        let identity = PluginDocument {
            workspace,
            title: spec.title,
            package: package.into(),
            key: spec.key,
            kind: spec.kind,
            read_only: spec.read_only,
            data: spec.data.map(Into::into),
        };
        let existing = self
            .documents()
            .find(|doc| {
                doc.plugin_document()
                    .is_some_and(|doc| doc.matches(&identity))
            })
            .map(Document::id);
        let loader = self.syn_loader.load_full();
        let language = spec
            .language
            .as_deref()
            .and_then(|name| loader.language_for_name(name))
            .map(|language| loader.language(language).config().clone());

        if let Some(id) = existing {
            let doc = self.document_mut(id).unwrap();
            anyhow::ensure!(
                doc.is_content_readonly() == spec.read_only,
                "cannot change an open plugin document between editable and read-only"
            );
            // A draft's text, undo history and destination all belong to the user now.
            if spec.read_only {
                let update = Transaction::change(
                    doc.text(),
                    std::iter::once((0, doc.text().len_chars(), Some(spec.text.into()))),
                );
                doc.replace_readonly_content(update.changes(), true)?;
                doc.set_plugin_document(identity);
                doc.language = language;
                doc.initialize_syntax(loader);
            }
            if crate::current_ref!(self).1.id() != id {
                self.switch(id, Action::Replace);
            }
            return Ok(id);
        }

        let initial = if spec.read_only {
            Rope::from(spec.text.as_str())
        } else {
            Rope::default()
        };
        let mut doc = Document::from(initial, None, self.config.clone(), loader);
        doc.set_plugin_document(identity);
        doc.language = language;
        let id = self.new_file_from_document(action, doc);
        if !spec.read_only && !spec.text.is_empty() {
            // Like stdin, the initial insertion is undoable and counts as unsaved work.
            let (view, doc) = crate::current!(self);
            let transaction =
                Transaction::insert(doc.text(), doc.selection(view.id), spec.text.into())
                    .with_selection(Selection::point(0));
            crate::editing::apply(doc, &transaction, view.id)?;
            doc.commit_changes();
            view.sync_changes(doc);
        }
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn logs_keep_focus_and_never_steal_a_draft_key() -> anyhow::Result<()> {
        let (mut editor, root) = crate::editor::tests::editor("#[a|]#");
        editor.open_plugin_document("demo", root.path().into(), draft("42", "Draft"))?;
        let original = editor.tree.focus();
        let id = crate::current_ref!(editor).1.id();
        let mut output = draft("42", "start\n");
        output.read_only = true;
        assert!(editor
            .open_plugin_stream("demo", root.path().into(), output.clone())
            .is_err());
        output.key = None;
        let log = editor.open_plugin_stream("demo", root.path().into(), output)?;
        assert_eq!(editor.tree.focus(), original);
        let doc = editor.document_mut(log).unwrap();
        doc.append_plugin_stream("✓".into())?;
        assert_eq!(doc.text(), "start\n✓");
        assert!(doc.is_readonly() && !doc.is_modified());
        assert!(editor.close_document(log, false).is_ok());
        assert!(editor.document_mut(log).is_none());
        assert_eq!(editor.document(id).unwrap().text(), "Draft");
        Ok(())
    }

    fn draft(number: &str, body: &str) -> plugins::DocumentSpec {
        plugins::DocumentSpec {
            kind: Some("pr-description".into()),
            key: Some(number.into()),
            data: Some(number.into()),
            text: body.into(),
            title: format!("PR {number}"),
            language: Some("markdown".into()),
            read_only: false,
        }
    }

    #[tokio::test]
    async fn reopening_a_draft_keeps_its_text_and_destination() -> anyhow::Result<()> {
        let (mut editor, root) = crate::editor::tests::editor("#[a|]#");
        let root = root.path();
        editor.open_plugin_document("demo", root.into(), draft("42", "original"))?;
        let first = crate::current_ref!(editor).1.id();
        editor.open_plugin_document("demo", root.into(), draft("43", "second"))?;
        let second = crate::current_ref!(editor).1.id();
        assert_ne!(first, second);
        let mut replacement = draft("42", "new body");
        replacement.data = Some("99".into());
        editor.open_plugin_document("demo", root.into(), replacement)?;
        let doc = crate::current_ref!(editor).1;
        assert_eq!(doc.id(), first);
        assert_eq!(doc.text(), "original");
        assert_eq!(doc.plugin_document().unwrap().data.as_deref(), Some("42"));
        let mut output = draft("42", "cannot overwrite");
        output.read_only = true;
        assert!(editor
            .open_plugin_document("demo", root.into(), output)
            .is_err());
        assert_eq!(editor.document(first).unwrap().text(), "original");
        assert_eq!(editor.document(second).unwrap().text(), "second");
        Ok(())
    }

    #[tokio::test]
    async fn only_read_only_results_with_matching_identity_refresh() -> anyhow::Result<()> {
        let (mut editor, root) = crate::editor::tests::editor("#[a|]#");
        let root = root.path();
        let output = |text| plugins::DocumentSpec {
            read_only: true,
            ..draft("42", text)
        };
        editor.open_plugin_document("demo", root.into(), output("original"))?;
        let first = crate::current_ref!(editor).1.id();
        editor.open_plugin_document("other", root.into(), output("other owner"))?;
        assert_ne!(first, crate::current_ref!(editor).1.id());
        editor.open_plugin_document("demo", root.join("other"), output("other workspace"))?;
        assert_ne!(first, crate::current_ref!(editor).1.id());
        editor.open_plugin_document(
            "demo",
            root.into(),
            plugins::DocumentSpec {
                kind: Some("checks".into()),
                ..output("other kind")
            },
        )?;
        assert_ne!(first, crate::current_ref!(editor).1.id());
        editor.open_plugin_document("demo", root.into(), output("updated"))?;
        let doc = crate::current_ref!(editor).1;
        assert_eq!(doc.id(), first);
        assert!(doc.is_readonly() && !doc.is_modified());
        assert_eq!(doc.text(), "updated");
        assert!(editor.close_document(first, false).is_ok());
        editor.open_plugin_document("demo", root.into(), output("again"))?;
        assert_ne!(crate::current_ref!(editor).1.id(), first);
        Ok(())
    }

    #[tokio::test]
    async fn scratch_is_an_editable_unsaved_copy() -> anyhow::Result<()> {
        let (mut editor, dir) = crate::editor::tests::editor("#[o|]#riginal");
        let original = crate::current_ref!(editor).1.id();
        editor.open_plugin_document(
            "demo",
            dir.path().into(),
            plugins::DocumentSpec {
                kind: None,
                key: None,
                data: None,
                read_only: false,
                title: "draft.md".into(),
                text: "Draft π".into(),
                language: Some("markdown".into()),
            },
        )?;
        let (_, doc) = crate::current_ref!(editor);
        assert_eq!(doc.display_name(), "draft.md");
        assert!(doc.path().is_none() && doc.is_modified() && !doc.is_readonly());
        assert_eq!(doc.text(), "Draft π");
        assert_eq!(doc.workspace_root(), dir.path());
        let id = doc.id();
        assert!(editor.close_document(id, false).is_err());
        let doc = editor.document_mut(id).unwrap();
        assert!(doc.undo());
        assert!(!doc.is_modified());
        assert!(doc.redo());
        assert_eq!(doc.text(), "Draft π");
        editor.set_doc_path(id, &dir.path().join("notes.md"));
        let doc = editor.document(id).unwrap();
        assert!(doc.plugin_document().is_none());
        assert_eq!(doc.path().unwrap().file_name().unwrap(), "notes.md");
        assert_eq!(editor.document(original).unwrap().text(), "original");
        Ok(())
    }
}
