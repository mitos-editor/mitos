//! Read-only content owned by a language-server instance and URI.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use anyhow::{Context, Result};
use editor_core::Rope;
use event::{cancelable_future, register_hook, TaskController, TaskHandle};
use lsp_client::{lsp, Client, LanguageServerId, OffsetEncoding};

use crate::{
    callbacks::EditorCallbackSender,
    document::Mode,
    editor::Action,
    events::{ConfigDidChange, DocumentDidClose, LanguageServerExited},
    features::{navigation, request::SelectionRequest},
    Document, DocumentId, Editor,
};

/// The editor destination for content loads and refreshes.
pub struct VirtualDocumentsHandler {
    pub(crate) callbacks: EditorCallbackSender,
}

impl VirtualDocumentsHandler {
    pub fn new(callbacks: EditorCallbackSender) -> Self {
        Self { callbacks }
    }
}

pub(crate) struct DocumentSource {
    pub uri: lsp::Uri,
    pub server: LanguageServerId,
    pub workspace: PathBuf,
}

/// Expected cancellation when an interaction or provider is no longer current.
#[derive(Debug, thiserror::Error)]
#[error("Content request was canceled")]
pub struct ContentRequestCanceled;

type Key = (LanguageServerId, lsp::Uri);
type OpenCallback = Box<dyn FnOnce(&mut Editor, Result<DocumentId>) + Send>;

struct NavigationOrigin {
    selection: SelectionRequest,
    binding: u64,
    mode: Mode,
}

impl NavigationOrigin {
    fn is_current(&self, editor: &Editor) -> bool {
        editor.mode() == self.mode
            && self.selection.get(editor).is_some_and(|(view, _)| {
                view.id == editor.tree.focus() && view.binding_revision() == self.binding
            })
    }
}

struct OpenRequest {
    selection: Option<lsp::Range>,
    action: Action,
    cancel: Option<TaskHandle>,
    origin: Option<NavigationOrigin>,
    callback: OpenCallback,
}

impl OpenRequest {
    fn is_current(&self, editor: &Editor) -> bool {
        self.cancel
            .as_ref()
            .is_none_or(|cancel| !cancel.is_canceled())
            && self
                .origin
                .as_ref()
                .is_none_or(|origin| origin.is_current(editor))
    }

    fn finish(self, editor: &mut Editor, result: Result<(DocumentId, OffsetEncoding)>) {
        let result = if self.is_current(editor) {
            result.map(|(document, encoding)| {
                editor.switch(document, self.action);
                editor.position_document_location(document, self.selection, encoding, false);
                document
            })
        } else {
            Err(ContentRequestCanceled.into())
        };
        (self.callback)(editor, result);
    }
}

#[derive(Default)]
struct PendingLoad {
    fetch: TaskController,
    opens: Vec<OpenRequest>,
}

#[derive(Default)]
pub(crate) struct VirtualDocuments {
    pending: HashMap<Key, PendingLoad>,
}

impl Editor {
    /// Find an already loaded document without confusing equal URIs from two servers.
    pub fn language_server_document(
        &self,
        server: LanguageServerId,
        uri: &lsp::Uri,
    ) -> Option<DocumentId> {
        if !self.language_servers.is_ready(server) {
            return None;
        }
        self.documents().find_map(|doc| {
            let source = doc.language_server_source()?;
            (source.server == server && source.uri == *uri).then_some(doc.id())
        })
    }

    /// Fetch or reuse a server document, then navigate if the initiating view is current.
    pub fn request_language_server_document(
        &mut self,
        server: LanguageServerId,
        uri: lsp::Uri,
        selection: Option<lsp::Range>,
        action: Action,
        callback: impl FnOnce(&mut Editor, Result<DocumentId>) + Send + 'static,
    ) {
        self.open_virtual_document(server, uri, selection, action, None, Box::new(callback));
    }

    /// Load content for an explicit background operation without changing focus.
    pub fn load_language_server_document(
        &mut self,
        server: LanguageServerId,
        uri: lsp::Uri,
        cancel: TaskHandle,
        callback: impl FnOnce(&mut Editor, Result<DocumentId>) + Send + 'static,
    ) {
        self.open_virtual_document(
            server,
            uri,
            None,
            Action::Load,
            Some(cancel),
            Box::new(callback),
        );
    }

    /// Load a picker preview without changing focus; hiding the picker cancels publication.
    pub fn preload_language_server_document(
        &mut self,
        server: LanguageServerId,
        uri: lsp::Uri,
        cancel: TaskHandle,
    ) {
        self.load_language_server_document(server, uri, cancel, |_, result| {
            if let Err(error) = result
                && !error.is::<ContentRequestCanceled>()
            {
                log::debug!("Server document preview: {error:#}");
            }
        });
    }

    fn open_virtual_document(
        &mut self,
        server: LanguageServerId,
        uri: lsp::Uri,
        selection: Option<lsp::Range>,
        action: Action,
        cancel: Option<TaskHandle>,
        callback: OpenCallback,
    ) {
        let client = match self.content_provider(server, &uri) {
            Ok(client) => client,
            Err(error) => return callback(self, Err(error)),
        };
        let origin = if matches!(action, Action::Load) {
            None
        } else {
            let mode = self.mode();
            let binding = self.tree.get(self.tree.focus()).binding_revision();
            let selection = navigation::begin_selection_request(self, Vec::new());
            Some(NavigationOrigin {
                selection,
                binding,
                mode,
            })
        };
        let request = OpenRequest {
            selection,
            action,
            cancel,
            origin,
            callback,
        };
        if !request.is_current(self) {
            (request.callback)(self, Err(ContentRequestCanceled.into()));
            return;
        }
        let key = (server, uri);
        if let Some(load) = self.virtual_documents.pending.get_mut(&key) {
            load.opens.push(request);
        } else if let Some(document) = self.language_server_document(server, &key.1) {
            request.finish(self, Ok((document, client.offset_encoding())));
        } else {
            let mut load = PendingLoad::default();
            load.opens.push(request);
            self.virtual_documents.pending.insert(key.clone(), load);
            self.fetch_virtual_document(key, client);
        }
    }

