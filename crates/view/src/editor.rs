//! Editor state and coordination. Document/view lifecycle and filesystem operations
//! live in private implementation modules behind the same public `Editor` API.

use stdx::rope::RopeExt as _;
mod config;
pub use config::ConfigRequests;
mod diagnostic_navigation;
mod display;
mod document_settings;
mod document_store;
mod documents;
pub use document_store::Documents;
pub use documents::{FileLoader, LoadedFile};
pub use text_layout::DisplayPosition;
mod editing;
mod file_history;
mod filesystem;
pub(crate) use filesystem::ExistingTarget;
pub use filesystem::FileOperation;
mod input;
mod language_servers;
mod mode;
mod persistence;
mod persistent_undo;
mod prompt_history;
pub(crate) use prompt_history::{PromptHistory, PromptInput};
mod saves;
mod search;
mod snippet;
pub use input::InputKind;
pub use search::{
    PendingReplacement, ReplacementOutcome, ReplacementPlan, SearchOutcome, WorkspaceReplacement,
};
pub use snippet::SnippetNavigation;
mod registers;
mod reload;
mod session;
pub use session::{TextPosition, ViewSnapshot};
#[cfg(test)]
pub(crate) mod tests;
mod viewport;
use crate::{
    document::{DocumentSavedEventResult, Mode},
    events::DocumentFocusLost,
    features::diagnostics::{FileReports, LspDiagnostics},
    graphics::{CursorKind, Rect},
    handlers::Handlers,
    info::Info,
    quicklist::{Quicklist, QuicklistEntry, QuicklistMatch, QuicklistPosition, QuicklistTarget},
    register::Registers,
    save::WriteQueue,
    tree::{self, Tree},
    DocumentId, View, ViewId,
};
use editor_config::Config;
use theme::Theme;
use vcs::DiffProviderRegistry;
use workspace::trust::WorkspaceTrust;

use futures_util::StreamExt;
use lsp_client::{Call, LanguageServerId};

use std::{
    borrow::Cow,
    collections::VecDeque,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
};

use tokio::{
    sync::mpsc::UnboundedReceiver,
    time::{sleep, Duration, Instant, Sleep},
};

use anyhow::bail;

use crate::file_watcher::Watcher;
use ::diagnostics::Severity;
use dap::{self as dap, registry::DebugAdapterId};
use editor_core::{auto_pairs::AutoPairs, movement::Direction, Selection};

use language::syntax;
use lsp_client::{lsp, util::lsp_range_to_range};

use arc_swap::{
    access::{DynAccess, DynGuard},
    ArcSwap,
};

pub const DIR_STACK_CAP: usize = 10;

pub use crate::debugger::Breakpoint;

pub struct Editor {
    /// Current editing mode.
    mode: Mode,
    pub tree: Tree,
    pub documents: Documents,
    file_history: Option<file_history::FileHistory>,
    undo_store: Option<persistent_undo::UndoStore>,

    writes: WriteQueue,
    saves: crate::save::Operations,
    pub(crate) activities: crate::activity::Activities,
    file_operation: event::TaskController,
    file_operation_revision: u64,

    pub registers: Registers,
    pub(crate) language_servers: crate::language_servers::Registry,
    pub(crate) diagnostics: LspDiagnostics,
    pub(crate) file_reports: FileReports,
    pub(crate) pull_diagnostics: crate::features::diagnostics::pull::PullDiagnosticResults,
    pub diff_providers: DiffProviderRegistry,

    pub(crate) debugger: crate::debugger::DebuggerState,

    pub syn_loader: Arc<ArcSwap<syntax::Loader>>,
    pub theme_loader: Arc<theme::Loader>,
    /// last_theme is used for theme previews. We store the current theme here,
    /// and if previewing is cancelled, we can return to it.
    pub last_theme: Option<Theme>,
    /// The currently applied editor theme. While previewing a theme, the previewed theme
    /// is set here.
    pub theme: Theme,

    pub(crate) snippets: crate::features::snippets::SnippetStore,
    pub(crate) plugins: crate::features::plugins::State,

    /// Stays open when the terminal is temporarily too small to display it.
    pub sidebar_open: bool,
    pub quicklist: Quicklist,

