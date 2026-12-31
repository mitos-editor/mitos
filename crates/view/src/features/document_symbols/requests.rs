//! Shared coordination for LSP document symbols results.

use std::time::Duration;

use event::{cancelable_future, register_hook};
use language_config::LanguageServerFeature;
use lsp_client::lsp::DocumentSymbolResponse;

use crate::{
    callbacks::EditorCallbackSender,
    events::{
        ConfigDidChange, DocumentDidChange, DocumentDidOpen, DocumentLanguageDidChange,
        LanguageServerExited, LanguageServerInitialized, SelectionDidChange,
    },
    features::{debounce::debounce, request::DocumentRequest},
    DocumentId, Editor,
};

/// Completion destination for this editor's symbols requests.
#[derive(Clone)]
pub struct DocumentSymbolsHandler {
    callbacks: EditorCallbackSender,
    edits: tokio::sync::mpsc::Sender<DocumentId>,
}

impl DocumentSymbolsHandler {
    pub fn new(callbacks: EditorCallbackSender) -> Self {
        let edits = debounce(
            callbacks.clone(),
            Duration::from_millis(150),
            request_document_symbols,
        );
        Self { callbacks, edits }
    }
}

fn request_document_symbols(editor: &mut Editor, doc_id: DocumentId) {
    if !editor.config().lsp.enable {
        return;
    }
    let callbacks = editor.handlers.document_symbols.callbacks.clone();
    let Some(doc) = editor.document_mut(doc_id) else {
        return;
    };
    if !doc.breadcrumb_symbols_enabled() {
        return;
    }

    let Some(language_server) = doc
        // Get the first LSP Server that supports `DocumentSymbols`.
        .language_servers_with_feature(LanguageServerFeature::DocumentSymbols)
        .next()
    else {
        return;
    };

    let server_id = language_server.id();
    let offset_encoding = language_server.offset_encoding();
    let Some(future) = language_server.document_symbols(doc.identifier()) else {
        return;
    };
    let cancel = doc.document_symbols.request.restart();

    let request = DocumentRequest::new(doc, cancel, vec![server_id]);

    tokio::spawn(async move {
        let Some(Ok(response)) = cancelable_future(future, &request.cancel).await else {
            return;
        };

        callbacks
            .send(move |editor| {
                if !request.is_current(editor) {
                    return;
                }
                if let Some(doc) = editor.document_mut(doc_id) {
                    match response {
                        Some(DocumentSymbolResponse::Nested(symbols)) if !symbols.is_empty() => {
                            doc.set_document_symbols(symbols, offset_encoding);
                        }
                        // Flat symbols carry no reliable scope hierarchy.
                        _ => doc.use_syntax_breadcrumbs(),
                    }
                }
            })
            .await;
    });
}

pub(crate) fn register_hooks(events: &event::EventHub, hooks: crate::handlers::DocumentHooks) {
    register_hook!(events => move |event: &mut DocumentLanguageDidChange<'_>| {
        request_document_symbols(event.editor, event.doc);
        Ok(())
    });
    register_hook!(events => move |event: &mut DocumentDidOpen<'_>| {
        let doc_id = event.doc;
        let view_id = event.editor.tree.focus();
        request_document_symbols(event.editor, doc_id);
        if let Some(doc) = event.editor.document_mut(doc_id) {
            doc.update_breadcrumbs_for_view(view_id);
        }
        Ok(())
    });

    register_hook!(events => move |event: &mut DocumentDidChange<'_>| {
        // Cancel the ongoing request, if present.
        event.doc.document_symbols.request.cancel();
        event.doc.document_symbols.picker.cancel();
        if !event.doc.breadcrumb_symbols_enabled() || event.doc.is_content_readonly() {
            return Ok(());
        }
        // Never reuse server ranges against a different version of the text.
        event.doc.use_syntax_breadcrumbs();
        if event.doc.language_servers_with_feature(LanguageServerFeature::DocumentSymbols).next().is_some() {
            hooks.with_services(|services| {
                event::send_blocking(&services.document_symbols.edits, event.doc.id());
            });
        }
        Ok(())
    });

    register_hook!(events => move |event: &mut LanguageServerInitialized<'_>| {
        for doc_id in event.editor.lsp_document_ids(event.server_id) {
            request_document_symbols(event.editor, doc_id);
        }
        Ok(())
    });

    register_hook!(events => move |event: &mut LanguageServerExited<'_>| {
        for doc in event.editor.lsp_documents_mut(event.server_id) {
            doc.invalidate_document_symbols();
            doc.refresh_syntax_breadcrumbs();
        }
        Ok(())
    });

    register_hook!(events => move |event: &mut ConfigDidChange<'_>| {
        let enabled = event.new.breadcrumb.show_symbols();
        if event.old.lsp.enable != event.new.lsp.enable || event.old.breadcrumb.show_symbols() != enabled {
            for doc in event.editor.documents_mut() {
                if !event.new.lsp.enable {
                    doc.invalidate_document_symbols();
                } else if !enabled {
                    doc.document_symbols.request.cancel();
                    doc.clear_document_symbols();
                }
                doc.refresh_syntax_breadcrumbs();
            }
            if enabled && event.new.lsp.enable {
                let ids: Vec<_> = event.editor.documents().map(|doc| doc.id()).collect();
                for id in ids {
                    request_document_symbols(event.editor, id);
                }
            }
        }
        Ok(())
    });

    register_hook!(events => move |event: &mut SelectionDidChange<'_>| {
        event.doc.update_breadcrumbs_for_view_inlined(event.view);
        Ok(())
    });
}
