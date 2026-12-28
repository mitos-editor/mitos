//! Editor-owned autosave timing, insert-mode deferral, and save submission.

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Weak,
    },
    time::Duration,
};

use arc_swap::access::Access;
use event::{register_hook, Latest};
use tokio::time::{sleep_until, Instant};

use crate::{
    callbacks::EditorCallbackSender,
    document::Mode,
    events::{ConfigDidChange, DocumentDidChange},
    Editor,
};

struct State {
    requests: Arc<Latest<Option<Request>>>,
    deferred: AtomicBool,
    generation: AtomicU64,
}

pub struct AutoSaveHandler {
    state: Arc<State>,
}

/// Documents can schedule work without keeping a closed editor's callback queue alive.
pub(crate) struct AutoSaveTrigger(Weak<State>);

struct Request {
    owner: Weak<State>,
    generation: u64,
    deadline: Instant,
}

impl AutoSaveHandler {
    pub fn new(callbacks: EditorCallbackSender) -> Self {
        Self {
            state: Arc::new(State {
                requests: Latest::spawn(move |request| deliver(callbacks.clone(), request)),
                deferred: AtomicBool::new(false),
                generation: AtomicU64::new(0),
            }),
        }
    }

    pub(crate) fn trigger(&self) -> AutoSaveTrigger {
        AutoSaveTrigger(Arc::downgrade(&self.state))
    }

    /// Only resume a save whose delay expired in insert mode. A newer edit
    /// clears the deferral and must still wait for its own deadline.
    pub fn left_insert_mode(&self) {
        if self.state.deferred.load(Ordering::Relaxed) {
            self.state.schedule(0);
        }
    }

    fn cancel(&self) {
        self.state.generation.fetch_add(1, Ordering::Relaxed);
        self.state.deferred.store(false, Ordering::Relaxed);
        self.state.requests.send(None);
    }
}

impl AutoSaveTrigger {
    fn changed(&self, save_after: u64) {
        if let Some(state) = self.0.upgrade() {
            state.schedule(save_after);
        }
    }
}

impl State {
    fn schedule(self: &Arc<Self>, save_after: u64) {
        self.deferred.store(false, Ordering::Relaxed);
        self.requests.send(Some(Request {
            owner: Arc::downgrade(self),
            generation: self.generation.fetch_add(1, Ordering::Relaxed) + 1,
            deadline: Instant::now() + Duration::from_millis(save_after),
        }));
    }
}

async fn deliver(callbacks: EditorCallbackSender, request: Option<Request>) {
    let Some(request) = request else { return };
    sleep_until(request.deadline).await;
    callbacks
        .send(move |editor| {
            let state = &editor.handlers.auto_save.state;
            if !request.owner.ptr_eq(&Arc::downgrade(state))
                || state.generation.load(Ordering::Relaxed) != request.generation
                || !editor.config().files.auto_save.after_delay.enable
            {
                return;
            }
            if editor.mode() == Mode::Insert {
                state.deferred.store(true, Ordering::Relaxed);
            } else {
                request_auto_save(editor);
            }
        })
        .await;
}

fn request_auto_save(editor: &mut Editor) {
    if let Err(error) = crate::save::auto_save(editor) {
        editor.set_error(|| error.to_string());
    }
}

/// Focus-loss saves have their own setting and also run while in insert mode.
pub fn focus_lost(editor: &mut Editor) {
    if editor.config().files.auto_save.focus_lost
        && let Err(error) = crate::save::auto_save_with_reason(
            editor,
            lsp_client::lsp::TextDocumentSaveReason::FOCUS_OUT,
        )
    {
        editor.set_error(|| error.to_string());
    }
}

pub(crate) fn register_hooks(events: &event::EventHub, hooks: crate::handlers::DocumentHooks) {
    register_hook!(events => move |event: &mut DocumentDidChange<'_>| {
        let config = event.doc.config.load();
        if config.files.auto_save.after_delay.enable && !event.doc.is_content_readonly() {
            hooks.with_services(|services| {
                services.auto_save.changed(config.files.auto_save.after_delay.timeout);
            });
        }
        Ok(())
    });
    register_hook!(events => move |event: &mut ConfigDidChange<'_>| {
        if !event.new.files.auto_save.after_delay.enable {
            event.editor.handlers.auto_save.cancel();
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::callbacks::EditorCallback;
    use tokio::{sync::mpsc, time::timeout};

    #[tokio::test]
    async fn a_burst_replaces_the_save_waiting_for_callback_capacity() {
        timeout(Duration::from_secs(5), async {
            let (tx, mut callbacks) = mpsc::channel::<EditorCallback>(1);
            tx.try_send(Box::new(|_| ().into())).unwrap();
            let (attempts, mut started) = mpsc::unbounded_channel();
            let sender = EditorCallbackSender::new(
                Default::default(),
                move |callback| {
                    let tx = tx.clone();
                    attempts.send(()).unwrap();
                    async move {
                        let _ = tx.send(callback).await;
                    }
                },
                |_| panic!("autosave must wait for callback capacity"),
            );
            let handler = AutoSaveHandler::new(sender);
            let trigger = handler.trigger();
            trigger.changed(0);
            assert_eq!(started.recv().await, Some(()));
            // Only the last edit can expire before the test deadline.
            for _ in 0..256 {
                trigger.changed(60_000);
            }
            trigger.changed(0);
            assert_eq!(started.recv().await, Some(()));
            drop(callbacks.recv().await.unwrap());
            assert!(callbacks.recv().await.is_some());
            assert!(started.try_recv().is_err());

            // A retained document trigger cannot keep a blocked worker alive.
            trigger.changed(0);
            assert_eq!(started.recv().await, Some(()));
            trigger.changed(0);
            assert_eq!(started.recv().await, Some(()));
            drop(handler);
            assert_eq!(started.recv().await, None);
            assert!(callbacks.recv().await.is_some());
            assert!(callbacks.recv().await.is_none());
            trigger.changed(0);
        })
        .await
        .unwrap();
    }
}