    pub status_msg: Option<(Cow<'static, str>, Severity)>,
    pub autoinfo: Option<Info>,

    pub config: Arc<dyn DynAccess<Config>>,
    pub auto_pairs: Option<AutoPairs>,

    pub idle_timer: Pin<Box<Sleep>>,
    last_motion: Option<Motion>,
    /// Most recent visible inline blame mode, restored when toggling it back on.
    pub last_inline_blame_show: Option<editor_config::InlineBlameShow>,
    pub last_cwd: Option<PathBuf>,
    pub dir_stack: VecDeque<PathBuf>,

    pub exit_code: i32,

    config_requests: ConfigRequests,
    /// Present only when the editor supplies configuration events to a headless host.
    pub config_events: Option<UnboundedReceiver<ConfigEvent>>,
    /// Editor-owned services; replacements must preserve document bindings.
    pub(crate) handlers: Handlers,

    pub file_watcher: Watcher,
    pub workspace_trust: WorkspaceTrust,
    pub(crate) workspace: workspace::ResolvedWorkspace,
}

pub type Motion = Box<dyn Fn(&mut Editor)>;

#[derive(Debug)]
pub enum EditorEvent {
    DocumentSaved(DocumentSavedEventResult),
    ConfigEvent(ConfigEvent),
    ReloadConfirmation(crate::features::auto_reload::ReloadRequest),
    WorkspaceTrust(crate::features::workspace_trust::TrustRequest),
    WorkspaceEditConfirmation(crate::workspace_edit::confirmation::ConfirmationRequest),
    SignatureHelp(crate::features::signature_help::SignatureHelpUpdate),
    Hover(crate::features::hover::HoverUpdate),
    BlameDetails(crate::features::blame::BlameDetailsUpdate),
    Navigation(crate::features::navigation::NavigationUpdate),
    Completion(crate::features::completion::CompletionUpdate),
    LanguageServerMessage((LanguageServerId, Call)),
    DebuggerEvent((DebugAdapterId, dap::ClientEvent)),
    IdleTimer,
    Redraw,
}

#[derive(Debug, Clone)]
pub enum ConfigEvent {
    Refresh,
    ThemeChanged,
}

enum ThemeAction {
    Set,
    Preview,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Action {
    Load,
    Replace,
    Split(tree::Direction),
}

impl Action {
    #[allow(non_upper_case_globals)]
    pub const HorizontalSplit: Self = Self::Split(tree::Direction::Down);
    #[allow(non_upper_case_globals)]
    pub const VerticalSplit: Self = Self::Split(tree::Direction::Right);

    /// Whether to align the view to the cursor after executing this action
    pub fn align_view(&self, view: &View, new_doc: DocumentId) -> bool {
        !matches!((self, view.doc == new_doc), (Action::Load, false))
    }
}

/// Error thrown on failed document closed
pub enum CloseError {
    /// Document doesn't exist
    DoesNotExist,
    /// Buffer is modified
    BufferModified(String),
    /// Document failed to save
    SaveError(anyhow::Error),
}

impl Editor {
    pub fn new(
        mut area: Rect,
        theme_loader: Arc<theme::Loader>,
        syn_loader: Arc<ArcSwap<syntax::Loader>>,
        config: Arc<dyn DynAccess<Config>>,
        mut handlers: Handlers,
        workspace_trust: WorkspaceTrust,
    ) -> Self {
        handlers.bind_document_hooks();
        let language_servers = crate::language_servers::Registry::new(syn_loader.clone());
        let conf = config.load();
        let auto_pairs = (&conf.auto_pairs).into();
        let (config_requests, config_events) = match handlers.config_requests.take() {
            Some(requests) => (requests, None),
            None => {
                let (requests, receiver) = ConfigRequests::channel();
                (requests, Some(receiver))
            }
        };

        // Initialize file watcher and diff providers
        let workspace = workspace::ResolvedWorkspace::current();
        let file_watcher = Watcher::new(&conf.files.watch, &workspace, handlers.callbacks.clone());
        let diff_providers = DiffProviderRegistry::with_workspace_trust(workspace_trust.clone());

        // The frontend refines this area with its remaining application chrome.
        area.height = area
            .height
            .saturating_sub(conf.command_line.reserved_height());

        Self {
            mode: Mode::Normal,
            tree: Tree::new(area, conf.splits.strategy),
            documents: Documents::new(),
            file_history: None,
            undo_store: None,
            writes: WriteQueue::default(),
            saves: crate::save::Operations::default(),
            activities: crate::activity::Activities::default(),
            file_operation: event::TaskController::default(),
            file_operation_revision: 0,
            theme: theme_loader.default_theme(),
            language_servers,
            diagnostics: LspDiagnostics::new(),
            file_reports: Default::default(),
            pull_diagnostics: Default::default(),
            diff_providers,
            debugger: crate::debugger::DebuggerState::default(),
            syn_loader,
            theme_loader,
            last_theme: None,
            snippets: crate::features::snippets::SnippetStore::default(),
            sidebar_open: false,
            plugins: Default::default(),
            quicklist: Quicklist::default(),
            registers: Registers::new(crate::clipboard::Clipboard::native(Box::new(
                arc_swap::access::Map::new(Arc::clone(&config), |config: &Config| {
                    &config.clipboard.provider
                }),
            ))),
            status_msg: None,
            autoinfo: None,
            idle_timer: Box::pin(sleep(conf.idle_timeout)),
            last_motion: None,
            last_inline_blame_show: None,
            last_cwd: None,
            config,
            auto_pairs,
            exit_code: 0,
            config_requests,
            config_events,
            handlers,
            file_watcher,
            dir_stack: VecDeque::with_capacity(DIR_STACK_CAP),
            workspace_trust,
            workspace,
        }
    }

