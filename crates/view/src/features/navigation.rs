//! Manual language navigation and selection, independent of picker presentation.

use lsp_client::UriExt as _;
mod open;

use std::{
    fmt,
    path::Path,
    sync::{Arc, Weak},
};

use editor_core::{Selection, Uri};
use event::{cancelable_future, register_hook};
use futures_util::{
    future::BoxFuture, stream::FuturesUnordered, FutureExt, StreamExt, TryFutureExt,
};
use language_config::LanguageServerFeature;
use lsp_client::{lsp, Client, LanguageServerId, OffsetEncoding};

use super::request::SelectionRequest;
use crate::{
    callbacks::EditorCallbackSender,
    document::Mode,
    events::{ConfigDidChange, DocumentFocusLost, LanguageServerExited, SelectionDidChange},
    DocumentId, Editor, ViewId,
};

/// A virtual URI belongs to the provider that returned it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DocumentTarget {
    File(Arc<Path>),
    Server {
        server: LanguageServerId,
        uri: lsp::Uri,
    },
}

impl DocumentTarget {
    pub(super) fn from_uri(uri: lsp::Uri, server: LanguageServerId) -> Option<Self> {
        let url = uri.to_editor_url().ok()?;
        if url.scheme().eq_ignore_ascii_case("file") {
            match Uri::try_from(url) {
                Ok(Uri::File(path)) => Some(Self::File(path)),
                Err(error) => {
                    log::warn!("discarding invalid file URI: {error}");
                    None
                }
                _ => None,
            }
        } else {
            Some(Self::Server { server, uri })
        }
    }

    pub fn as_path(&self) -> Option<&Path> {
        match self {
            Self::File(path) => Some(path),
            Self::Server { .. } => None,
        }
    }

    pub(super) fn supported_by(&self, client: &Client) -> bool {
        match self {
            Self::File(_) => true,
            Self::Server { server, uri } => {
                *server == client.id() && client.supports_text_document_content(uri)
            }
        }
    }
}

impl fmt::Display for DocumentTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(path) => path.display().fmt(f),
            Self::Server { uri, .. } => f.write_str(uri.as_str()),
        }
    }
}

/// A destination and its originating server's position encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub target: DocumentTarget,
    pub range: lsp::Range,
    pub offset_encoding: OffsetEncoding,
}

