//! Publish text returned by a successful plugin command through the normal editor.
use crate::{editor::Action, Document, Editor};
use editor_core::{Rope, Selection, Transaction};

/// Pathless documents keep the workspace that opened them, even across directory changes.
pub(crate) struct PluginDocument {
    pub workspace: std::path::PathBuf,
    pub title: String,
}

impl Editor {
    pub(super) fn open_plugin_document(
        &mut self,
        workspace: std::path::PathBuf,
        content: plugins::DocumentSpec,
    ) -> anyhow::Result<()> {
        let loader = self.syn_loader.load_full();
        let mut doc = Document::from(Rope::default(), None, self.config.clone(), loader.clone());
        doc.set_plugin_document(PluginDocument {
            workspace,
            title: content.title,
        });
        doc.language = content
            .language
            .as_deref()
            .and_then(|name| loader.language_for_name(name))
            .map(|language| loader.language(language).config().clone());
        self.new_file_from_document(Action::Replace, doc);
        if !content.text.is_empty() {
            // Like stdin, the initial insertion is undoable and counts as unsaved work.
            let (view, doc) = crate::current!(self);
            let transaction =
                Transaction::insert(doc.text(), doc.selection(view.id), content.text.into())
                    .with_selection(Selection::point(0));
            crate::editing::apply(doc, &transaction, view.id)?;
            doc.commit_changes();
            view.sync_changes(doc);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn scratch_is_an_editable_unsaved_copy() -> anyhow::Result<()> {
        let (mut editor, dir) = crate::editor::tests::editor("#[o|]#riginal");
        let original = crate::current_ref!(editor).1.id();
        editor.open_plugin_document(
            dir.path().into(),
            plugins::DocumentSpec {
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
