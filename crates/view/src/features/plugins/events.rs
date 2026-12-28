//! Queue hooks and check that their editor targets are current before applying results.

use std::{collections::VecDeque, path::PathBuf, sync::Arc};

use plugins::{Hook, PluginEvent};

use super::Editor;
use crate::{
    callbacks::CallbackOutcome,
    events::{DocumentDidOpen, DocumentDidSave},
    DocumentId,
};

/// Document-only events cannot borrow the editor. Drain them once per editor turn.
#[derive(Clone, Default)]
pub(crate) struct Changes(Arc<std::sync::Mutex<VecDeque<(DocumentId, PluginEvent)>>>);

impl Changes {
    fn push(&self, id: DocumentId, event: PluginEvent) {
        let mut queue = self.0.lock().unwrap();
        if !queue.contains(&(id, event)) {
            if queue.len() == MAX_PENDING_EVENTS {
                queue.pop_front();
            }
            queue.push_back((id, event));
        }
    }
}

pub(crate) fn register_hooks(events: &event::EventHub) -> Changes {
    use crate::events::{
        ConfigDidChange, DocumentDidChange, DocumentDidClose, InputApplied, ModeDidChange,
        SelectionDidChange,
    };
    let changes = Changes::default();
    let pending = changes.clone();
    event::register_hook!(events => move |event: &mut DocumentDidChange<'_>| {
        event.doc.clear_plugin_content(None);
        pending.push(event.doc.id(), PluginEvent::DocumentChange);
        Ok(())
    });
    let pending = changes.clone();
    event::register_hook!(events => move |event: &mut SelectionDidChange<'_>| {
        pending.push(event.doc.id(), PluginEvent::SelectionChange);
        Ok(())
    });
    event::register_hook!(events => move |event: &mut DocumentDidClose<'_>| {
        event.editor.queue_closed_document(&event.doc);
        Ok(())
    });
    event::register_hook!(events => move |event: &mut ModeDidChange<'_>| {
        event.editor.queue_focused_event(PluginEvent::ModeChange);
        Ok(())
    });
    event::register_hook!(events => move |event: &mut InputApplied<'_>| {
        event.editor.plugins.events.active = true;
        Ok(())
    });
    event::register_hook!(events => move |event: &mut ConfigDidChange<'_>| {
        event.editor.queue_workspace_event(PluginEvent::ConfigChange, None, None);
        // Reloading language settings (including after a trust change) drops
        // cached links and objects even when the language name stays the same.
        event.editor.refresh_open_plugin_providers(None);
        Ok(())
    });

    event::register_hook!(events => move |event: &mut crate::events::DocumentLanguageDidChange<'_>| {
        event.editor.refresh_plugin_providers(event.doc,None);
        Ok(())
    });
    event::register_hook!(events => move |event: &mut DocumentDidOpen<'_>| {
        event.editor.refresh_plugin_providers(event.doc,None);
        event.editor.queue_plugin_event(event.doc, PluginEvent::DocumentOpen, None);
        Ok(())
    });
    event::register_hook!(events => move |event: &mut DocumentDidSave<'_>| {
        let write = event.write;
        // A save may finish after another edit or after the document was closed.
        if event.editor.document(write.doc_id).is_some_and(|doc| doc.text() == &write.text) {
            // The path and modified flag can change without a new text revision.
            event.editor.refresh_plugin_providers(write.doc_id, None);
            event.editor.queue_plugin_event(write.doc_id, PluginEvent::PostSave, None);
        }
        Ok(())
    });
    changes
}

const MAX_PENDING_EVENTS: usize = 32;

/// Keep the newest pending event per hook, event kind, and target.
#[derive(Default)]
pub(super) struct PendingEvents {
    timers: std::collections::BTreeMap<String, event::TaskController>,
    focused: Option<DocumentId>,
    active: bool,
    queue: VecDeque<Pending>,
    workspace: Arc<()>,
}

