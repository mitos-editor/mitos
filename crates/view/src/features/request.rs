//! Refresh and snapshot validation shared by document features.

use editor_core::{Selection, Uri};
use lsp_client::LanguageServerId;

use crate::{
    callbacks::EditorCallbackSender,
    events::{
        DocumentDidChange, DocumentDidOpen, DocumentLanguageDidChange, LanguageServerExited,
        LanguageServerInitialized,
    },
    handlers::{DocumentHooks, RefreshQueues},
    Document, DocumentId, Editor, View, ViewId,
};

/// Refresh document caches when the set of language servers can change.
pub(crate) fn register_document_refresh(
    events: &event::EventHub,
    request: fn(&mut Editor, DocumentId, Option<LanguageServerId>),
    clear: fn(&mut Document),
) {
    let refresh_all = move |editor: &mut Editor, exited_server| {
        let ids: Vec<_> = editor.documents().map(Document::id).collect();
        for id in ids {
            request(editor, id, exited_server);
        }
    };

    event::register_hook!(events => move |event: &mut DocumentLanguageDidChange<'_>| {
        request(event.editor, event.doc, None);
        Ok(())
    });
    event::register_hook!(events => move |event: &mut DocumentDidOpen<'_>| {
        request(event.editor, event.doc, None);
        Ok(())
    });
    event::register_hook!(events => move |event: &mut LanguageServerInitialized<'_>| {
        refresh_all(event.editor, None);
        Ok(())
    });
    event::register_hook!(events => move |event: &mut LanguageServerExited<'_>| {
        for doc in event.editor.lsp_documents_mut(event.server_id) {
            clear(doc);
        }
        // The exiting server is still in the registry while its hooks run.
        refresh_all(event.editor, Some(event.server_id));
        Ok(())
    });
}

/// Cancel stale responses immediately. Each feature debounces further edits separately.
pub(crate) fn register_edit_refresh(
    events: &event::EventHub,
    hooks: DocumentHooks,
    request: fn(&mut Document) -> &mut event::TaskController,
    queue: fn(&RefreshQueues) -> &tokio::sync::mpsc::Sender<DocumentId>,
) {
    event::register_hook!(events => move |event: &mut DocumentDidChange<'_>| {
        request(event.doc).cancel();
        if !event.doc.is_content_readonly() {
            hooks.with_services(|services| {
                event::send_blocking(queue(&services.document_refresh), event.doc.id());
            });
        }
        Ok(())
    });
}

/// Snapshot identity retained until a queued document-feature response is applied.
/// Cancellation while waiting on the server alone does not protect queued callbacks.
pub(crate) struct DocumentRequest {
    pub(crate) cancel: event::TaskHandle,
    doc: DocumentId,
    buffer: buffer::Snapshot,
    uri: Option<Uri>,
    servers: Vec<LanguageServerId>,
}

impl DocumentRequest {
    pub(crate) fn new(
        doc: &Document,
        cancel: event::TaskHandle,
        servers: Vec<LanguageServerId>,
    ) -> Self {
        Self {
            cancel,
            doc: doc.id(),
            buffer: doc.snapshot(),
            uri: doc.uri(),
            servers,
        }
    }

    /// Publish one combined response, validating the snapshot when the editor
    /// runs the callback since more changes may arrive while it is queued.
    pub(crate) fn collect_and_publish<T: Send + 'static>(
        self,
        callbacks: EditorCallbackSender,
        responses: impl futures_util::Stream<Item = anyhow::Result<Vec<T>>> + Unpin + Send + 'static,
        feature: &'static str,
        publish: fn(&mut Editor, DocumentId, Vec<T>),
    ) {
        tokio::spawn(async move {
            let Some(items) = collect_responses(responses, &self.cancel, feature).await else {
                return;
            };
            callbacks
                .send(move |editor| {
                    if self.is_current(editor) {
                        publish(editor, self.doc, items);
                    }
                })
                .await;
        });
    }

    pub(crate) fn is_current(&self, editor: &Editor) -> bool {
        self.get(editor).is_some()
    }

    pub(crate) fn get<'a>(&self, editor: &'a Editor) -> Option<&'a Document> {
        if self.cancel.is_canceled() {
            return None;
        }
        let doc = editor.document(self.doc)?;
        (self.buffer.is_current(&doc.buffer)
            && doc.uri() == self.uri
            && self.servers.iter().all(|&id| {
                editor.language_server_by_id(id).is_some() && doc.supports_language_server(id)
            }))
        .then_some(doc)
    }
}

