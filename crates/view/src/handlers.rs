use crate::{
    callbacks::EditorCallbackSender,
    events::ConfigDidChange,
    features::{
        auto_reload, auto_save, blame, buffer_search, code_action_hint, code_actions, code_lenses,
        completion::{self, CompletionEvent, CompletionHandler},
        debounce::debounce_documents,
        diagnostics, document_colors, document_highlight, document_links, document_symbols, hover,
        inlay_hints, inline_completion, navigation, rename, semantic_tokens,
        signature_help::{self, SignatureHelpInvoked},
        spelling::{self, SpellingHandler},
        syntax, word_index, workspace_symbols, workspace_trust,
    },
    DocumentId, Editor, ViewId,
};
use editor_config::Config;
use event::register_hook;
use std::sync::{Arc, OnceLock, Weak};

// Feature implementations live in `features`; this module composes their services
// and retains protocol bridges and registry setup.
pub mod dap;
pub mod lsp;
mod snippet;

/// Document hooks retain their registration order while services may still be
/// replaced before editor construction. The hub holds only a weak binding.
#[derive(Clone)]
pub(crate) struct DocumentHooks(Weak<OnceLock<DocumentServices>>);

impl DocumentHooks {
    pub(crate) fn with_services(&self, run: impl FnOnce(&DocumentServices)) {
        if let Some(binding) = self.0.upgrade()
            && let Some(services) = binding.get()
        {
            run(services);
        }
    }
}

/// Independent destinations for features with the same document refresh lifecycle.
pub struct DocumentRefresh<T> {
    pub colors: T,
    pub links: T,
}

pub(crate) type RefreshQueues = DocumentRefresh<tokio::sync::mpsc::Sender<DocumentId>>;

impl DocumentRefresh<EditorCallbackSender> {
    // Start the queues only after the frontend has chosen both callback destinations.
    fn bind(&self) -> RefreshQueues {
        DocumentRefresh {
            colors: debounce_documents(self.colors.clone(), |editor, doc| {
                document_colors::request_document_colors(editor, doc, None);
            }),
            links: debounce_documents(self.links.clone(), |editor, doc| {
                document_links::request_document_links(editor, doc, None);
            }),
        }
    }
}

pub(crate) struct DocumentServices {
    pub document_refresh: RefreshQueues,
    pub code_lenses: code_lenses::DocumentCodeLensesHandler,
    pub document_symbols: document_symbols::DocumentSymbolsHandler,
    pub semantic_tokens: semantic_tokens::SemanticTokensHandler,
    pub document_highlight: document_highlight::DocumentHighlightHandler,
    pub linked_editing: crate::features::linked_editing::LinkedEditingHandler,
    pub code_action_hint: code_action_hint::CodeActionHintHandler,
    pub signature_help: signature_help::SignatureHelpTrigger,
    pub word_index: word_index::WordIndexTrigger,
    pub auto_save: auto_save::AutoSaveTrigger,
    pub review: crate::features::change_review::ReviewTrigger,
    pub spelling: tokio::sync::mpsc::Sender<spelling::SpellingEvent>,
    pub pull_diagnostics: diagnostics::pull::PullDiagnosticsHandler,
}

/// Services configured before an editor takes ownership. Access owned services through
/// [`Editor::handlers()`]; use explicit editor methods when replacing a running service.
pub struct Handlers {
    pub(crate) plugin_changes: crate::features::plugins::Changes,
    /// Host destination consumed at editor construction; absent for a headless event receiver.
    pub config_requests: Option<crate::editor::ConfigRequests>,
    pub(crate) presentations: crate::presentation::Inbox,
    events: event::EventHub,
    document_hooks: Arc<OnceLock<DocumentServices>>,
    pub(crate) lsp_progress: lsp_client::LspProgressMap,
    pub(crate) callbacks: EditorCallbackSender,
    pub(crate) status: event::status::StatusSender,
    pub(crate) status_messages: tokio::sync::mpsc::Receiver<event::status::StatusMessage>,
    pub document_symbols: document_symbols::DocumentSymbolsHandler,
    pub document_highlight: document_highlight::DocumentHighlightHandler,
    pub document_refresh: DocumentRefresh<EditorCallbackSender>,
    pub code_lenses: code_lenses::DocumentCodeLensesHandler,
    pub semantic_tokens: semantic_tokens::SemanticTokensHandler,
    pub syntax: syntax::SyntaxHandler,
    pub buffer_search: buffer_search::Handler,
    pub completions: CompletionHandler,
    pub inline_completions: inline_completion::InlineCompletionHandler,
    pub hover: hover::HoverHandler,
    pub navigation: navigation::NavigationHandler,
    pub structural_ranges: crate::features::structural_ranges::StructuralRangesHandler,
    pub linked_editing: crate::features::linked_editing::LinkedEditingHandler,
    pub inlay_hints: inlay_hints::InlayHintsHandler,
    pub signature_hints: signature_help::SignatureHelpHandler,
    pub auto_save: auto_save::AutoSaveHandler,
    pub blame: blame::BlameHandler,
    #[cfg(feature = "git")]
    pub git_operations: crate::features::git_operations::GitOperationsHandler,
    pub(crate) change_review: crate::features::change_review::Handler,
    pub auto_reload: auto_reload::AutoReloadHandler,
    pub word_index: word_index::Handler,
    pub pull_diagnostics: diagnostics::pull::PullDiagnosticsHandler,
    pub code_action_hint: code_action_hint::CodeActionHintHandler,
    pub spelling: SpellingHandler,
    pub workspace_trust: workspace_trust::WorkspaceTrustHandler,
}