    pub fn apply_motion<F: Fn(&mut Self) + 'static>(&mut self, motion: F) {
        motion(self);
        self.last_motion = Some(Box::new(motion));
    }

    pub fn repeat_last_motion(&mut self, count: usize) {
        if let Some(motion) = self.last_motion.take() {
            for _ in 0..count {
                motion(self);
            }
            self.last_motion = Some(motion);
        }
    }
    /// Current editing mode for the [`Editor`].
    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn config(&self) -> DynGuard<Config> {
        self.config.load()
    }

    pub fn clear_idle_timer(&mut self) {
        // equivalent to internal Instant::far_future() (30 years)
        self.idle_timer
            .as_mut()
            .reset(Instant::now() + Duration::from_secs(86400 * 365 * 30));
    }

    pub fn reset_idle_timer(&mut self) {
        let config = self.config();
        self.idle_timer
            .as_mut()
            .reset(Instant::now() + config.idle_timeout);
    }

    pub fn clear_status(&mut self) {
        self.status_msg = None;
    }

    #[inline]
    pub fn set_status<T: Into<Cow<'static, str>>>(&mut self, status: T) {
        let status = status.into();
        log::debug!("editor status: {}", status);
        self.status_msg = Some((status, Severity::Info));
    }

    #[cold]
    #[inline(never)]
    pub fn set_error<C, M>(&mut self, message: M)
    where
        C: Into<Cow<'static, str>>,
        M: FnOnce() -> C,
    {
        let error = message().into();
        log::debug!("editor error: {}", error);
        self.status_msg = Some((error, Severity::Error));
    }

    #[cold]
    #[inline(never)]
    pub fn set_warning<C, M>(&mut self, message: M)
    where
        C: Into<Cow<'static, str>>,
        M: FnOnce() -> C,
    {
        let warning = message().into();
        log::warn!("editor warning: {}", warning);
        self.status_msg = Some((warning, Severity::Warning));
    }

    #[inline]
    pub fn get_status(&self) -> Option<(&Cow<'static, str>, &Severity)> {
        self.status_msg.as_ref().map(|(status, sev)| (status, sev))
    }

    /// Returns true if the current status is an error
    #[inline]
    pub fn is_err(&self) -> bool {
        self.status_msg
            .as_ref()
            .map(|(_, sev)| *sev == Severity::Error)
            .unwrap_or(false)
    }

    pub fn unset_theme_preview(&mut self) -> anyhow::Result<()> {
        if let Some(last_theme) = self.last_theme.take() {
            self.set_theme(last_theme)?;
        }
        // None likely occurs when the user types ":theme" and then exits before previewing
        Ok(())
    }

    pub fn set_theme_preview(&mut self, theme: Theme) -> anyhow::Result<()> {
        self.set_theme_impl(theme, ThemeAction::Preview)
    }

    pub fn set_theme(&mut self, theme: Theme) -> anyhow::Result<()> {
        self.set_theme_impl(theme, ThemeAction::Set)
    }

    fn set_theme_impl(&mut self, theme: Theme, preview: ThemeAction) -> anyhow::Result<()> {
        // `ui.selection` is the only scope required to be able to render a theme.
        if theme.find_highlight_exact("ui.selection").is_none() {
            bail!("Invalid theme: `ui.selection` required");
        }

        let scopes = theme.scopes();
        (*self.syn_loader).load().set_scopes(scopes.to_vec());

        match preview {
            ThemeAction::Preview => {
                let last_theme = std::mem::replace(&mut self.theme, theme);
                // only insert on first preview: this will be the last theme the user has saved
                self.last_theme.get_or_insert(last_theme);
            }
            ThemeAction::Set => {
                self.last_theme = None;
                self.theme = theme;
            }
        }

        self._refresh();
        self.config_requests().send(ConfigEvent::ThemeChanged)?;

        Ok(())
    }

    fn _refresh(&mut self) {
        let config = self.config();

        // Reset the inlay hints annotations *before* updating the views, that way we ensure they
        // will disappear during the `.sync_change(doc)` call below.
        //
        // We can't simply check this config when rendering because inlay hints are only parts of
        // the possible annotations, and others could still be active, so we need to selectively
        // drop the inlay hints.
        if !config.lsp.inlay_hints.enable {
            for doc in self.documents_mut() {
                doc.reset_all_inlay_hints();
            }
        }

        for (view, _) in self.tree.views_mut() {
            let doc = doc_mut!(self, &view.doc);
            view.sync_changes(doc);
            view.gutters = config.gutters.clone();
            view.ensure_cursor_in_view(doc, config.scroll.padding)
        }
    }