enum Origin {
    Document {
        id: DocumentId,
        version: i32,
        path: Option<PathBuf>,
    },
    Closed(DocumentId, Option<Box<plugins::DocumentContext>>, PathBuf),
    Workspace(Arc<()>, Option<PathBuf>),
}

impl Origin {
    fn document(&self) -> Option<DocumentId> {
        match self {
            Self::Document { id, .. } => Some(*id),
            Self::Closed(..) | Self::Workspace(..) => None,
        }
    }

    fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Document { id, .. }, Self::Document { id: other, .. }) => id == other,
            (Self::Closed(id, ..), Self::Closed(other, ..)) => id == other,
            (Self::Workspace(workspace, _), Self::Workspace(other, _)) => {
                Arc::ptr_eq(workspace, other)
            }
            _ => false,
        }
    }
}

struct Pending {
    origin: Origin,
    name: String,
    hook: Arc<Hook>,
    event: Option<PluginEvent>,
}

impl PendingEvents {
    pub(super) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub(super) fn clear(&mut self, package: Option<&str>) {
        super::clear_registrations(&mut self.timers, package);
        self.queue.retain(|pending| {
            package.is_some_and(|id| !plugins::belongs_to_package(&pending.name, id))
        });
    }

    /// Invalidate queued and in-flight workspace hooks by replacing their shared identity.
    pub(super) fn reset_workspace(&mut self) {
        self.timers.clear();
        self.workspace = Arc::default();
        self.queue
            .retain(|pending| pending.origin.document().is_some());
    }

    fn push(&mut self, pending: Pending) {
        self.queue.retain(|older| {
            !older.origin.same_target(&pending.origin)
                || older.event != pending.event
                || older.name != pending.name
        });
        if self.queue.len() == MAX_PENDING_EVENTS {
            self.queue.pop_front();
        }
        self.queue.push_back(pending);
    }
}

impl Pending {
    /// An event belongs to the hook registration and target that existed when it was queued.
    fn is_current(&self, editor: &Editor) -> bool {
        editor
            .plugin_hooks()
            .get(&self.name)
            .is_some_and(|hook| Arc::ptr_eq(hook, &self.hook))
            && match &self.origin {
                Origin::Document { id, version, path } => editor.document(*id).is_some_and(|doc| {
                    doc.version() == *version
                        && doc.path() == path.as_deref()
                        && self.hook.matches_language(doc.language_name())
                }),
                Origin::Closed(..) => true,
                Origin::Workspace(workspace, _) => {
                    Arc::ptr_eq(workspace, &editor.plugins.events.workspace)
                }
            }
    }

    fn start(mut self, editor: &mut Editor) -> anyhow::Result<()> {
        let callbacks = editor.callback_sender().clone();
        let mut task =
            editor.prepare_plugin_hook(self.name.clone(), self.origin.document(), self.event)?;
        match &mut self.origin {
            Origin::Closed(_, context, workspace) => {
                task.document = context.take().map(|doc| *doc);
                task.target.workspace = workspace.clone();
            }
            Origin::Workspace(_, Some(previous)) => task.target.workspace = previous.clone(),
            _ => (),
        }
        tokio::spawn(async move {
            let finished = task.run().await;
            callbacks
                .send(move |editor| self.finish(editor, finished))
                .await;
        });
        Ok(())
    }

    fn finish(self, editor: &mut Editor, finished: super::FinishedPlugin) -> CallbackOutcome {
        if self.is_current(editor) {
            match editor.finish_plugin_hook(finished, self.origin.document()) {
                Ok(true) => return CallbackOutcome::Redraw,
                Ok(false) => (),
                Err(error) => log::warn!("Plugin hook '{}': {error:#}", self.name),
            }
        }
        CallbackOutcome::None
    }
}

