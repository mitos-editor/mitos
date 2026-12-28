use event::send_blocking;
use view::callbacks::{CallbackOutcome, EditorCallback, EditorCallbackSender};
use view::Editor;

use crate::compositor::{Compositor, InteractionState};

use futures_util::future::{BoxFuture, Future, FutureExt};
use futures_util::stream::FuturesUnordered;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc::{channel, error::TrySendError, Receiver, Sender};

/// A bounded callback destination belonging to one application.
#[derive(Clone)]
pub struct JobSender {
    tx: Sender<Callback>,
    ready: Arc<Mutex<VecDeque<Callback>>>,
}

impl JobSender {
    fn new(tx: Sender<Callback>) -> Self {
        Self {
            tx,
            ready: Arc::default(),
        }
    }

    /// Keep ready callbacks in submission order, even across a full queue.
    pub(crate) fn enqueue(&self, callback: Callback) {
        let mut ready = self.ready.lock().unwrap();
        if !ready.is_empty() {
            ready.push_back(callback);
            return;
        }
        match self.tx.try_reserve() {
            Ok(slot) => slot.send(callback),
            Err(TrySendError::Full(())) => {
                ready.push_back(callback);
                drop(ready);
                tokio::spawn(self.clone().drain_ready());
            }
            Err(TrySendError::Closed(())) => (),
        }
    }

    async fn drain_ready(self) {
        // Leave the oldest callback in the queue until it has a slot. New
        // arrivals join it instead of racing it for the next available slot.
        while let Ok(slot) = self.tx.reserve().await {
            let mut ready = self.ready.lock().unwrap();
            slot.send(ready.pop_front().unwrap());
            if ready.is_empty() {
                return;
            }
        }
        // Release captured resources outside the lock when the editor closes.
        let abandoned = std::mem::take(&mut *self.ready.lock().unwrap());
        drop(abandoned);
    }

    pub async fn send_callback(&self, callback: Callback) {
        let _ = self.tx.send(callback).await;
    }

    pub async fn send(
        &self,
        callback: impl FnOnce(&mut Compositor, &mut crate::compositor::Context) + Send + 'static,
    ) {
        self.send_callback(Callback::ui(callback)).await;
    }

    pub fn send_blocking(
        &self,
        callback: impl FnOnce(&mut Compositor, &mut crate::compositor::Context) + Send + 'static,
    ) {
        send_blocking(&self.tx, Callback::ui(callback));
    }
}

type CallbackResult = anyhow::Result<CallbackOutcome>;
type UiCallback =
    Box<dyn FnOnce(&mut Compositor, &mut crate::compositor::Context) -> CallbackResult + Send>;

pub enum Callback {
    Editor(EditorCallback),
    Ui(UiCallback),
}

impl Callback {
    pub fn editor<R: Into<CallbackOutcome>>(
        callback: impl FnOnce(&mut Editor) -> R + Send + 'static,
    ) -> Self {
        Self::Editor(Box::new(move |editor| callback(editor).into()))
    }

    pub fn ui<R: Into<CallbackOutcome>>(
        callback: impl FnOnce(&mut Compositor, &mut crate::compositor::Context) -> R + Send + 'static,
    ) -> Self {
        Self::Ui(Box::new(move |compositor, cx| {
            Ok(callback(compositor, cx).into())
        }))
    }
}

pub type JobFuture = BoxFuture<'static, anyhow::Result<Option<Callback>>>;

pub struct Job {
    pub future: BoxFuture<'static, anyhow::Result<Option<Callback>>>,
    /// Do we need to wait for this job to finish before exiting?
    pub wait: bool,
}

pub(crate) struct InteractiveShellRequest {
    pub command: tokio::process::Command,
    pub result: tokio::sync::oneshot::Sender<anyhow::Result<std::process::Output>>,
}

