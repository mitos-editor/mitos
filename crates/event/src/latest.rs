//! Deliver the latest request to one worker, even when the editor queue is full.

use std::{future::Future, sync::Arc};

use parking_lot::Mutex;
use tokio::sync::mpsc;

/// A replaceable request. Publishing another value cancels the previous
/// future, including any wait for callback capacity. Dropping the last handle
/// also stops the worker. Use an ordered channel for non-replaceable events.
pub struct Latest<T> {
    pending: Arc<Mutex<Option<T>>>,
    wake: mpsc::Sender<()>,
}

impl<T: Send + 'static> Latest<T> {
    pub fn spawn<F: Future<Output = ()> + Send + 'static>(
        mut handle: impl FnMut(T) -> F + Send + 'static,
    ) -> Arc<Self> {
        let pending = Arc::new(Mutex::new(None));
        let (wake, mut changes) = mpsc::channel(1);
        let sender = Arc::new(Self {
            pending: pending.clone(),
            wake,
        });
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                while changes.recv().await.is_some() {
                    loop {
                        let value = pending.lock().take().expect("a wake carries a request");
                        tokio::select! {
                            biased;
                            changed = changes.recv() => if changed.is_none() { return },
                            () = handle(value) => break,
                        }
                    }
                }
            });
        }
        sender
    }

    pub fn send(&self, value: T) {
        // Only the transition from empty to pending needs a wake. Replace the
        // value under the lock and drop the previous request after releasing it.
        let previous = self.pending.lock().replace(value);
        if previous.is_none() {
            let _ = self.wake.try_send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::{sync::mpsc, time::timeout};

    #[tokio::test]
    async fn a_burst_replaces_an_update_waiting_for_capacity() {
        timeout(Duration::from_secs(3), async {
            let (tx, mut results) = mpsc::channel(1);
            tx.try_send(0).unwrap();
            let (started, mut starts) = mpsc::unbounded_channel();
            let latest = Latest::spawn(move |value| {
                let tx = tx.clone();
                started.send(value).unwrap();
                async move {
                    let _ = tx.send(value).await;
                }
            });

            latest.send(1);
            assert_eq!(starts.recv().await, Some(1));
            for value in 2..=1_000 {
                latest.send(value);
            }
            assert_eq!(starts.recv().await, Some(1_000));
            assert_eq!(results.recv().await, Some(0));
            assert_eq!(results.recv().await, Some(1_000));
            assert!(starts.try_recv().is_err());

            latest.send(1_001);
            assert_eq!(starts.recv().await, Some(1_001));
            latest.send(1_002);
            assert_eq!(starts.recv().await, Some(1_002));
            drop(latest);
            // Dropping the last handle releases a task blocked on a full destination.
            assert_eq!(starts.recv().await, None);
            assert_eq!(results.recv().await, Some(1_001));
            assert_eq!(results.recv().await, None);
        })
        .await
        .unwrap();
    }
}