    /// Apply one independent undoable edit to any open document, including hidden
    /// buffers. The expected version rejects asynchronous results built from stale
    /// text, even when an intervening edit preserved the document's length.
    /// Validation and empty edits leave pending typing groups untouched.
    pub fn apply_document_changes(
        &mut self,
        id: DocumentId,
        expected_version: i32,
        changes: &editor_core::ChangeSet,
    ) -> Result<(), crate::editing::EditError> {
        use crate::editing::EditError;

        let doc = self
            .documents
            .get_mut(&id)
            .ok_or(EditError::DocumentClosed(id))?;
        if doc.version() != expected_version {
            return Err(EditError::DocumentChanged {
                expected: expected_version,
                actual: doc.version(),
            });
        }
        doc.validate_changes(changes)?;
        if changes.is_empty() {
            return Ok(());
        }
        doc.commit_changes();
        self.sync_document_views(id);
        let doc = self.documents.get_mut(&id).unwrap();
        doc.apply(changes)?;
        doc.commit_changes();
        self.sync_document_views(id);
        Ok(())
    }

    /// Synchronize each displaying split through the document's committed history.
    pub(crate) fn sync_document_views(&mut self, id: DocumentId) {
        let Some(doc) = self.documents.get_mut(&id) else {
            return;
        };
        for (view, _) in self.tree.views_mut() {
            if view.doc == id {
                view.sync_changes(doc);
            }
        }
    }

    pub fn save<P: Into<PathBuf>>(
        &mut self,
        doc_id: DocumentId,
        path: Option<P>,
        force: bool,
    ) -> anyhow::Result<()> {
        self.save_with_activity(doc_id, path.map(Into::into), force, None)
    }

    pub(crate) fn save_with_activity(
        &mut self,
        doc_id: DocumentId,
        path: Option<PathBuf>,
        force: bool,
        activity: Option<crate::activity::ActivityGuard>,
    ) -> anyhow::Result<()> {
        let target = path
            .as_deref()
            .or_else(|| self.document(doc_id).and_then(|doc| doc.path()));
        anyhow::ensure!(
            !target.is_some_and(|path| self.file_writes_blocked(path)),
            "File is being changed by another operation; try saving again when it finishes"
        );
        let undo_store = self.undo_store.clone();
        let doc = doc_mut!(self, &doc_id);
        let undo = undo_store.and_then(|store| Some((store, doc.buffer.undo_snapshot()?)));
        // the path that will be written: the override, else the document's own path
        let save_path = path.clone().or_else(|| doc.path().map(ToOwned::to_owned));
        // Save-as completion can change the document's identity too. Reserve
        // both its current path and the actual write destination until completion.
        let paths = doc
            .path()
            .into_iter()
            .map(ToOwned::to_owned)
            .chain(save_path.iter().cloned())
            .flat_map(|path| {
                [
                    stdx::path::canonicalize(&path),
                    stdx::path::canonicalize_existing(&path),
                ]
            })
            .collect();
        let created = save_path.as_ref().is_some_and(|path| !path.exists());
        let doc_save_future = doc.save(path, force)?;

        // When a file is written to, notify the file event handler, unless the
        // watcher already covers it, in which case filesentry reports the write.
        let handler = self.language_servers.file_event_handler.clone();
        let watched = save_path
            .as_deref()
            .is_some_and(|path| self.file_watcher.is_watching(path));
        let future = async move {
            let _activity = activity;
            let res = doc_save_future.await;
            if let (Ok(event), Some((store, history))) = (&res, undo) {
                let path = event.path.clone();
                let text = event.text.clone();
                let time = event.save_time;
                let _ =
                    tokio::task::spawn_blocking(move || store.write(&path, &text, time, history))
                        .await;
            }
            if !watched && let Ok(event) = &res {
                handler.file_changed(
                    event.path.clone(),
                    if created {
                        lsp::FileChangeType::CREATED
                    } else {
                        lsp::FileChangeType::CHANGED
                    },
                );
            }
            res
        };

        self.writes.enqueue(doc_id, paths, future)
    }

    /// Whether accepted saves or writes still await completion in the event loop or a flush.
    pub fn has_pending_writes(&self) -> bool {
        self.writes.has_pending() || self.saves.has_pending()
    }

    pub fn block_file_writes(
        &mut self,
        paths: Vec<PathBuf>,
    ) -> anyhow::Result<crate::save::FileWriteBlock> {
        self.writes.block(paths)
    }

    pub fn file_writes_blocked(&self, path: &Path) -> bool {
        self.writes.is_blocked(path)
    }

