use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use stdx::rope::RopeExt as _;

use super::CompletionProvider;
use crate::document::{Mode, SavePoint};
use crate::{Document, DocumentId, Editor, ViewId};
use event::{cancelable_future, TaskController, TaskHandle};
use futures_util::Future;
use language_config::LanguageServerFeature;
use lsp_client::lsp;
use lsp_client::lsp::{CompletionContext, CompletionTriggerKind};
use lsp_client::util::pos_to_lsp_pos;
use stdx::rope::RopeSliceExt;
use tokio::task::JoinSet;
use tokio::time::{timeout_at, Instant};

use super::{
    handle_response, path::path_completion, replace_completions, word, CompletionEvent,
    CompletionItems, CompletionResponse, CompletionSession, CompletionUpdate, Payload,
    ResponseContext, Shared,
};
use std::sync::{atomic::Ordering, Weak};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum TriggerKind {
    Auto,
    TriggerChar,
    Manual,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Trigger {
    pub(super) pos: usize,
    pub(super) view: ViewId,
    pub(super) doc: DocumentId,
    pub(super) kind: TriggerKind,
}

impl Trigger {
    fn new(pos: usize, doc: DocumentId, view: ViewId, kind: TriggerKind) -> Self {
        Self {
            pos,
            doc,
            view,
            kind,
        }
    }
}

#[derive(Default)]
pub(super) struct Debounce {
    pub(super) trigger: Option<Trigger>,
    task: TaskController,
    delaying: bool,
}

pub(super) struct Scheduled {
    trigger: Trigger,
    epoch: u64,
    delay: Duration,
    handle: TaskHandle,
}

impl super::CompletionHandler {
    pub fn event(&self, event: CompletionEvent) {
        let mut state = self.shared.debounce.lock();
        // Keep the original anchor while typing. Once the delay expires, let
        // the request finish even if the editor queue is temporarily full.
        let (trigger, invalidate) = match event {
            CompletionEvent::AutoTrigger { cursor, doc, view } => {
                let same = state
                    .trigger
                    .is_some_and(|t| t.doc == doc && t.view == view);
                if same && state.task.is_running() {
                    if !state.delaying {
                        return;
                    }
                    (state.trigger, false)
                } else {
                    (
                        Some(Trigger::new(cursor, doc, view, TriggerKind::Auto)),
                        !same,
                    )
                }
            }
            CompletionEvent::ManualTrigger { cursor, doc, view } => (
                Some(Trigger::new(cursor, doc, view, TriggerKind::Manual)),
                true,
            ),
            CompletionEvent::TriggerChar { cursor, doc, view } => (
                Some(Trigger::new(cursor, doc, view, TriggerKind::TriggerChar)),
                true,
            ),
            CompletionEvent::DeleteText { cursor } => match state.trigger {
                Some(t) if cursor < t.pos => (None, true),
                _ if state.delaying => (state.trigger, false),
                _ => return,
            },
            CompletionEvent::Cancel => (None, true),
        };

        if invalidate {
            self.shared.epoch.fetch_add(1, Ordering::Relaxed);
        }
        state.trigger = trigger;
        let Some(trigger) = trigger else {
            state.delaying = false;
            state.task.cancel();
            self.requests.send(None);
            return;
        };
        let delay = match trigger.kind {
            TriggerKind::Manual => Duration::ZERO,
            TriggerKind::TriggerChar => Duration::from_millis(5),
            TriggerKind::Auto => self.trigger_delay,
        };
        state.delaying = !delay.is_zero();
        self.requests.send(Some(Scheduled {
            trigger,
            epoch: self.shared.epoch.load(Ordering::Relaxed),
            delay,
            handle: state.task.restart(),
        }));
    }
}

pub(super) async fn queue(owner: Weak<Shared>, scheduled: Option<Scheduled>) {
    let Some(Scheduled {
        trigger,
        epoch,
        delay,
        handle,
    }) = scheduled
    else {
        return;
    };
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
    let Some(shared) = owner.upgrade() else {
        return;
    };
    {
        let mut state = shared.debounce.lock();
        if handle.is_canceled() {
            return;
        }
        state.delaying = false;
    }
    let callbacks = shared.callbacks.clone();
    drop(shared);
    callbacks
        .send(move |editor| {
            if super::belongs_to(&owner, editor, epoch) && !handle.is_canceled() {
                editor.present(|pending| {
                    pending
                        .completion
                        .push_back(CompletionUpdate::start(owner, epoch, trigger, handle))
                });
            }
        })
        .await;
}

pub(super) fn request_completions(
    mut trigger: Trigger,
    handle: TaskHandle,
    editor: &mut Editor,
    epoch: u64,
) -> bool {
    if handle.is_canceled()
        || editor.mode() != Mode::Insert
        || super::is_shown(editor)
        || (trigger.kind != TriggerKind::Manual && !editor.config().completion.auto_trigger)
    {
        return false;
    }
    let catalog = if editor.config().completion.snippets {
        editor.snippet_catalog_for(trigger.doc)
    } else {
        Arc::default()
    };
    let Some(view) = editor.tree.try_get(editor.tree.focus()) else {
        return false;
    };
    let Some(doc) = editor.document(view.doc) else {
        return false;
    };
    let text = doc.text();
    let cursor = doc.selection(view.id).primary().cursor(text.slice(..));
    if trigger.view != view.id || trigger.doc != doc.id() || cursor < trigger.pos {
        return false;
    }
    // This looks odd... Why are we not using the trigger position from the `trigger` here? Won't
    // that mean that the trigger char doesn't get send to the language server if we type fast
    // enough? Yes that is true but it's not actually a problem. The language server will resolve
    // the completion to the identifier anyway (in fact sending the later position is necessary to
    // get the right results from language servers that provide incomplete completion list). We
    // rely on the trigger offset and primary cursor matching for multi-cursor completions so this
    // is definitely necessary from our side too.
    trigger.pos = cursor;
    let doc = doc_mut!(editor, &doc.id());
    let savepoint = doc.savepoint(view.id);
    let text = doc.text();
    let trigger_text = text.slice_chars(..cursor);

    let language_servers: Vec<_> = doc
        .language_servers_with_feature(LanguageServerFeature::Completion)
        .collect();
    let mut requests = JoinSet::new();
    for (priority, ls) in language_servers.iter().enumerate() {
        let context = if trigger.kind == TriggerKind::Manual {
            lsp::CompletionContext {
                trigger_kind: lsp::CompletionTriggerKind::INVOKED,
                trigger_character: None,
            }
        } else {
            let trigger_char =
                ls.capabilities()
                    .completion_provider
                    .as_ref()
                    .and_then(|provider| {
                        provider
                            .trigger_characters
                            .as_deref()?
                            .iter()
                            .find(|&trigger| trigger_text.ends_with(trigger))
                    });

            if trigger_char.is_some() {
                lsp::CompletionContext {
                    trigger_kind: lsp::CompletionTriggerKind::TRIGGER_CHARACTER,
                    trigger_character: trigger_char.cloned(),
                }
            } else {
                lsp::CompletionContext {
                    trigger_kind: lsp::CompletionTriggerKind::INVOKED,
                    trigger_character: None,
                }
            }
        };
        requests.spawn(request_completions_from_language_server(
            ls,
            doc,
            view.id,
            context,
            -(priority as i8),
            savepoint.clone(),
        ));
    }
    if let Some(path_completion_request) = path_completion(
        doc.selection(view.id).clone(),
        doc,
        handle.clone(),
        savepoint.clone(),
    ) {
        requests.spawn_blocking(path_completion_request);
    }
    if let Some(response) = super::snippet::completion(editor, &catalog, savepoint.clone()) {
        requests.spawn(async move { response });
    }
    let mut session = CompletionSession::new(editor, trigger, epoch);
    super::plugin::request(editor, &mut session, &mut requests, savepoint.clone());
    if let Some(word_completion_request) =
        word::completion(editor, trigger, handle.clone(), savepoint)
    {
        requests.spawn_blocking(word_completion_request);
    }

    editor.handlers.completions.session = Some(session.clone());
    let stream_session = session.clone();
    let request_completions = async move {
        let mut context = HashMap::new();
        let Some(mut response) = handle_response(&mut requests, false).await else {
            return;
        };

        let mut items: Vec<_> = Vec::new();
        response.take_items(&mut items);
        context.insert(response.provider(), response.context);
        let deadline = Instant::now() + Duration::from_millis(100);
        loop {
            let Some(mut response) = timeout_at(deadline, handle_response(&mut requests, false))
                .await
                .ok()
                .flatten()
            else {
                break;
            };
            response.take_items(&mut items);
            context.insert(response.provider(), response.context);
        }
        let initial = session.clone();
        super::deliver(
            initial,
            None,
            Payload::Show {
                items,
                context,
                trigger,
            },
        )
        .await;
        if !requests.is_empty() {
            replace_completions(session, requests, false, None).await;
        }
    };
    tokio::spawn(cancelable_future(
        cancelable_future(request_completions, stream_session.cancel),
        handle,
    ));
    true
}

fn request_completions_from_language_server(
    ls: &lsp_client::Client,
    doc: &Document,
    view: ViewId,
    context: lsp::CompletionContext,
    priority: i8,
    savepoint: Arc<SavePoint>,
) -> impl Future<Output = CompletionResponse> + use<> {
    let provider = ls.id();
    let offset_encoding = ls.offset_encoding();
    let text = doc.text();
    let cursor = doc.selection(view).primary().cursor(text.slice(..));
    let pos = pos_to_lsp_pos(text, cursor, offset_encoding);
    let doc_id = doc.identifier();

    // it's important that this is before the async block (and that this is not an async function)
    // to ensure the request is dispatched right away before any new edit notifications
    let completion_response = ls.completion(doc_id, pos, None, context).unwrap();
    async move {
        let response: Option<lsp::CompletionResponse> = completion_response
            .await
            .inspect_err(|err| log::error!("completion request failed: {err}"))
            .ok()
            .flatten();
        let (mut items, is_incomplete) = match response {
            Some(lsp::CompletionResponse::Array(items)) => (items, false),
            Some(lsp::CompletionResponse::List(lsp::CompletionList {
                is_incomplete,
                items,
                ..
            })) => (items, is_incomplete),
            None => (Vec::new(), false),
        };
        items.sort_by(|item1, item2| {
            let sort_text1 = item1.sort_text.as_deref().unwrap_or(&item1.label);
            let sort_text2 = item2.sort_text.as_deref().unwrap_or(&item2.label);
            sort_text1.cmp(sort_text2)
        });
        CompletionResponse {
            items: CompletionItems::Lsp { provider, items },
            context: ResponseContext {
                is_incomplete,
                priority,
                savepoint,
            },
        }
    }
}

pub fn request_incomplete_completion_list(editor: &mut Editor) {
    let Some(session) = editor
        .handlers
        .completions
        .session
        .clone()
        .filter(|session| session.is_current(editor))
    else {
        return;
    };
    let handle = editor.handlers.completions.request_controller.restart();
    let handler = &mut editor.handlers.completions;
    let mut requests = JoinSet::new();
    let mut savepoint = None;
    for (&provider, context) in &handler.active_completions {
        if !context.is_incomplete {
            continue;
        }
        let CompletionProvider::Lsp(ls_id) = provider else {
            log::error!("non-lsp incomplete completion lists");
            continue;
        };
        let Some(ls) = editor.language_servers.get_by_id(ls_id) else {
            continue;
        };
        let (view, doc) = current!(editor);
        let savepoint = savepoint
            .get_or_insert_with(|| doc.savepoint(view.id))
            .clone();
        let request = request_completions_from_language_server(
            ls,
            doc,
            view.id,
            CompletionContext {
                trigger_kind: CompletionTriggerKind::TRIGGER_FOR_INCOMPLETE_COMPLETIONS,
                trigger_character: None,
            },
            context.priority,
            savepoint,
        );
        requests.spawn(request);
    }
    if !requests.is_empty() {
        tokio::spawn(cancelable_future(
            replace_completions(session, requests, true, Some(handle.clone())),
            handle,
        ));
    }
}