impl Editor {
    fn queue_closed_document(&mut self, doc: &crate::Document) {
        let hooks = self.plugin_hooks().clone();
        for (name, hook) in hooks.iter().filter(|(_, hook)| {
            hook.events.contains(&PluginEvent::DocumentClose)
                && hook.matches_language(doc.language_name())
        }) {
            let context = doc.plugin_document(doc.text(), None);
            self.plugins.events.push(Pending {
                origin: Origin::Closed(
                    doc.id(),
                    Some(Box::new(context)),
                    doc.workspace_root().to_owned(),
                ),
                name: name.clone(),
                hook: hook.clone(),
                event: Some(PluginEvent::DocumentClose),
            });
        }
    }

    /// Refresh document data without replaying hooks that may start tools.
    pub(super) fn refresh_open_plugin_providers(&mut self, package: Option<&str>) {
        if self.plugin_providers().is_empty() {
            return;
        }
        let documents: Vec<_> = self.documents().map(|doc| doc.id()).collect();
        for document in documents {
            self.refresh_plugin_providers(document, package);
        }
    }

    /// Refresh open files after startup or a successful reload.
    pub(super) fn queue_open_documents(&mut self, package: Option<&str>) {
        self.refresh_open_plugin_providers(package);
        if self.plugin_hooks().is_empty() {
            return;
        }
        let documents: Vec<_> = self.documents().map(|doc| doc.id()).collect();
        for document in documents {
            self.queue_plugin_event(document, PluginEvent::DocumentOpen, package);
        }
    }

    /// Queue matching hooks for a file-backed document at its current version.
    fn queue_plugin_event(
        &mut self,
        document: DocumentId,
        event: PluginEvent,
        package: Option<&str>,
    ) {
        let Some(doc) = self.document(document) else {
            return;
        };
        if doc.path().is_none()
            && matches!(event, PluginEvent::DocumentOpen | PluginEvent::PostSave)
        {
            return;
        }
        if !self
            .plugin_hooks()
            .values()
            .any(|hook| hook.events.contains(&event))
        {
            return;
        }
        let hooks = self.plugin_hooks().clone();
        let version = doc.version();
        let language = doc.language_name().map(str::to_owned);
        let path = doc.path().map(ToOwned::to_owned);
        for (name, hook) in hooks.iter().filter(|(name, hook)| {
            hook.events.contains(&event)
                && hook.matches_language(language.as_deref())
                && package.is_none_or(|id| plugins::belongs_to_package(name, id))
        }) {
            self.plugins.events.push(Pending {
                origin: Origin::Document {
                    id: document,
                    version,
                    path: path.clone(),
                },
                name: name.clone(),
                hook: hook.clone(),
                event: Some(event),
            });
        }
    }

    /// Queue workspace-open hooks for the selected package or all live packages.
    pub(super) fn queue_workspace_plugin_hooks(&mut self, package: Option<&str>) {
        self.queue_workspace_event(PluginEvent::WorkspaceOpen, package, None);
        let hooks = self.plugin_hooks().clone();
        for (name, hook) in hooks.iter() {
            if let Some(interval) = hook.interval()
                && package.is_none_or(|id| plugins::belongs_to_package(name, id))
            {
                self.start_plugin_timer(name.clone(), hook.clone(), interval);
            }
        }
    }

    fn start_plugin_timer(&mut self, name: String, hook: Arc<Hook>, interval: std::time::Duration) {
        let events = &mut self.plugins.events;
        let cancel = events.timers.entry(name.clone()).or_default().restart();
        let workspace = events.workspace.clone();
        let callbacks = self.callback_sender().clone();
        tokio::spawn(async move {
            let ticks = async {
                loop {
                    tokio::time::sleep(interval).await;
                    let pending = Pending {
                        origin: Origin::Workspace(workspace.clone(), None),
                        name: name.clone(),
                        hook: hook.clone(),
                        event: None,
                    };
                    callbacks
                        .send(move |editor| {
                            if pending.is_current(editor) {
                                editor.plugins.events.push(pending);
                            }
                            CallbackOutcome::None
                        })
                        .await;
                }
            };
            event::cancelable_future(ticks, cancel).await;
        });
    }

