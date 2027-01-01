//! Utilities for declaring an async (usually debounced) hook

use tokio::sync::mpsc::{self, Sender};
use tokio::time::Instant;

/// Async hooks provide a convenient framework for implementing (debounced)
/// async event handlers. Most synchronous event hooks will likely need to
/// debounce their events, coordinate multiple different hooks and potentially
/// track some state. `AsyncHooks` facilitate these use cases by running as
/// a background tokio task that waits for events (usually an enum) to be
/// sent through a channel.
pub trait AsyncHook: Sync + Send + 'static + Sized {
    type Event: Sync + Send + 'static;
    /// Called immediately whenever an event is received, this function can
    /// consume the event immediately or debounce it. In case of debouncing,
    /// it can either define a new debounce timeout or continue the current one
    fn handle_event(&mut self, event: Self::Event, timeout: Option<Instant>) -> Option<Instant>;

    /// Called whenever the debounce timeline is reached
    fn finish_debounce(&mut self);

    fn spawn(self) -> mpsc::Sender<Self::Event> {
        let (tx, rx) = mpsc::channel(128);
        // only spawn worker if we are inside runtime to avoid having to spawn a runtime for unrelated unit tests
        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::spawn(run(self, rx));
        }
        tx
    }
}

async fn run<Hook: AsyncHook>(mut hook: Hook, mut rx: mpsc::Receiver<Hook::Event>) {
    let mut deadline = None;
    loop {
        let event = match deadline {
            Some(deadline_) => {
                let res = tokio::time::timeout_at(deadline_, rx.recv()).await;
                match res {
                    Ok(event) => event,
                    Err(_) => {
                        hook.finish_debounce();
                        deadline = None;
                        continue;
                    }
                }
            }
            None => rx.recv().await,
        };
        let Some(event) = event else {
            break;
        };
        deadline = hook.handle_event(event, deadline);
    }
}

/// Best-effort delivery from a synchronous hook. A full or closed queue drops
/// the update. Waiting here can prevent the runtime from polling the receiver
/// or advancing its own timeout. Use `send().await` for required results.
pub fn send_blocking<T>(tx: &Sender<T>, data: T) {
    let _ = tx.try_send(data);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synchronous_sends_never_need_a_runtime() {
        let (tx, mut rx) = mpsc::channel(1);
        send_blocking(&tx, 1);
        send_blocking(&tx, 2);
        assert_eq!(rx.try_recv(), Ok(1));
        send_blocking(&tx, 3);
        assert_eq!(rx.try_recv(), Ok(3));
        drop(rx);
        send_blocking(&tx, 4);
    }
}