pub struct Jobs {
    pub(crate) image_cache: crate::ui::image::ImageCache,
    sender: JobSender,
    editor_callbacks: EditorCallbackSender,
    pub(crate) file_read_slots: std::sync::Arc<tokio::sync::Semaphore>,
    pub(crate) command_expansion: event::TaskController,
    pub(crate) plugin_reload: Option<crate::commands::plugins::Reload>,
    pub(crate) smooth_scroll: crate::smooth_scroll::SmoothScroll,
    /// jobs that need to complete before we exit.
    pub wait_futures: FuturesUnordered<JobFuture>,
    pub callbacks: Receiver<Callback>,
    interactive_executor: view::expansion::InteractiveShell,
    pub(crate) interactive_requests: Receiver<InteractiveShellRequest>,
}

impl Job {
    pub fn new<F: Future<Output = anyhow::Result<()>> + Send + 'static>(f: F) -> Self {
        Self {
            future: f.map(|r| r.map(|()| None)).boxed(),
            wait: false,
        }
    }

    pub fn with_callback<F: Future<Output = anyhow::Result<Callback>> + Send + 'static>(
        f: F,
    ) -> Self {
        Self {
            future: f.map(|r| r.map(Some)).boxed(),
            wait: false,
        }
    }

    pub fn wait_before_exiting(mut self) -> Self {
        self.wait = true;
        self
    }

    /// Retain user activity until its completion is applied or discarded.
    pub fn with_activity(mut self, activity: view::activity::ActivityGuard) -> Self {
        let future = self.future;
        let wait = self.wait;
        self.future = async move {
            let Some(result) = activity.run(future).await else {
                return Ok(None);
            };
            let result = match result {
                Ok(None) => return Ok(None),
                Err(error) if activity.cancel_handle().is_none() => return Err(error),
                result => result,
            };
            Ok(Some(Callback::Ui(Box::new(move |compositor, cx| {
                if activity.is_canceled() {
                    return Ok(CallbackOutcome::None);
                }
                match result {
                    Ok(Some(Callback::Editor(callback))) => Ok(callback(cx.editor)),
                    Ok(Some(Callback::Ui(callback))) => callback(compositor, cx),
                    Ok(None) => Ok(CallbackOutcome::None),
                    Err(error) if !wait => {
                        cx.editor.set_error(|| error.to_string());
                        Ok(CallbackOutcome::Redraw)
                    }
                    Err(error) => Err(error),
                }
            }))))
        }
        .boxed();
        self
    }
}