    pub fn resize(&mut self, area: Rect) {
        if self.tree.resize(area) {
            self._refresh();
        };
    }

    pub fn focus(&mut self, view_id: ViewId) {
        if self.tree.focus() == view_id {
            return;
        }

        // Reset mode to normal and ensure any pending changes are committed in the old document.
        self.enter_normal_mode();
        self.commit_changes();
        self.ensure_cursor_in_view(view_id);
        // Update jumplist selections with new document changes.
        for (view, _focused) in self.tree.views_mut() {
            let doc = doc_mut!(self, &view.doc);
            view.sync_changes(doc);
        }

        let prev_id = self.tree.focus();
        self.remember_file_position(self.tree.get(prev_id).document_id(), prev_id);
        self.tree.set_focus(view_id);
        doc_mut!(self).mark_as_focused();

        let focus_lost = self.tree.get(prev_id).doc;
        self.events()
            .clone()
            .dispatch(DocumentFocusLost {
                editor: self,
                doc: focus_lost,
                view: prev_id,
            })
            .report_to(self.status_sender());
    }

    pub fn focus_next(&mut self) {
        self.focus(self.tree.next());
    }

    pub fn focus_prev(&mut self) {
        self.focus(self.tree.prev());
    }

    pub fn focus_direction(&mut self, direction: tree::Direction) {
        let current_view = self.tree.focus();
        if let Some(id) = self.tree.find_split_in_direction(current_view, direction) {
            self.focus(id)
        }
    }

    pub fn swap_split_in_direction(&mut self, direction: tree::Direction) {
        self.tree.swap_split_in_direction(direction);
    }

    pub fn transpose_view(&mut self) {
        self.tree.transpose();
    }

    /// Grow (positive `delta`) or shrink the focused split by `delta` cells.
    pub fn resize_view(&mut self, dimension: tree::Dimension, delta: isize) {
        if self.tree.resize_focus(dimension, delta) {
            self._refresh();
        }
    }

    /// Resize toward a neighboring split, or inward at the edge of the layout.
    pub fn resize_view_direction(&mut self, direction: tree::Direction, cells: usize) {
        if self.tree.resize_focus_direction(direction, cells) {
            self._refresh();
        }
    }

    /// Restore split proportions after cancelling an interactive resize.
    pub fn restore_split_sizes(&mut self, sizes: tree::SplitSizes) {
        self.tree.restore_split_sizes(sizes);
        self._refresh();
    }

    /// Give all splits equal sizes again.
    pub fn equalize_views(&mut self) {
        self.tree.equalize();
        self._refresh();
    }

    pub fn should_close(&self) -> bool {
        self.tree.is_empty()
    }

    pub fn ensure_cursor_in_view(&mut self, id: ViewId) {
        let config = self.config();
        let view = self.tree.get(id);
        let doc = doc_mut!(self, &view.doc);
        view.ensure_cursor_in_view(doc, config.scroll.padding)
    }

    /// Gets the primary cursor position in screen coordinates,
    /// or `None` if the primary cursor is not visible on screen.
    pub fn cursor(&self) -> (Option<DisplayPosition>, CursorKind) {
        let config = self.config();
        let (view, doc) = current_ref!(self);
        let doc = self.completion_presentation(doc);
        let text = doc.text().slice(..);
        let cursor = doc.selection(view.id).primary().cursor(text);
        let layout = view.layout_presented(doc, None);
        if let Some(mut pos) = layout.display_position_at_pos(cursor) {
            let inner = layout.viewport;
            pos.col += inner.x as usize;
            pos.row += inner.y as usize;
            let cursorkind = self.mode.cursor_shape(&config.cursor.shape);
            (Some(pos), cursorkind)
        } else {
            (None, CursorKind::default())
        }
    }

    /// Closes language servers with timeout. The default timeout is 10000 ms, use
    /// `timeout` parameter to override this.
    pub async fn close_language_servers(&self, timeout: Option<u64>) {
        // Remove all language servers from the file event handler.
        // Note: this is non-blocking.
        for client in self.language_servers.iter_clients() {
            self.language_servers
                .file_event_handler
                .remove_client(client.id());
        }

        // Enqueue shutdown+exit for every server (non-blocking fire-and-forget).
        for client in self.language_servers.iter_clients() {
            client.force_shutdown();
        }

        // Wait until shutdown+exit have actually been written to each server's stdin
        // before the runtime (and the pipes) are torn down, so well-behaved servers
        // can act on `exit` before kill_on_drop reaps them. This waits only on our
        // own outbound write -- not on any server response -- so a slow server (e.g.
        // gopls flushing logs) doesn't delay it. Capped so a wedged write can't hang
        // the quit.
        let cap = Duration::from_millis(timeout.unwrap_or(1000));
        let _ = tokio::time::timeout(cap, async {
            for client in self.language_servers.iter_clients() {
                client.wait_shutdown_flushed().await;
            }
        })
        .await;
    }