impl Handlers {
    pub fn presentation_inbox(&self) -> &crate::presentation::Inbox {
        &self.presentations
    }

    pub fn events(&self) -> &event::EventHub {
        &self.events
    }

    pub fn redraw(&self) -> &event::Redraw {
        self.callbacks.redraw()
    }

    /// Construct services and a private event hub for one editor.
    ///
    /// Call inside the editor's Tokio runtime. The frontend supplies a callback destination
    /// that runs callbacks against this editor; no terminal setup is required.
    pub fn new(config: &Config, callbacks: EditorCallbackSender) -> Self {
        Self::with_events(config, callbacks, event::EventHub::default())
    }

    /// Install services in this editor's hub, after any preinstalled observers.
    /// Supply a fresh hub for each editor; clones share its subscriptions.
    pub fn with_events(
        config: &Config,
        callbacks: EditorCallbackSender,
        events: event::EventHub,
    ) -> Self {
        let document_hooks = Arc::new(OnceLock::new());
        register_hooks(&events, DocumentHooks(Arc::downgrade(&document_hooks)));
        let plugin_changes = crate::features::plugins::register_hooks(&events);
        let presentations = crate::presentation::Inbox::default();
        let (status, status_messages) = event::status::StatusSender::channel();
        Self {
            plugin_changes,
            config_requests: None,
            events,
            document_hooks,
            lsp_progress: Default::default(),
            status,
            status_messages,
            document_symbols: document_symbols::DocumentSymbolsHandler::new(callbacks.clone()),
            document_highlight: document_highlight::DocumentHighlightHandler::new(
                callbacks.clone(),
            ),
            document_refresh: DocumentRefresh {
                colors: callbacks.clone(),
                links: callbacks.clone(),
            },
            code_lenses: code_lenses::DocumentCodeLensesHandler::new(callbacks.clone()),
            semantic_tokens: semantic_tokens::SemanticTokensHandler::new(callbacks.clone()),
            syntax: syntax::SyntaxHandler::new(callbacks.clone()),
            buffer_search: buffer_search::Handler::new(callbacks.clone()),
            completions: CompletionHandler::new(callbacks.clone(), config),
            inline_completions: inline_completion::InlineCompletionHandler::new(callbacks.clone()),
            hover: hover::HoverHandler::new(callbacks.clone()),
            navigation: navigation::NavigationHandler::new(callbacks.clone()),
            structural_ranges: crate::features::structural_ranges::StructuralRangesHandler::new(
                callbacks.clone(),
            ),
            linked_editing: crate::features::linked_editing::LinkedEditingHandler::new(
                callbacks.clone(),
            ),
            inlay_hints: inlay_hints::InlayHintsHandler::new(callbacks.clone()),
            signature_hints: signature_help::SignatureHelpHandler::new(
                callbacks.clone(),
                presentations.clone(),
            ),
            auto_save: auto_save::AutoSaveHandler::new(callbacks.clone()),
            blame: blame::BlameHandler::new(callbacks.clone()),
            #[cfg(feature = "git")]
            git_operations: crate::features::git_operations::GitOperationsHandler::default(),
            change_review: crate::features::change_review::Handler::new(callbacks.clone()),
            auto_reload: auto_reload::AutoReloadHandler::new(callbacks.clone(), config),
            word_index: word_index::Handler::spawn(),
            pull_diagnostics: diagnostics::pull::PullDiagnosticsHandler::new(callbacks.clone()),
            code_action_hint: code_action_hint::CodeActionHintHandler::new(callbacks.clone()),
            spelling: SpellingHandler::new(callbacks.clone()),
            workspace_trust: workspace_trust::WorkspaceTrustHandler::default(),
            callbacks,
            presentations,
        }
    }