    fn content_provider(&self, server: LanguageServerId, uri: &lsp::Uri) -> Result<Arc<Client>> {
        anyhow::ensure!(self.config().lsp.enable, "Language servers are disabled");
        let client = self
            .language_servers
            .get_by_id(server)
            .context("Language server has stopped")?;
        anyhow::ensure!(
            self.language_servers.is_ready(server) && client.supports_text_document_content(uri),
            "No content provider for {}",
            uri.as_str()
        );
        Ok(client.clone())
    }

    fn fetch_virtual_document(&mut self, key: Key, client: Arc<Client>) {
        let generation = self
            .virtual_documents
            .pending
            .get_mut(&key)
            .unwrap()
            .fetch
            .restart();
        let callbacks = self.handlers.virtual_documents.callbacks.clone();
        let owner = callbacks.clone();
        tokio::spawn(async move {
            let request = client.text_document_content(key.1.clone());
            let Some(result) = cancelable_future(request, &generation).await else {
                return;
            };
            callbacks
                .send(move |editor| {
                    if generation.is_canceled()
                        || !owner.same_destination(&editor.handlers.virtual_documents.callbacks)
                    {
                        return;
                    }
                    let Some(load) = editor.virtual_documents.pending.remove(&key) else {
                        return;
                    };
                    editor.publish_virtual_document(
                        key,
                        client,
                        load.opens,
                        result.map(|result| result.text),
                    );
                })
                .await;
        });
    }

    fn publish_virtual_document(
        &mut self,
        (server, uri): Key,
        client: Arc<Client>,
        opens: Vec<OpenRequest>,
        content: lsp_client::Result<String>,
    ) {
        let existing = self.language_server_document(server, &uri);
        if existing.is_none() && !opens.iter().any(|open| open.is_current(self)) {
            for open in opens {
                (open.callback)(self, Err(ContentRequestCanceled.into()));
            }
            return;
        }
        let encoding = client.offset_encoding();
        let result = content.map_err(anyhow::Error::from).and_then(|text| {
            if let Some(id) = existing {
                self.replace_source_document_content(id, &Rope::from(text), false)?;
                return Ok(id);
            }
            let (id, _) = self.open_source_document(None, Action::Load, |editor| {
                let loader = editor.syn_loader.load_full();
                let mut doc = Document::from(
                    Rope::from(text),
                    None,
                    editor.config.clone(),
                    loader.clone(),
                )
                .with_language_server_source(DocumentSource {
                    uri,
                    server,
                    workspace: client.root_path().to_path_buf(),
                });
                doc.language = doc.detect_language_config(&loader);
                doc.attach_content_server(client);
                doc
            });
            Ok(id)
        });
        if let Err(error) = &result
            && existing.is_some()
        {
            log::warn!("Unable to refresh server content: {error:#}");
        }
        for open in opens {
            let result = match &result {
                Ok(id) if self.document(*id).is_some() => Ok((*id, encoding)),
                Ok(_) => Err(ContentRequestCanceled.into()),
                Err(error) => Err(anyhow::anyhow!("{error:#}")),
            };
            open.finish(self, result);
        }
        self.redraw().request();
    }

    /// Replace the fetch generation while keeping any callers waiting for this URI.
    pub fn refresh_language_server_document(&mut self, server: LanguageServerId, uri: lsp::Uri) {
        let key = (server, uri);
        if !self.virtual_documents.pending.contains_key(&key)
            && self.language_server_document(server, &key.1).is_none()
        {
            return;
        }
        match self.content_provider(server, &key.1) {
            Ok(client) => {
                self.virtual_documents
                    .pending
                    .entry(key.clone())
                    .or_default();
                self.fetch_virtual_document(key, client);
            }
            Err(error) => log::debug!("Unable to refresh server content: {error:#}"),
        }
    }

    fn cancel_virtual_loads(&mut self, mut matches: impl FnMut(&Key) -> bool) {
        let canceled: Vec<_> = self
            .virtual_documents
            .pending
            .extract_if(|key, _| matches(key))
            .map(|(_, load)| load)
            .collect();
        for PendingLoad { fetch, opens } in canceled {
            drop(fetch);
            for open in opens {
                (open.callback)(self, Err(ContentRequestCanceled.into()));
            }
        }
    }
}

pub(crate) fn register_hooks(events: &event::EventHub) {
    register_hook!(events => move |event: &mut DocumentDidClose<'_>| {
        if let Some(source) = event.doc.language_server_source() {
            event.editor.cancel_virtual_loads(|(server, uri)| {
                *server == source.server && *uri == source.uri
            });
        }
        Ok(())
    });
    register_hook!(events => move |event: &mut LanguageServerExited<'_>| {
        event.editor.cancel_virtual_loads(|(server, _)| *server == event.server_id);
        Ok(())
    });
    register_hook!(events => move |event: &mut ConfigDidChange<'_>| {
        if event.old.lsp.enable && !event.new.lsp.enable {
            event.editor.cancel_virtual_loads(|_| true);
        }
        Ok(())
    });
}
