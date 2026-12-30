use crate::{document::Mode, Document, DocumentId, Editor, ViewId};
use editor_config::Config;
use editor_core::{ChangeSet, Rope};
use event::events;
use lsp_client::LanguageServerId;

events! {
    // Required session invalidation has finished; observers see the final mode.
    InputApplied<'a> { editor: &'a mut Editor, kind: crate::editor::InputKind }
    ModeDidChange<'a> { editor: &'a mut Editor, old: Mode, new: Mode }
    // The quit command has been accepted and the views are still available.
    EditorWillExit<'a> { editor: &'a Editor }
    DocumentDidOpen<'a> {
        editor: &'a mut Editor,
        doc: DocumentId
    }
    // Language settings, protocol synchronization, and diagnostic refresh are installed.
    DocumentLanguageDidChange<'a> { editor: &'a mut Editor, doc: DocumentId }
    // Text, mapped anchors, and the transaction's selection are consistent. Protocol
    // synchronization is queued before observers can request derived feature results.
    DocumentDidChange<'a> {
        doc: &'a mut Document,
        // Document-only edits have no originating view, even when the document is visible.
        view: Option<ViewId>,
        old_text: &'a Rope,
        changes: &'a ChangeSet
    }
    DocumentDidClose<'a> {
        editor: &'a mut Editor,
        doc: Document
    }
    // The editor has applied the successful save to its document state.
    DocumentDidSave<'a> { editor: &'a mut Editor, write: &'a crate::document::DocumentSavedEvent }
    // Selection invariants and snippet validity have already been checked.
    SelectionDidChange<'a> { doc: &'a mut Document, view: ViewId }
    DiagnosticsDidChange<'a> { editor: &'a mut Editor, doc: DocumentId }
    // called **after** a document loses focus (but not when its closed)
    DocumentFocusLost<'a> { editor: &'a mut Editor, doc: DocumentId, view: ViewId }

    // Configuration and document-open synchronization are queued before dispatch.
    LanguageServerInitialized<'a> {
        editor: &'a mut Editor,
        server_id: LanguageServerId
    }
    // Diagnostics are cleared, but the server is still registered during dispatch.
    LanguageServerExited<'a> {
        editor: &'a mut Editor,
        server_id: LanguageServerId
    }

    // NOTE: this event is simple for now and is expected to change as the config system evolves.
    // Ideally it would say what changed.
    ConfigDidChange<'a> {
        editor: &'a mut Editor,
        old: &'a Config,
        new: &'a Config
    }
}