    /// Bind hooks once the editor takes ownership of the final configured services.
    pub(crate) fn bind_document_hooks(&self) {
        assert!(
            self.document_hooks
                .set(DocumentServices {
                    document_refresh: self.document_refresh.bind(),
                    code_lenses: self.code_lenses.clone(),
                    document_symbols: self.document_symbols.clone(),
                    semantic_tokens: self.semantic_tokens.clone(),
                    document_highlight: self.document_highlight.clone(),
                    linked_editing: self.linked_editing.clone(),
                    code_action_hint: self.code_action_hint.clone(),
                    signature_help: self.signature_hints.document_trigger(),
                    word_index: self.word_index.document_trigger(),
                    auto_save: self.auto_save.trigger(),
                    review: self.change_review.document_trigger(),
                    spelling: self.spelling.event_tx.clone(),
                    pull_diagnostics: self.pull_diagnostics.clone(),
                })
                .is_ok(),
            "document hooks already bound"
        );
    }

    /// Attach every document-scoped service before opening or initializing a document.
    pub(crate) fn attach_document(&self, doc: &mut crate::Document) {
        doc.events = self.events.clone();
        doc.bind_signals(self.callbacks.redraw().clone(), self.status.clone());
        if doc.historical().is_some() {
            doc.syntax_handler = Some(self.syntax.clone());
        }
        if doc.is_content_readonly() {
            return;
        }
        doc.document_links.cancel_navigation();
        doc.inline_completions
            .bind_handler(&self.inline_completions);
        doc.syntax_handler = Some(self.syntax.clone());
        doc.blame.bind_handler(self.blame.clone());
    }

    /// Manually trigger completion (c-x)
    pub fn trigger_completions(&self, trigger_pos: usize, doc: DocumentId, view: ViewId) {
        self.completions.event(CompletionEvent::ManualTrigger {
            cursor: trigger_pos,
            doc,
            view,
        });
    }

    pub fn trigger_signature_help(&self, invocation: SignatureHelpInvoked, editor: &Editor) {
        self.signature_hints.trigger(editor, invocation);
    }

    pub fn word_index(&self) -> &word_index::WordIndex {
        self.word_index.index()
    }
}

impl Editor {
    /// Synchronous observers belonging to this editor, independent of runtime.
    pub fn events(&self) -> &event::EventHub {
        self.handlers.events()
    }

    /// Read or schedule editor services without replacing their document bindings.
    pub fn handlers(&self) -> &Handlers {
        &self.handlers
    }

    /// Dismiss the displayed completion session without canceling a new trigger.
    pub fn dismiss_completions(&mut self) {
        self.finish_completion();
    }
}

// Install shared hooks once when constructing the services owned by an editor.
fn register_hooks(events: &event::EventHub, document_hooks: DocumentHooks) {
    auto_reload::register_hooks(events);
    auto_save::register_hooks(events, document_hooks.clone());
    blame::register_hooks(events);
    crate::features::change_review::register_hooks(events, document_hooks.clone());
    signature_help::register_hooks(events, document_hooks.clone());
    hover::register_hooks(events);
    navigation::register_hooks(events);
    crate::features::structural_ranges::register_hooks(events);
    crate::features::linked_editing::register_hooks(events, document_hooks.clone());
    crate::features::formatting::register_hooks(events);
    crate::features::shell::register_hooks(events);
    rename::register_hooks(events);
    buffer_search::register_hooks(events);
    code_actions::register_hooks(events);
    workspace_symbols::register_hooks(events);
    inlay_hints::register_hooks(events);
    completion::register_hooks(events);
    crate::debugger::register_hooks(events);
    word_index::register_hooks(events, document_hooks.clone());
    register_hook!(events => move |event: &mut ConfigDidChange<'_>| {
        event.editor.file_watcher.reload(&event.new.files.watch, &event.editor.workspace);
        event.editor.refresh_vcs_watches();
        Ok(())
    });
    document_highlight::register_hooks(events, document_hooks.clone());
    code_action_hint::register_hooks(events, document_hooks.clone());
    document_symbols::register_hooks(events, document_hooks.clone());
    diagnostics::register_hooks(events);
    diagnostics::pull::register_hooks(events, document_hooks.clone());
    snippet::register_hooks(events);
    document_colors::register_hooks(events, document_hooks.clone());
    code_lenses::register_hooks(events, document_hooks.clone());
    semantic_tokens::register_hooks(events, document_hooks.clone());
    document_links::register_hooks(events, document_hooks.clone());
    inline_completion::register_hooks(events);
    spelling::register_hooks(events, document_hooks);
    workspace_trust::register_hooks(events);
}