impl Location {
    pub(super) fn from_server(
        location: lsp::Location,
        offset_encoding: OffsetEncoding,
        server: LanguageServerId,
    ) -> Option<Self> {
        Some(Self {
            target: DocumentTarget::from_uri(location.uri, server)?,
            range: location.range,
            offset_encoding,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationKind {
    Declaration,
    Definition,
    TypeDefinition,
    Implementation,
    References,
    /// Select document highlights from the first supported server in the current document.
    SelectReferences,
}

impl NavigationKind {
    fn feature(self) -> LanguageServerFeature {
        match self {
            Self::Declaration => LanguageServerFeature::GotoDeclaration,
            Self::Definition => LanguageServerFeature::GotoDefinition,
            Self::TypeDefinition => LanguageServerFeature::GotoTypeDefinition,
            Self::Implementation => LanguageServerFeature::GotoImplementation,
            Self::References => LanguageServerFeature::GotoReference,
            Self::SelectReferences => LanguageServerFeature::DocumentHighlight,
        }
    }

    fn not_found(self) -> &'static str {
        match self {
            Self::Declaration => "No declaration found.",
            Self::Definition => "No definition found.",
            Self::TypeDefinition => "No type definition found.",
            Self::Implementation => "No implementation found.",
            Self::References | Self::SelectReferences => "No references found.",
        }
    }

    fn request(
        self,
        server: &Client,
        doc: &crate::Document,
        view: ViewId,
        include_declaration: bool,
    ) -> Option<BoxFuture<'static, lsp_client::Result<Response>>> {
        let position = doc.position(view, server.offset_encoding());
        let identifier = doc.identifier();
        match self {
            Self::Declaration => server
                .goto_declaration(identifier, position, None)
                .map(|future| future.map_ok(definition_locations).boxed()),
            Self::Definition => server
                .goto_definition(identifier, position, None)
                .map(|future| future.map_ok(definition_locations).boxed()),
            Self::TypeDefinition => server
                .goto_type_definition(identifier, position, None)
                .map(|future| future.map_ok(definition_locations).boxed()),
            Self::Implementation => server
                .goto_implementation(identifier, position, None)
                .map(|future| future.map_ok(definition_locations).boxed()),
            Self::References => server
                .goto_reference(identifier, position, include_declaration, None)
                .map(|future| {
                    future
                        .map_ok(|locations| Response::Locations(locations.unwrap_or_default()))
                        .boxed()
                }),
            Self::SelectReferences => server
                .text_document_document_highlight(identifier, position, None)
                .map(|future| {
                    future
                        .map_ok(|highlights| Response::Highlights(highlights.unwrap_or_default()))
                        .boxed()
                }),
        }
    }
}

enum Response {
    Locations(Vec<lsp::Location>),
    Highlights(Vec<lsp::DocumentHighlight>),
}

fn definition_locations(response: Option<lsp::GotoDefinitionResponse>) -> Response {
    Response::Locations(match response {
        Some(lsp::GotoDefinitionResponse::Scalar(location)) => vec![location],
        Some(lsp::GotoDefinitionResponse::Array(locations)) => locations,
        Some(lsp::GotoDefinitionResponse::Link(links)) => links
            .into_iter()
            .map(|link| lsp::Location::new(link.target_uri, link.target_range))
            .collect(),
        None => Vec::new(),
    })
}

/// Coordinates manual navigation for one editor.
pub struct NavigationHandler {
    callbacks: Arc<EditorCallbackSender>,
    target: Option<(DocumentId, ViewId)>,
}

impl NavigationHandler {
    pub fn new(callbacks: EditorCallbackSender) -> Self {
        Self {
            callbacks: Arc::new(callbacks),
            target: None,
        }
    }
}

struct Request {
    owner: Weak<EditorCallbackSender>,
    target: SelectionRequest,
    kind: NavigationKind,
    mode: Mode,
}

impl Request {
    fn is_current(&self, editor: &Editor) -> bool {
        self.owner
            .ptr_eq(&Arc::downgrade(&editor.handlers.navigation.callbacks))
            && editor.mode() == self.mode
            && editor.config().lsp.enable
            && self
                .target
                .get(editor)
                .is_some_and(|(view, _)| editor.tree.focus() == view.id)
    }
}

fn no_provider(editor: &mut Editor, kind: NavigationKind) {
    if kind == NavigationKind::SelectReferences {
        editor.set_error(|| format!("No configured language server supports {}", kind.feature()));
    } else {
        editor.set_error(|| kind.not_found());
    }
}

fn cancel(editor: &mut Editor) {
    editor
        .handlers
        .presentations
        .with(|pending| pending.navigation = None);
    let previous = editor.handlers.navigation.target.take();
    if let Some((doc, view)) = previous
        && let Some(doc) = editor.document_mut(doc)
    {
        doc.cancel_view_request(view, |state| &mut state.navigation);
    }
}

/// Forward a mode transition after applying it to the editor.
pub(crate) fn mode_changed(editor: &mut Editor, old: Mode) {
    if editor.mode() != old {
        cancel(editor);
    }
}

/// Track foreground work so mode changes also cancel secondary navigation requests.
pub(super) fn begin_selection_request(
    editor: &mut Editor,
    servers: Vec<lsp_client::LanguageServerId>,
) -> SelectionRequest {
    let (view, doc) = crate::current!(editor);
    let cancel = doc
        .view_state_mut(view.id)
        .navigation
        .get_or_insert_default()
        .restart();
    let request = SelectionRequest::new(doc, view.id, cancel, servers);
    editor.handlers.navigation.target = Some((request.document_id(), request.view_id()));
    request
}

/// Request navigation at the focused selection, replacing older navigation work.
pub fn request(editor: &mut Editor, kind: NavigationKind) {
    cancel(editor);
    let shared = editor.handlers.navigation.callbacks.clone();
    if !editor.config().lsp.enable {
        no_provider(editor, kind);
        return;
    }
    let include_declaration = editor.config().lsp.references.include_declaration;
    let mode = editor.mode();
    let (view, doc) = crate::current!(editor);
    let mut servers = Vec::new();
    let limit = if kind == NavigationKind::SelectReferences {
        1
    } else {
        usize::MAX
    };
    let mut futures: FuturesUnordered<_> = doc
        .language_servers_with_feature(kind.feature())
        .inspect(|server| servers.push(server.id()))
        .take(limit)
        .filter_map(|server| {
            let server_id = server.id();
            let encoding = server.offset_encoding();
            let future = kind.request(server, doc, view.id, include_declaration)?;
            Some(async move { (server_id, encoding, future.await) })
        })
        .collect();
    if futures.is_empty() {
        no_provider(editor, kind);
        return;
    }
    let selection = begin_selection_request(editor, servers);
    let document = selection.document_id();
    let request = Request {
        owner: Arc::downgrade(&shared),
        target: selection,
        kind,
        mode,
    };
    let callbacks = (*shared).clone();
    let label = match kind {
        NavigationKind::References | NavigationKind::SelectReferences => "References",
        _ => "Navigating",
    };
    let activity = editor.start_activity(label, Some(document));
    tokio::spawn(async move {
        let mut locations = Vec::new();
        let mut highlights = None;
        loop {
            match cancelable_future(futures.next(), request.target.cancel_handle()).await {
                Some(Some((server, encoding, Ok(Response::Locations(response))))) => locations
                    .extend(
                        response.into_iter().filter_map(|location| {
                            Location::from_server(location, encoding, server)
                        }),
                    ),
                Some(Some((_, encoding, Ok(Response::Highlights(response))))) => {
                    highlights = Some((encoding, response))
                }
                Some(Some((_, _, Err(error)))) => log::error!("navigation request failed: {error}"),
                Some(None) => break,
                None => return,
            }
        }
        callbacks
            .send(move |editor| {
                let _activity = activity;
                if !request.is_current(editor) {
                    return;
                }
                locations.retain(|location| match &location.target {
                    DocumentTarget::File(_) => true,
                    DocumentTarget::Server { server, .. } => editor
                        .language_server_by_id(*server)
                        .is_some_and(|client| location.target.supported_by(client)),
                });
                if request.kind == NavigationKind::SelectReferences {
                    if let Some((encoding, highlights)) = highlights {
                        select_highlights(editor, &request, encoding, highlights);
                    }
                } else {
                    editor.present(|pending| {
                        pending.navigation = Some(NavigationUpdate { request, locations })
                    });
                }
                editor.redraw().request();
            })
            .await;
    });
}

fn select_highlights(
    editor: &mut Editor,
    request: &Request,
    encoding: OffsetEncoding,
    highlights: Vec<lsp::DocumentHighlight>,
) {
    let doc = editor.document_mut(request.target.document_id()).unwrap();
    let cursor = doc
        .selection(request.target.view_id())
        .primary()
        .cursor(doc.text().slice(..));
    let ranges: Vec<_> = highlights
        .into_iter()
        .filter_map(|highlight| {
            lsp_client::util::lsp_range_to_range(doc.text(), highlight.range, encoding)
        })
        .collect();
    if ranges.is_empty() {
        return;
    }
    let primary = ranges
        .iter()
        .rposition(|range| range.contains(cursor))
        .unwrap_or(0);
    doc.set_selection(
        request.target.view_id(),
        Selection::new(ranges.into(), primary),
    );
}

/// Resolve at presentation time so queued results cannot navigate a newer editor state.
pub struct NavigationUpdate {
    request: Request,
    locations: Vec<Location>,
}

impl std::fmt::Debug for NavigationUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NavigationUpdate").finish_non_exhaustive()
    }
}