    pub(crate) fn present(&self, update: impl FnOnce(&mut crate::presentation::Pending)) {
        self.handlers.presentations.with(update);
        self.redraw().request();
    }

    fn next_presentation(&mut self) -> Option<EditorEvent> {
        while let Some(update) = self.handlers.presentations.next() {
            match &update {
                EditorEvent::ReloadConfirmation(request) if !request.is_current(self) => {
                    request.discard_stale(self)
                }
                EditorEvent::WorkspaceTrust(request) if !request.is_current(self) => {
                    crate::features::workspace_trust::dismiss_request(self, request)
                }
                EditorEvent::WorkspaceEditConfirmation(request) if !request.is_current(self) => {
                    request.resolve(self, false);
                }
                _ => return Some(update),
            }
        }
        None
    }

    pub async fn wait_event(&mut self) -> EditorEvent {
        self.dispatch_plugin_events();
        if let Some(update) = crate::features::blame::next_update(self) {
            return EditorEvent::BlameDetails(update);
        }
        if let Some(update) = self.next_presentation() {
            return update;
        }
        let redraw = self.redraw().clone();
        // the loop only runs once or twice and would be better implemented with a recursion + const generic
        // however due to limitations with async functions that can not be implemented right now
        loop {
            tokio::select! {
                biased;

                Some(completion) = crate::save::next(&mut self.writes, &mut self.saves) => {
                    return match self.advance_save(completion) {
                        Some(event) => EditorEvent::DocumentSaved(event),
                        None => EditorEvent::Redraw,
                    }
                }
                Some(config_event) = async { self.config_events.as_mut()?.recv().await } => {
                    return EditorEvent::ConfigEvent(config_event)
                }
                Some(message) = self.handlers.status_messages.recv() => {
                    let severity = match message.severity {
                        event::status::Severity::Hint => Severity::Hint,
                        event::status::Severity::Info => Severity::Info,
                        event::status::Severity::Warning => Severity::Warning,
                        event::status::Severity::Error => Severity::Error,
                    };
                    self.status_msg = Some((message.message, severity));
                    redraw.request();
                }
                Some(message) = self.language_servers.incoming.next() => {
                    return EditorEvent::LanguageServerMessage(message)
                }
                Some(event) = self.debugger.incoming.next() => {
                    return EditorEvent::DebuggerEvent(event)
                }

                _ = redraw.requested() => return EditorEvent::Redraw,
                _ = &mut self.idle_timer  => {
                    return EditorEvent::IdleTimer
                }
            }
        }
    }

    /// Consume requests represented by this frame; requests raised while drawing
    /// remain pending for the next turn.
    pub fn begin_frame(&mut self) {
        self.redraw().start_frame();
    }

    /// The shared successful-write completion path, including write-and-quit.
    /// The event describes the written text, not edits made after submission.
    pub fn complete_document_write(&mut self, event: &crate::document::DocumentSavedEvent) {
        if let Some(doc) = self.document_mut(event.doc_id) {
            log::debug!(
                "document {:?} saved with revision {}",
                doc.path(),
                event.revision
            );
            doc.set_last_saved_revision(event.revision, event.save_time);
            self.set_doc_path(event.doc_id, &event.path);
            if let Some(doc) = self.document_mut(event.doc_id) {
                doc.breakpoint_saved_text = Some(event.text.clone());
            }
            if self
                .document(event.doc_id)
                .is_some_and(|doc| doc.text() == &event.text)
            {
                self.debugger_source_saved(&event.path);
            }
        } else {
            self.debugger_closed_source_written(event);
        }
        if let Some(reservation) = &event.reservation {
            reservation.release();
        }
        self.events()
            .clone()
            .dispatch(crate::events::DocumentDidSave {
                editor: self,
                write: event,
            })
            .report_to(self.status_sender());
    }

    /// Debugger sessions and breakpoints owned by this editor.
    pub fn debugger(&self) -> &crate::debugger::DebuggerState {
        &self.debugger
    }

    /// Change debugger state through its session and breakpoint operations.
    pub fn debugger_mut(&mut self) -> &mut crate::debugger::DebuggerState {
        &mut self.debugger
    }

    pub fn current_stack_frame(&self) -> Option<&dap::StackFrame> {
        self.debugger.current_stack_frame()
    }

