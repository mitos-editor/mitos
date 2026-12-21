//! Queue hooks and check that their editor targets are current before applying results.

use std::{collections::VecDeque, path::PathBuf, sync::Arc};

use plugins::{Hook, PluginEvent};

use super::Editor;
use crate::{
    callbacks::CallbackOutcome,
    events::{DocumentDidOpen, DocumentDidSave},
    DocumentId,
};

pub(crate) fn register_hooks(events: &event::EventHub) {
    event::register_hook!(events => move |event: &mut DocumentDidOpen<'_>| {
        event.editor.queue_plugin_event(event.doc, PluginEvent::DocumentOpen, None);
        Ok(())
    });
    event::register_hook!(events => move |event: &mut DocumentDidSave<'_>| {
        let write = event.write;
        // A save may finish after another edit or after the document was closed.
        if event.editor.document(write.doc_id).is_some_and(|doc| doc.text() == &write.text) {
            event.editor.queue_plugin_event(write.doc_id, PluginEvent::PostSave, None);
        }
        Ok(())
    });
}

const MAX_PENDING_EVENTS: usize = 32;

/// Keep the newest pending event per hook, event kind, and target.
#[derive(Default)]
pub(super) struct PendingEvents {
    queue: VecDeque<Pending>,
    workspace: Arc<()>,
}

enum Origin {
    Document {
        id: DocumentId,
        version: i32,
        path: PathBuf,
    },
    Workspace(Arc<()>),
}

impl Origin {
    fn document(&self) -> Option<DocumentId> {
        match self {
            Self::Document { id, .. } => Some(*id),
            Self::Workspace(_) => None,
        }
    }

    fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Document { id, .. }, Self::Document { id: other, .. }) => id == other,
            (Self::Workspace(workspace), Self::Workspace(other)) => Arc::ptr_eq(workspace, other),
            _ => false,
        }
    }
}

struct Pending {
    origin: Origin,
    name: String,
    hook: Arc<Hook>,
    event: PluginEvent,
}

impl PendingEvents {
    pub(super) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.queue.clear();
    }

    /// Invalidate queued and in-flight workspace hooks by replacing their shared identity.
    pub(super) fn reset_workspace(&mut self) {
        self.workspace = Arc::default();
        self.queue
            .retain(|pending| pending.origin.document().is_some());
    }

    pub(super) fn remove_package(&mut self, id: &str) {
        self.queue
            .retain(|pending| !plugins::belongs_to_package(&pending.name, id));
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
                        && doc.path() == Some(path)
                        && self.hook.matches_language(doc.language_name())
                }),
                Origin::Workspace(workspace) => {
                    Arc::ptr_eq(workspace, &editor.plugins.events.workspace)
                }
            }
    }

    fn start(self, editor: &mut Editor) -> anyhow::Result<()> {
        let callbacks = editor.callback_sender().clone();
        let task =
            editor.prepare_plugin_hook(self.name.clone(), self.origin.document(), self.event)?;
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
    /// Files opened before setup finished missed this package's document-open hooks.
    pub(super) fn queue_open_documents(&mut self, package: &str) {
        if !self.plugin_hooks().iter().any(|(name, hook)| {
            plugins::belongs_to_package(name, package)
                && hook.events.contains(&PluginEvent::DocumentOpen)
        }) {
            return;
        }
        let documents: Vec<_> = self.documents().map(|doc| doc.id()).collect();
        for document in documents {
            self.queue_plugin_event(document, PluginEvent::DocumentOpen, Some(package));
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
        let Some(path) = doc.path() else {
            return;
        };
        let hooks = self.plugin_hooks().clone();
        let version = doc.version();
        let language = doc.language_name().map(str::to_owned);
        let path = path.to_owned();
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
                event,
            });
        }
    }

    /// Queue workspace-open hooks for the selected package or all live packages.
    pub(super) fn queue_workspace_plugin_hooks(&mut self, package: Option<&str>) {
        let hooks = self.plugin_hooks().clone();
        let event = PluginEvent::WorkspaceOpen;
        for (name, hook) in hooks.iter().filter(|(name, hook)| {
            hook.events.contains(&event)
                && package.is_none_or(|id| plugins::belongs_to_package(name, id))
        }) {
            self.plugins.events.push(Pending {
                origin: Origin::Workspace(self.plugins.events.workspace.clone()),
                name: name.clone(),
                hook: hook.clone(),
                event,
            });
        }
    }

    /// Start ready hooks and leave busy packages in the queue for the next event-loop pass.
    pub(crate) fn dispatch_plugin_events(&mut self) {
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
