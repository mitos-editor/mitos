//! Explicit user actions, retained only while their operation or completion is alive.

use std::sync::{Arc, Weak};

use tokio::time::Instant;

use crate::{DocumentId, Editor};

/// A snapshot of one running user action. `None` targets the workspace.
#[derive(Clone, Copy, Debug)]
pub struct Activity {
    pub label: &'static str,
    pub document: Option<DocumentId>,
    pub started: Instant,
}

struct State {
    activity: Activity,
    _redraw: event::RequestRedrawOnDrop,
}

/// Keep this guard through result application; dropping it retires the activity.
#[must_use = "keep the activity guard until the action finishes or is canceled"]
pub struct ActivityGuard {
    state: Arc<State>,
    cancel: Option<event::TaskHandle>,
}

impl ActivityGuard {
    pub fn label(&self) -> &'static str {
        self.state.activity.label
    }

    pub fn cancel_handle(&self) -> Option<&event::TaskHandle> {
        self.cancel.as_ref()
    }

    pub async fn run<T>(&self, future: impl std::future::Future<Output = T>) -> Option<T> {
        match self.cancel_handle() {
            Some(cancel) => event::cancelable_future(future, cancel).await,
            None => Some(future.await),
        }
    }

    pub fn is_canceled(&self) -> bool {
        self.cancel_handle()
            .is_some_and(event::TaskHandle::is_canceled)
    }
}

struct Entry {
    state: Weak<State>,
    controller: Option<event::TaskController>,
}

#[derive(Default)]
pub(crate) struct Activities(Vec<Entry>);

impl Activities {
    fn start(
        &mut self,
        label: &'static str,
        document: Option<DocumentId>,
        redraw: &event::Redraw,
        cancellable: bool,
    ) -> ActivityGuard {
        self.0.retain(|entry| entry.state.strong_count() != 0);
        let state = Arc::new(State {
            activity: Activity {
                label,
                document,
                started: Instant::now(),
            },
            _redraw: redraw.on_drop(),
        });
        let mut controller = cancellable.then(event::TaskController::new);
        let cancel = controller.as_mut().map(event::TaskController::restart);
        self.0.push(Entry {
            state: Arc::downgrade(&state),
            controller,
        });
        redraw.request();
        ActivityGuard { state, cancel }
    }

    fn iter(&self) -> impl Iterator<Item = Activity> + '_ {
        self.0
            .iter()
            .filter(|entry| {
                entry
                    .controller
                    .as_ref()
                    .is_none_or(event::TaskController::is_running)
            })
            .filter_map(|entry| entry.state.upgrade())
            .map(|state| state.activity)
    }

    fn cancel(&mut self, document: DocumentId) -> Option<&'static str> {
        self.0.iter_mut().rev().find_map(|entry| {
            let state = entry.state.upgrade()?;
            let activity = state.activity;
            if activity.document.is_some_and(|target| target != document) {
                return None;
            }
            entry
                .controller
                .as_mut()?
                .cancel()
                .then_some(activity.label)
        })
    }
}

impl Editor {
    /// Register an explicit command, independently of background jobs and LSP progress.
    pub fn start_activity(
        &mut self,
        label: &'static str,
        document: Option<DocumentId>,
    ) -> ActivityGuard {
        let redraw = self.redraw().clone();
        self.activities.start(label, document, &redraw, false)
    }

    /// Register user work whose future and queued result both honor cancellation.
    pub fn start_cancellable_activity(
        &mut self,
        label: &'static str,
        document: Option<DocumentId>,
    ) -> ActivityGuard {
        let redraw = self.redraw().clone();
        self.activities.start(label, document, &redraw, true)
    }

    /// Once a mutation has been accepted, let it finish under the same indicator.
    pub(crate) fn make_activity_committed(&mut self, guard: &mut ActivityGuard) {
        let state = Arc::downgrade(&guard.state);
        if let Some(entry) = self
            .activities
            .0
            .iter_mut()
            .find(|entry| entry.state.ptr_eq(&state))
        {
            guard.cancel = None;
            entry.controller = None;
        }
    }

    /// Interrupt the latest cancellable action for this document or the workspace.
    pub fn cancel_activity(&mut self, document: DocumentId) -> bool {
        let Some(label) = self.activities.cancel(document) else {
            return false;
        };
        self.set_status(format!("{label} cancelled"));
        self.redraw().request();
        true
    }

    /// Running actions in start order, including those still awaiting result application.
    pub fn activities(&self) -> impl Iterator<Item = Activity> + '_ {
        self.activities.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn guards_keep_concurrent_actions_independent_and_redraw_on_drop() {
        let redraw = event::Redraw::default();
        let mut first = Activities::default();
        let second = Activities::default();
        let formatting = first.start("Formatting", Some(DocumentId::default()), &redraw, false);
        let git = first.start("Git", None, &redraw, false);
        assert_eq!(
            first.iter().map(|a| a.label).collect::<Vec<_>>(),
            ["Formatting", "Git"]
        );
        assert!(second.iter().next().is_none());
        redraw.start_frame();
        drop(formatting);
        assert_eq!(first.iter().map(|a| a.label).collect::<Vec<_>>(), ["Git"]);
        tokio::time::timeout(std::time::Duration::from_secs(1), redraw.requested())
            .await
            .unwrap();
        drop(git);
        assert!(first.iter().next().is_none());
        let _next = first.start("Next", None, &redraw, false);
        assert_eq!(first.0.len(), 1);
    }
}