impl Jobs {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let (tx, rx) = channel(1024);
        let sender = JobSender::new(tx);
        let editor_sender = sender.tx.clone();
        let blocking_sender = editor_sender.clone();
        let editor_callbacks = EditorCallbackSender::new(
            event::Redraw::default(),
            move |callback| {
                let sender = editor_sender.clone();
                async move {
                    let _ = sender.send(Callback::Editor(callback)).await;
                }
            },
            move |callback| send_blocking(&blocking_sender, Callback::Editor(callback)),
        );
        let (interactive_sender, interactive_requests) = channel(1);
        Self {
            image_cache: Default::default(),
            sender,
            editor_callbacks,
            file_read_slots: std::sync::Arc::new(tokio::sync::Semaphore::new(2)),
            command_expansion: event::TaskController::new(),
            plugin_reload: None,
            smooth_scroll: Default::default(),
            wait_futures: FuturesUnordered::new(),
            callbacks: rx,
            interactive_executor: interactive_executor(interactive_sender),
            interactive_requests,
        }
    }

    pub(crate) fn interactive_shell(&self) -> view::expansion::InteractiveShell {
        self.interactive_executor.clone()
    }

    pub fn sender(&self) -> JobSender {
        self.sender.clone()
    }

    /// Clone the editor destination bound to this application's queue at construction.
    pub fn editor_callback_sender(&self) -> EditorCallbackSender {
        self.editor_callbacks.clone()
    }

    pub fn spawn<F: Future<Output = anyhow::Result<()>> + Send + 'static>(&mut self, f: F) {
        self.add(Job::new(f));
    }

    pub fn callback<F: Future<Output = anyhow::Result<Callback>> + Send + 'static>(
        &mut self,
        f: F,
    ) {
        self.add(Job::with_callback(f));
    }

    pub(crate) fn debugger_callback<T: Send + 'static>(
        &mut self,
        controller: &mut event::TaskController,
        task: view::debugger::DebuggerTask<T>,
        apply: impl FnOnce(&mut Editor, &mut Compositor, Option<view::debugger::DebuggerUpdate<T>>)
            + Send
            + 'static,
    ) {
        let load = controller.restart();
        self.add(Job {
            wait: false,
            future: Box::pin(async move {
                let update = tokio::select! {
                    biased;
                    _ = load.canceled() => return Ok(None),
                    update = task.run() => update,
                };
                Ok(Some(Callback::ui(move |compositor, cx| {
                    let editor = &mut *cx.editor;
                    if !load.is_canceled() {
                        apply(editor, compositor, update);
                    }
                })))
            }),
        });
    }

    pub fn handle_callback(
        &mut self,
        config: crate::config::Context<'_>,
        editor: &mut Editor,
        interaction: &mut InteractionState,
        compositor: &mut Compositor,
        call: anyhow::Result<Option<Callback>>,
    ) -> CallbackOutcome {
        match self.apply_callback(config, editor, interaction, compositor, call) {
            Ok(result) => result,
            Err(error) => {
                editor.cancel_after_writes();
                editor.set_error(|| format!("Async job failed: {error}"));
                CallbackOutcome::Redraw
            }
        }
    }

    /// Apply a completion, exposing errors to shutdown as well as the event loop.
    pub fn try_handle_callback(
        &mut self,
        config: crate::config::Context<'_>,
        editor: &mut Editor,
        interaction: &mut InteractionState,
        compositor: &mut Compositor,
        call: anyhow::Result<Option<Callback>>,
    ) -> anyhow::Result<()> {
        self.apply_callback(config, editor, interaction, compositor, call)
            .map(|_| ())
    }

    fn apply_callback(
        &mut self,
        config: crate::config::Context<'_>,
        editor: &mut Editor,
        interaction: &mut InteractionState,
        compositor: &mut Compositor,
        call: anyhow::Result<Option<Callback>>,
    ) -> CallbackResult {
        let Some(call) = call? else {
            return Ok(CallbackOutcome::None);
        };
        match call {
            Callback::Editor(call) => Ok(call(editor)),
            Callback::Ui(call) => call(
                compositor,
                &mut crate::compositor::Context {
                    config,
                    editor,
                    interaction,
                    jobs: self,
                    scroll: None,
                    image_picker: None,
                    is_cursor_owner: false,
                },
            ),
        }
    }

    pub fn add(&self, j: Job) {
        if j.wait {
            self.wait_futures.push(j.future);
        } else {
            // Deliver completions to the originating application.
            let sender = self.sender.clone();
            tokio::spawn(async move {
                match j.future.await {
                    Ok(Some(cb)) => {
                        sender.send_callback(cb).await;
                    }
                    Ok(None) => (),
                    Err(err) => {
                        sender
                            .send_callback(Callback::editor(move |editor| {
                                editor.set_error(|| err.to_string());
                            }))
                            .await;
                    }
                }
            });
        }
    }

    /// Frontend-required jobs also delay editor-owned write barriers.
    pub fn after_writes(
        &mut self,
        editor: &mut Editor,
        action: view::save::AfterWrites,
    ) -> anyhow::Result<()> {
        if self.wait_futures.is_empty() {
            editor.after_writes(action)
        } else {
            editor.defer_after_writes(action);
            Ok(())
        }
    }
}

