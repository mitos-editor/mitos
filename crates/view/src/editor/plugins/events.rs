use std::{collections::VecDeque, path::PathBuf, sync::Arc};

use plugins::{Hook, PluginEvent};

use super::{matches_context, Editor};
use crate::{callbacks::CallbackOutcome, DocumentId};

const MAX_PENDING_EVENTS: usize = 32;

#[derive(Default)]
pub(in crate::editor) struct PendingEvents {
    queue: VecDeque<Pending>,
}

struct Pending {
    document: DocumentId,
    version: i32,
    path: PathBuf,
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

    pub(super) fn remove_package(&mut self, id: &str) {
        self.queue.retain(|pending| {
            pending
                .name
                .split_once('.')
                .is_none_or(|(prefix, _)| prefix != id)
        });
    }

    fn push(&mut self, pending: Pending) {
        self.queue.retain(|older| {
            older.document != pending.document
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
    fn is_current(&self, editor: &Editor) -> bool {
        editor
            .plugin_hooks()
            .get(&self.name)
            .is_some_and(|hook| Arc::ptr_eq(hook, &self.hook))
            && editor.document(self.document).is_some_and(|doc| {
                doc.version() == self.version
                    && doc.path() == Some(&self.path)
                    && self
                        .hook
                        .when
                        .as_ref()
                        .is_none_or(|when| matches_context(when, doc))
            })
    }

    fn start(self, editor: &mut Editor) -> anyhow::Result<()> {
        let callbacks = editor.callback_sender().clone();
        let task = editor.prepare_plugin_hook(self.name.clone(), self.document, self.event)?;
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
            match editor.finish_plugin_hook(finished, self.document) {
                Ok(true) => return CallbackOutcome::Redraw,
                Ok(false) => (),
                Err(error) => log::warn!("Plugin hook '{}': {error:#}", self.name),
            }
        }
        CallbackOutcome::None
    }
}

impl Editor {
    pub(in crate::editor) fn queue_plugin_event(
        &mut self,
        document: DocumentId,
        event: PluginEvent,
    ) {
        let hooks = self.plugin_hooks().clone();
        for (name, hook) in hooks
            .iter()
            .filter(|(_, hook)| hook.events.contains(&event))
        {
            let Some(doc) = self.document(document) else {
                return;
            };
            let Some(path) = doc.path() else {
                return;
            };
            if hook
                .when
                .as_ref()
                .is_none_or(|when| matches_context(when, doc))
            {
                let pending = Pending {
                    document,
                    version: doc.version(),
                    path: path.to_owned(),
                    name: name.clone(),
                    hook: hook.clone(),
                    event,
                };
                self.plugin_events.push(pending);
            }
        }
    }

    pub fn dispatch_plugin_events(&mut self) {
        for _ in 0..self.plugin_events.queue.len() {
            let Some(pending) = self.plugin_events.queue.pop_front() else {
                break;
            };
            if !pending.is_current(self) {
                continue;
            }
            if self.plugins.can_prepare(&pending.name) {
                if let Err(error) = pending.start(self) {
                    log::debug!("Skipping plugin event: {error:#}");
                }
            } else {
                self.plugin_events.queue.push_back(pending);
            }
        }
    }
}