    /// Include the workspace and repositories for every open document, including linked worktrees.
    pub fn refresh_vcs_watches(&mut self) {
        use crate::file_watcher::Demand;
        let watch_vcs = self.config().files.watch.watch_vcs;
        let mut repositories = Vec::new();
        if watch_vcs {
            let root = self.workspace.root();
            let trusted = self
                .workspace_trust
                .query(root, workspace::trust::TrustQuery::Git)
                .is_trusted();
            repositories.push((root.to_owned(), trusted));
        }
        let documents = self
            .documents
            .values()
            .map(|doc| {
                let review = doc.review().filter(|review| review.is_live());
                let mut demand = Demand::default();
                if let Some(parent) = review.and_then(|review| review.path().parent()) {
                    demand.roots.push(parent.to_owned());
                }
                if watch_vcs
                    && let Some(path) = doc
                        .path()
                        .or_else(|| review.map(|review| review.path()))
                        .and_then(|path| path.parent())
                {
                    let root = doc
                        .review()
                        .map_or_else(|| doc.workspace_root(), |review| review.workspace());
                    let trusted = self
                        .workspace_trust
                        .query(root, workspace::trust::TrustQuery::Git)
                        .is_trusted();
                    repositories.push((path.to_owned(), trusted));
                }
                (doc.id(), demand)
            })
            .filter(|(_, demand)| !demand.is_empty())
            .collect();
        let watches = self.diff_providers.repository_watches_for_paths(
            repositories
                .iter()
                .map(|(path, trusted)| (path.as_path(), *trusted)),
        );
        let workspace = Demand {
            metadata: watches.paths,
            files: watches.files,
            ..Demand::default()
        };
        self.file_watcher.set_document_demands(workspace, documents);
    }

    /// The frontend destination bound to this editor during construction.
    /// Redraw destination shared by this editor's frontend and background services.
    pub fn redraw(&self) -> &event::Redraw {
        self.handlers.callbacks.redraw()
    }

    pub fn status_sender(&self) -> &event::status::StatusSender {
        &self.handlers.status
    }

    pub fn callback_sender(&self) -> &crate::callbacks::EditorCallbackSender {
        &self.handlers.callbacks
    }

    pub fn workspace(&self) -> &workspace::ResolvedWorkspace {
        &self.workspace
    }

    pub fn set_cwd(&mut self, path: &Path) -> std::io::Result<()> {
        self.last_cwd = stdx::env::set_current_working_dir(path)?;
        self.clear_doc_relative_paths();
        let was_trusted = self.workspace_plugins_trusted();
        self.update_plugin_workspace(workspace::ResolvedWorkspace::current(), was_trusted);
        self.file_watcher
            .reload(&self.config().files.watch.clone(), &self.workspace);
        self.refresh_vcs_watches();
        Ok(())
    }

    pub fn get_last_cwd(&mut self) -> Option<&Path> {
        self.last_cwd.as_deref()
    }

    pub fn replace_quicklist(&mut self, entries: Vec<QuicklistEntry>) {
        self.quicklist.replace(entries);
    }

    /// Appends one quicklist entry per selection, in document order.
    pub fn add_to_quicklist(&mut self, view_id: ViewId) {
        let view = self.tree.get(view_id);
        let doc = &self.documents[&view.doc];
        let target = doc.path().map_or_else(
            || QuicklistTarget::Document(doc.id()),
            |path| QuicklistTarget::Path(path.to_owned()),
        );
        for &range in doc.selection(view_id) {
            self.quicklist.push(QuicklistEntry {
                target: target.clone(),
                position: QuicklistPosition::Selection(range.into()),
            });
        }
    }

    pub fn jump_next_quicklist(&mut self, view_id: ViewId, count: usize, same_file: bool) -> bool {
        self.jump_quicklist(view_id, Direction::Forward, count, same_file)
    }

    pub fn jump_prev_quicklist(&mut self, view_id: ViewId, count: usize, same_file: bool) -> bool {
        self.jump_quicklist(view_id, Direction::Backward, count, same_file)
    }

    pub fn jump_forward(&mut self, view_id: ViewId, count: usize) {
        if let Some((doc_id, selection)) = view_mut!(self, view_id)
            .jumps
            .forward(count, &self.documents)
            .cloned()
        {
            self.jump_to(view_id, doc_id, selection);
        }
    }

    pub fn jump_backward(&mut self, view_id: ViewId, count: usize) {
        let view = view_mut!(self, view_id);
        let doc = &self.documents[&view.doc];
        if let Some((doc_id, selection)) = view
            .jumps
            .backward(view_id, doc, count, &self.documents)
            .cloned()
        {
            self.jump_to(view_id, doc_id, selection);
        }
    }

    fn jump_to(&mut self, view_id: ViewId, dest_doc_id: DocumentId, selection: Selection) {
        let view = view_mut!(self, view_id);
        let old_doc_id = view.doc;
        if old_doc_id != dest_doc_id {
            self.replace_document_in_view(view_id, dest_doc_id);
            self.events()
                .clone()
                .dispatch(DocumentFocusLost {
                    editor: self,
                    doc: old_doc_id,
                    view: view_id,
                })
                .report_to(self.status_sender());
        }
        let view = self.tree.get(view_id);
        let doc = doc_mut!(self, &view.doc);
        doc.set_selection(view_id, selection);
        view.ensure_cursor_in_view_center(doc, self.config.load().scroll.padding);
    }

