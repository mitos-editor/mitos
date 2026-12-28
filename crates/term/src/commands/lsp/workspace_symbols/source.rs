//! One picker owns the workspace session and consumes batches from its current query.
use super::{symbol_updates, Item, SelectedPreview, SymbolPickerData};
use crate::ui::picker::{Invalidation, PickerSource, SourceInput, Update, UpdateContext};
use tokio::sync::{broadcast, mpsc};
use view::{
    features::workspace_symbols::WorkspaceSymbolsSession, file_watcher::Events, DocumentId, Editor,
};

pub(super) struct Symbols {
    document: DocumentId,
    session: WorkspaceSymbolsSession,
    observed: Option<symbol_updates::SourceState>,
    events: broadcast::Receiver<Events>,
    pending: Option<Query>,
    preview: SelectedPreview,
}

struct Query {
    batches: mpsc::UnboundedReceiver<lsp_client::Result<Vec<Item>>>,
    items: Vec<Item>,
    failed: bool,
}

impl Symbols {
    pub(super) fn new(editor: &mut Editor, document: DocumentId) -> anyhow::Result<Self> {
        Ok(Self {
            document,
            session: editor.workspace_symbols(document)?,
            observed: symbol_updates::source_state(editor, document, true),
            events: editor.file_watcher.subscribe(),
            pending: None,
            preview: SelectedPreview::default(),
        })
    }
}

impl PickerSource<Item, SymbolPickerData> for Symbols {
    fn needs_query_refresh(&mut self, editor: &mut Editor) -> bool {
        use tokio::sync::broadcast::error::TryRecvError;
        let mut files_changed = false;
        loop {
            match self.events.try_recv() {
                Ok(events) => {
                    files_changed |= events.iter().any(|event| {
                        event.ty != view::file_watcher::EventType::Tempfile
                            && !editor.file_watcher.is_vcs_path(event.path.as_std_path())
                    })
                }
                Err(TryRecvError::Lagged(_)) => files_changed = true,
                Err(TryRecvError::Closed) => {
                    self.events = editor.file_watcher.subscribe();
                    files_changed = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        let state = symbol_updates::source_state(editor, self.document, true);
        if self.observed == state && (state.is_none() || self.session.is_current(editor)) {
            return files_changed && state.is_some();
        }
        self.observed = state;
        if self.observed.is_some() {
            match editor.workspace_symbols(self.document) {
                Ok(session) => self.session = session,
                Err(error) => log::info!("Cannot refresh workspace symbols: {error}"),
            }
        }
        true
    }

    fn query(&mut self, editor: &Editor, query: &str, cancel: event::TaskHandle) {
        // Each query owns its receiver. Dropping it discards late batches,
        // including failures from an earlier request for the same text.
        let request = self
            .session
            .query(editor, query.into())
            .inspect_err(|error| log::info!("Cannot query workspace symbols: {error}"));
        let (sender, batches) = mpsc::unbounded_channel();
        self.pending = Some(Query {
            batches,
            items: Vec::new(),
            failed: request.is_err(),
        });
        let Ok(mut task) = request else { return };
        let redraw = editor.redraw().clone();
        tokio::spawn(async move {
            let publish = async {
                while let Some(batch) = task.next_batch().await {
                    if sender.send(batch).is_err() {
                        return;
                    }
                    redraw.request();
                }
            };
            event::cancelable_future(publish, cancel).await;
            drop(sender);
            redraw.request();
        });
    }

    fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    fn invalidate(&mut self, _: Invalidation) {
        self.pending = None;
        self.preview = SelectedPreview::default();
    }

    fn suspend(&mut self) {
        self.invalidate(Invalidation::Refresh);
    }

    fn update(
        &mut self,
        mut cx: UpdateContext<'_, Item>,
        _: SourceInput<'_, SymbolPickerData>,
    ) -> Option<Update<Item>> {
        self.preview.update(&mut cx);
        let query = self.pending.as_mut()?;
        let mut changed = false;
        let finished = loop {
            match query.batches.try_recv() {
                Ok(Ok(items)) => query.items.extend(items),
                Ok(Err(error)) => {
                    query.failed = true;
                    log::error!("Error requesting workspace symbols: {error}");
                }
                Err(mpsc::error::TryRecvError::Disconnected) => break true,
                Err(mpsc::error::TryRecvError::Empty) => break false,
            }
            changed = true;
        };
        *cx.incomplete = !finished;
        *cx.status = if !finished {
            Some("Searching symbols…".into())
        } else if query.failed {
            Some("Some symbol providers failed".into())
        } else {
            None
        };
        if !changed && !finished {
            return None;
        }
        // A provider failure invalidates its provisional rows only.
        query.items.retain(|item| item.is_current(cx.editor));
        Some(Update::Replace(if finished {
            self.pending.take()?.items
        } else {
            query.items.clone()
        }))
    }
}