impl NavigationUpdate {
    pub fn kind(&self) -> NavigationKind {
        self.request.kind
    }

    pub fn resolve(self, editor: &mut Editor) -> Option<Vec<Location>> {
        if !self.request.is_current(editor) {
            return None;
        }
        if self.locations.is_empty() {
            editor.set_error(|| self.request.kind.not_found());
            return None;
        }
        Some(self.locations)
    }
}

pub fn next_update(editor: &Editor) -> Option<NavigationUpdate> {
    editor
        .handlers
        .presentations
        .with(|pending| pending.navigation.take())
}

pub(crate) fn register_hooks(events: &event::EventHub) {
    register_hook!(events => move |event: &mut SelectionDidChange<'_>| {
        event
            .doc
            .cancel_view_request(event.view, |state| &mut state.navigation);
        Ok(())
    });
    register_hook!(events => move |event: &mut DocumentFocusLost<'_>| {
        if let Some(doc) = event.editor.document_mut(event.doc) {
            doc.cancel_view_requests(|state| &mut state.navigation);
        }
        Ok(())
    });
    register_hook!(events => move |event: &mut ConfigDidChange<'_>| {
        if !event.new.lsp.enable {
            for doc in event.editor.documents_mut() {
                doc.cancel_view_requests(|state| &mut state.navigation);
            }
        }
        Ok(())
    });
    register_hook!(events => move |event: &mut LanguageServerExited<'_>| {
        for doc in event.editor.lsp_documents_mut(event.server_id) {
            doc.cancel_view_requests(|state| &mut state.navigation);
        }
        Ok(())
    });
}