    fn jump_quicklist(
        &mut self,
        view_id: ViewId,
        direction: Direction,
        count: usize,
        same_file: bool,
    ) -> bool {
        let current_doc_id = self.tree.get(view_id).doc;
        let current_path = if same_file {
            self.documents
                .get(&current_doc_id)
                .and_then(|doc| doc.path())
        } else {
            None
        };

        let matched = match direction {
            Direction::Forward => {
                self.quicklist
                    .next_entry(count, current_doc_id, current_path, same_file)
            }
            Direction::Backward => {
                self.quicklist
                    .prev_entry(count, current_doc_id, current_path, same_file)
            }
        };

        let Some(QuicklistMatch { index, entry }) = matched else {
            return false;
        };

        if self.activate_quicklist_entry(view_id, &entry.clone(), Action::Replace) {
            self.quicklist.set_current(Some(index));
            true
        } else {
            false
        }
    }

    pub fn activate_quicklist_entry(
        &mut self,
        view_id: ViewId,
        entry: &QuicklistEntry,
        action: Action,
    ) -> bool {
        let doc_id = match &entry.target {
            QuicklistTarget::Path(path) => match self.open(path, action) {
                Ok(id) => id,
                Err(err) => {
                    self.set_error(|| {
                        format!("failed to open quicklist entry '{}': {err}", path.display())
                    });
                    return false;
                }
            },
            QuicklistTarget::Document(doc_id) => {
                if !self.documents.contains_key(doc_id) {
                    self.set_error(|| "The quicklist entry no longer points to an open document.");
                    return false;
                }
                self.switch(*doc_id, action);
                *doc_id
            }
        };

        let doc = doc_mut!(self, &doc_id);
        let text = doc.text();
        let selection = match &entry.position {
            QuicklistPosition::None => return true,
            QuicklistPosition::Selection(selection) => {
                crate::quicklist::clamp_selection(selection, text.slice(..))
            }
            QuicklistPosition::LineRange { start, end } => {
                if *start >= text.len_lines(stdx::rope::LINE_TYPE) {
                    self.set_error(|| {
                        "The quicklist entry no longer points to a valid line in the file."
                    });
                    return false;
                }
                Selection::single(
                    text.line_to_char_idx(*start),
                    text.line_to_char_idx(
                        end.saturating_add(1)
                            .min(text.len_lines(stdx::rope::LINE_TYPE)),
                    ),
                )
            }
            QuicklistPosition::Point { line, column } => {
                if *line >= text.len_lines(stdx::rope::LINE_TYPE) {
                    self.set_error(|| {
                        "The quicklist entry no longer points to a valid line in the file."
                    });
                    return false;
                }
                Selection::point(editor_core::pos_at_coords(
                    text.slice(..),
                    editor_core::Position::new(*line, *column),
                    true,
                ))
            }
            QuicklistPosition::LineColRange {
                start_line,
                start_col,
                end_line,
                end_col,
            } => {
                if *start_line >= text.len_lines(stdx::rope::LINE_TYPE)
                    || *end_line >= text.len_lines(stdx::rope::LINE_TYPE)
                {
                    self.set_error(|| {
                        "The quicklist entry no longer points to a valid location in the file."
                    });
                    return false;
                }
                let position = |line, column| {
                    text.line_to_char_idx(line).saturating_add(column).min(
                        editor_core::line_ending::line_end_char_index(&text.slice(..), line),
                    )
                };
                let selection = Selection::single(
                    position(*start_line, *start_col),
                    position(*end_line, *end_col),
                );
                crate::quicklist::clamp_selection(&selection, text.slice(..))
            }
            QuicklistPosition::LspRange {
                range,
                offset_encoding,
            } => {
                let Some(range) = lsp_range_to_range(text, *range, *offset_encoding) else {
                    self.set_error(|| {
                        "The quicklist entry no longer points to a valid location in the file."
                    });
                    return false;
                };
                Selection::single(range.head, range.anchor)
            }
        };
        let scrolloff = self.config.load().scroll.padding;
        let target_view_id = match action {
            Action::Replace | Action::Load => view_id,
            Action::Split(_) => self.tree.focus(),
        };
        let view = view_mut!(self, target_view_id);
        let doc = doc_mut!(self, &doc_id);
        doc.set_selection(view.id, selection);
        if action.align_view(view, doc.id()) {
            view.ensure_cursor_in_view_center(doc, scrolloff);
        }
        true
    }
}
