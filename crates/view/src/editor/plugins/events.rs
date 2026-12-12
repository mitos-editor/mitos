use std::{collections::VecDeque, path::PathBuf, sync::Arc};

use plugins::{Command, CommandEvent};

use super::{buffer_snapshot, matches_context, Editor};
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
    command: Arc<Command>,
    event: CommandEvent,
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
            .plugin_commands()
            .get(&self.name)
            .is_some_and(|command| Arc::ptr_eq(command, &self.command))
            && editor.document(self.document).is_some_and(|doc| {
                doc.version() == self.version
                    && doc.path() == Some(&self.path)
                    && self
                        .command
                        .when
                        .as_ref()
                        .is_some_and(|when| matches_context(when, doc))
            })
    }

    fn start(self, editor: &mut Editor) -> anyhow::Result<()> {
        let callbacks = editor.callback_sender().clone();
        if self.command.tool {
            let task = editor.prepare_plugin_tool_for(
                self.name.clone(),
                Vec::new(),
                self.document,
                None,
            )?;
            tokio::spawn(async move {
                let completed = task.run().await;
                callbacks
                    .send(move |editor| self.finish_tool(editor, completed))
                    .await;
            });
        } else {
            let snapshot = buffer_snapshot(editor.document(self.document).unwrap())?;
            let invocation =
                editor
                    .plugins
                    .prepare(&self.name, Vec::new(), None, Some(snapshot))?;
            let event = self.event;
            tokio::spawn(async move {
                let completed =
                    tokio::task::spawn_blocking(move || invocation.run_for_event(event)).await;
                callbacks
                    .send(move |editor| self.finish_buffer(editor, completed))
                    .await;
            });
        }
        Ok(())
    }

    fn finish_tool(
        self,
        editor: &mut Editor,
        completed: super::tool::ToolFinished,
    ) -> CallbackOutcome {
        if self.is_current(editor) {
            if let Err(error) = editor.finish_plugin_tool_run(completed, false) {
                log::warn!("Plugin event '{}': {error:#}", self.name);
            }
            CallbackOutcome::Redraw
        } else {
            CallbackOutcome::None
        }
    }

    fn finish_buffer(
        self,
        editor: &mut Editor,
        completed: Result<plugins::Completion, tokio::task::JoinError>,
    ) -> CallbackOutcome {
        if !self.is_current(editor) {
            return CallbackOutcome::None;
        }
        let output = completed
            .map_err(anyhow::Error::from)
            .and_then(|completed| editor.plugins.finish(completed).transpose());
        match output {
            Ok(Some(plugins::CommandOutput {
                diagnostics: Some(findings),
                ..
            })) => {
                editor.publish_buffer_plugin_diagnostics(&self.name, self.document, findings);
                CallbackOutcome::Redraw
            }
            Err(error) => {
                log::warn!("Plugin event '{}': {error:#}", self.name);
                CallbackOutcome::None
            }
            _ => CallbackOutcome::None,
        }
    }
}

impl Editor {
    pub(in crate::editor) fn queue_plugin_event(
        &mut self,
        document: DocumentId,
        event: CommandEvent,
    ) {
        let commands = self.plugin_commands().clone();
        for (name, command) in commands
            .iter()
            .filter(|(_, command)| command.on.contains(&event))
        {
            let Some(doc) = self.document(document) else {
                return;
            };
            let Some(path) = doc.path() else {
                return;
            };
            if command
                .when
                .as_ref()
                .is_some_and(|when| matches_context(when, doc))
            {
                let pending = Pending {
                    document,
                    version: doc.version(),
                    path: path.to_owned(),
                    name: name.clone(),
                    command: command.clone(),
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