    /// Reuse native watch filters and coalesce each batch by subscription.
    pub(crate) fn queue_plugin_file_events(&mut self, events: &crate::file_watcher::Events) {
        use crate::file_watcher::EventType;
        if !self
            .plugin_hooks()
            .values()
            .any(|hook| hook.files.is_some())
            || !self.workspace_plugins_trusted()
        {
            return;
        }
        let root = stdx::path::canonicalize_existing(self.workspace.root());
        let hooks = self.plugin_hooks().clone();
        for (name, hook) in hooks.iter() {
            let Some(matcher) = &hook.files else { continue };
            if events.iter().any(|event| {
                !matches!(event.ty, EventType::Tempfile)
                    && event
                        .path
                        .as_std_path()
                        .strip_prefix(&root)
                        .is_ok_and(|path| matcher.is_match(path))
            }) {
                self.plugins.events.push(Pending {
                    origin: Origin::Workspace(self.plugins.events.workspace.clone(), None),
                    name: name.clone(),
                    hook: hook.clone(),
                    event: Some(PluginEvent::FilesChanged),
                });
            }
        }
    }

    pub(super) fn queue_workspace_event(
        &mut self,
        event: PluginEvent,
        package: Option<&str>,
        previous: Option<PathBuf>,
    ) {
        let hooks = self.plugin_hooks().clone();
        for (name, hook) in hooks.iter().filter(|(name, hook)| {
            hook.events.contains(&event)
                && package.is_none_or(|id| plugins::belongs_to_package(name, id))
        }) {
            self.plugins.events.push(Pending {
                origin: Origin::Workspace(self.plugins.events.workspace.clone(), previous.clone()),
                name: name.clone(),
                hook: hook.clone(),
                event: Some(event),
            });
        }
    }

    fn queue_focused_event(&mut self, event: PluginEvent) {
        if let Some(view) = self.tree.try_get(self.tree.focus()) {
            self.queue_plugin_event(view.document_id(), event, None);
        }
    }

    /// The editor idle timer already debounces input. Fire only once per burst.
    pub fn plugin_idle(&mut self) {
        if std::mem::take(&mut self.plugins.events.active) {
            self.queue_focused_event(PluginEvent::Idle);
        }
    }

    /// Start ready hooks and leave busy packages in the queue for the next event-loop pass.
    pub(crate) fn dispatch_plugin_events(&mut self) {
        let changes = std::mem::take(&mut *self.handlers.plugin_changes.0.lock().unwrap());
        for &(id, event) in &changes {
            if event == PluginEvent::DocumentChange {
                self.refresh_plugin_providers(id, None);
            }
        }
        if self.plugin_hooks().is_empty() {
            return;
        }
        let focused = self
            .tree
            .try_get(self.tree.focus())
            .map(|view| view.document_id());
        if self.plugins.events.focused != focused {
            if let Some(previous) = self.plugins.events.focused {
                self.queue_plugin_event(previous, PluginEvent::FocusLost, None);
            }
            self.plugins.events.focused = focused;
            self.queue_focused_event(PluginEvent::FocusGained);
            self.plugins.events.active = true;
        }
        for (id, event) in changes {
            self.queue_plugin_event(id, event, None);
            self.plugins.events.active = true;
        }

        for _ in 0..self.plugins.events.queue.len() {
            let Some(pending) = self.plugins.events.queue.pop_front() else {
                break;
            };
            if !pending.is_current(self) {
                continue;
            }
            if self.plugins.registry.can_prepare(&pending.name) {
                if let Err(error) = pending.start(self) {
                    log::debug!("Skipping plugin event: {error:#}");
                }
            } else {
                self.plugins.events.queue.push_back(pending);
            }
        }
    }
}