fn interactive_executor(
    sender: Sender<InteractiveShellRequest>,
) -> view::expansion::InteractiveShell {
    std::sync::Arc::new(move |command| {
        let sender = sender.clone();
        async move {
            let (result, receiver) = tokio::sync::oneshot::channel();
            sender
                .send(InteractiveShellRequest { command, result })
                .await
                .map_err(|_| anyhow::anyhow!("editor closed before interactive shell execution"))?;
            receiver
                .await
                .map_err(|_| anyhow::anyhow!("interactive shell execution cancelled"))?
        }
        .boxed()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn closing_the_queue_releases_pending_callbacks() {
        let (tx, rx) = channel(1);
        let sender = JobSender::new(tx);
        sender.enqueue(Callback::editor(|_| {}));
        let (held, released) = tokio::sync::oneshot::channel::<()>();
        sender.enqueue(Callback::editor(move |_| drop(held)));
        drop(rx);
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(1), released)
                .await
                .unwrap()
                .is_err()
        );
    }

    #[tokio::test]
    async fn ready_callbacks_keep_their_order_across_a_full_queue() {
        let (tx, mut rx) = channel(1);
        let sender = JobSender::new(tx);
        sender.enqueue(Callback::ui(|_, _| {}));
        assert!(matches!(rx.try_recv(), Ok(Callback::Ui(_))));

        sender.enqueue(Callback::editor(|_| {}));
        sender.enqueue(Callback::ui(|_, _| {}));
        assert!(matches!(rx.try_recv(), Ok(Callback::Editor(_))));
        // The channel has room again, but the earlier UI callback still owns
        // the next slot even if its worker has not been polled yet.
        sender.clone().enqueue(Callback::editor(|_| {}));
        assert!(matches!(
            tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv()).await,
            Ok(Some(Callback::Ui(_)))
        ));
        assert!(matches!(
            tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv()).await,
            Ok(Some(Callback::Editor(_)))
        ));
        drop(rx);
        sender.enqueue(Callback::ui(|_, _| {}));
    }

    #[tokio::test]
    async fn editor_sender_keeps_its_queue_and_backpressure() {
        let mut first = Jobs::new();
        let sender = first.editor_callback_sender();
        let mut second = Jobs::new();

        assert!(sender.same_destination(&first.editor_callback_sender()));
        assert!(!sender.same_destination(&second.editor_callback_sender()));

        sender.send_blocking(|_| {});
        assert!(matches!(
            first.callbacks.try_recv(),
            Ok(Callback::Editor(_))
        ));
        assert!(second.callbacks.try_recv().is_err());

        for _ in 0..1024 {
            sender.send(|_| {}).await;
        }
        let mut pending = std::pin::pin!(sender.send(|_| {}));
        assert!(futures_util::poll!(&mut pending).is_pending());
        assert!(matches!(
            first.callbacks.recv().await,
            Some(Callback::Editor(_))
        ));
        pending.await;
        assert!(second.callbacks.try_recv().is_err());

        // Shutdown drops queued completions and future sends finish without blocking.
        drop(first);
        sender.send(|_| {}).await;
        sender.send_blocking(|_| {});
    }

    #[tokio::test]
    async fn application_senders_and_background_jobs_keep_their_owner() {
        let mut first = Jobs::new();
        let mut second = Jobs::new();

        let sender = first.sender();
        sender.send_callback(Callback::editor(|_| {})).await;
        assert!(first.callbacks.try_recv().is_ok());
        assert!(second.callbacks.try_recv().is_err());

        first.callback(async { Ok(Callback::editor(|_| {})) });
        tokio::time::timeout(std::time::Duration::from_secs(1), first.callbacks.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(second.callbacks.try_recv().is_err());

        second
            .sender()
            .send_callback(Callback::editor(|_| {}))
            .await;
        assert!(second.callbacks.try_recv().is_ok());
        drop(first);
        sender.send(|_, _| {}).await;
        sender.send_blocking(|_, _| {});
    }
}