/// A document snapshot bound to one view, including views that are not focused.
pub(crate) struct ViewRequest {
    document: DocumentRequest,
    view: ViewId,
}

impl ViewRequest {
    pub(crate) fn new(
        doc: &Document,
        view: ViewId,
        cancel: event::TaskHandle,
        servers: Vec<LanguageServerId>,
    ) -> Self {
        Self {
            document: DocumentRequest::new(doc, cancel, servers),
            view,
        }
    }

    pub(crate) fn document_id(&self) -> DocumentId {
        self.document.doc
    }

    pub(crate) fn view_id(&self) -> ViewId {
        self.view
    }

    pub(crate) fn cancel_handle(&self) -> &event::TaskHandle {
        &self.document.cancel
    }

    /// Return the bound view and document while the snapshot is current.
    /// Focus, mode, and feature-specific configuration remain the caller's policy.
    pub(crate) fn get<'a>(&self, editor: &'a Editor) -> Option<(&'a View, &'a Document)> {
        let doc = self.document.get(editor)?;
        let view = editor.tree.try_get(self.view)?;
        (view.doc == doc.id()).then_some((view, doc))
    }
}

/// A view-bound snapshot that also requires the original selection.
/// Completion sessions that map edits through savepoints have a different lifetime.
pub(crate) struct SelectionRequest {
    target: ViewRequest,
    selection: Selection,
}

impl SelectionRequest {
    pub(crate) fn new(
        doc: &Document,
        view: ViewId,
        cancel: event::TaskHandle,
        servers: Vec<LanguageServerId>,
    ) -> Self {
        Self {
            target: ViewRequest::new(doc, view, cancel, servers),
            selection: doc.selection(view).clone(),
        }
    }

    pub(crate) fn document_id(&self) -> DocumentId {
        self.target.document_id()
    }

    pub(crate) fn view_id(&self) -> ViewId {
        self.target.view_id()
    }

    pub(crate) fn cancel_handle(&self) -> &event::TaskHandle {
        self.target.cancel_handle()
    }

    pub(crate) fn get<'a>(&self, editor: &'a Editor) -> Option<(&'a View, &'a Document)> {
        let (view, doc) = self.target.get(editor)?;
        (doc.try_selection(view.id) == Some(&self.selection)).then_some((view, doc))
    }
}

/// A submitted command may resume only on the same focused view and selection.
/// Rebinding a view invalidates the command even if the user switches back.
pub struct CommandTarget {
    request: SelectionRequest,
    binding: u64,
    owner: crate::callbacks::EditorCallbackSender,
}

impl CommandTarget {
    pub fn capture(editor: &Editor, cancel: event::TaskHandle) -> Self {
        let (view, doc) = current_ref!(editor);
        Self {
            request: SelectionRequest::new(doc, view.id, cancel, Vec::new()),
            binding: view.binding_revision(),
            owner: editor.callback_sender().clone(),
        }
    }

    pub fn document_id(&self) -> DocumentId {
        self.request.document_id()
    }

    pub fn is_current(&self, editor: &Editor) -> bool {
        self.owner.same_destination(editor.callback_sender())
            && self.request.get(editor).is_some_and(|(view, _)| {
                view.binding_revision() == self.binding && editor.tree.focus() == view.id
            })
    }
}

/// Gather successful provider results, abandoning all publication when canceled.
pub(crate) async fn collect_responses<T, E: std::fmt::Display>(
    mut responses: impl futures_util::Stream<Item = Result<Vec<T>, E>> + Unpin,
    cancel: &event::TaskHandle,
    feature: &str,
) -> Option<Vec<T>> {
    use futures_util::StreamExt;
    let mut items = Vec::new();
    while let Some(response) = event::cancelable_future(responses.next(), cancel).await? {
        match response {
            Ok(response) => items.extend(response),
            Err(error) => log::error!("{feature} request failed: {error}"),
        }
    }
    Some(items)
}
