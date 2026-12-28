use std::{
    sync::{atomic, Arc},
    time::Duration,
};

use event::Latest;

use crate::{
    compositor::{Compositor, Context},
    job,
    ui::overlay::Overlay,
};

use super::{DynQueryCallback, Picker};

pub(super) struct DynamicQueryChange {
    pub query: Arc<str>,
    pub is_paste: bool,
}

/// Whether queued work replaces a query or refreshes its existing rows.
#[derive(Clone, Copy)]
pub(super) enum QueryKind {
    Replace,
    Refresh,
}

/// One dynamic source owns its debounce channel, pending intent, and running request.
pub(super) struct DynamicQuery {
    handler: Arc<Latest<Option<DynamicQueryChange>>>,
    request: event::TaskController,
    pending: Option<QueryKind>,
}

impl DynamicQuery {
    pub fn new(handler: Arc<Latest<Option<DynamicQueryChange>>>, query: Arc<str>) -> Self {
        // Treat the initial query as a paste, without invalidating existing injectors.
        handler.send(Some(DynamicQueryChange {
            query,
            is_paste: true,
        }));
        Self {
            handler,
            request: event::TaskController::new(),
            pending: Some(QueryKind::Replace),
        }
    }

    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn suspend(&mut self) {
        self.pending = None;
        self.handler.send(None);
        self.request.cancel();
    }

    pub fn schedule(
        &mut self,
        change: DynamicQueryChange,
        kind: Option<QueryKind>,
        version: &atomic::AtomicUsize,
    ) {
        if let Some(kind) = kind {
            self.pending = Some(kind);
            self.request.cancel();
            version.fetch_add(1, atomic::Ordering::Relaxed);
        } else if self.pending.is_none() {
            // Secondary filters alone never restart a running provider.
            return;
        }
        self.handler.send(Some(change));
    }
}

pub(super) struct DynamicQueryHandler<T: 'static + Send + Sync, D: 'static + Send + Sync> {
    callback: Arc<DynQueryCallback<T, D>>,
    jobs: job::JobSender,
    picker_version: Arc<atomic::AtomicUsize>,
    // Duration used as a debounce.
    // Defaults to 100ms if not provided via `Picker::with_dynamic_query`. Callers may want to set
    // this higher if the dynamic query is expensive - for example global search.
    debounce: Duration,
}

impl<T: 'static + Send + Sync, D: 'static + Send + Sync> DynamicQueryHandler<T, D> {
    pub(super) fn new(
        callback: DynQueryCallback<T, D>,
        duration_ms: Option<u64>,
        jobs: job::JobSender,
        picker_version: Arc<atomic::AtomicUsize>,
    ) -> Self {
        Self {
            callback: Arc::new(callback),
            jobs,
            picker_version,
            debounce: Duration::from_millis(duration_ms.unwrap_or(100)),
        }
    }

    pub(super) fn spawn(self) -> Arc<Latest<Option<DynamicQueryChange>>> {
        let handler = Arc::new(self);
        Latest::spawn(move |change| {
            let handler = handler.clone();
            async move {
                if let Some(change) = change {
                    handler.queue(change).await;
                }
            }
        })
    }

    async fn queue(&self, change: DynamicQueryChange) {
        let DynamicQueryChange { query, is_paste } = change;
        if !is_paste {
            tokio::time::sleep(self.debounce).await;
        }
        let callback = self.callback.clone();
        let picker_version = self.picker_version.clone();
        let version = picker_version.load(atomic::Ordering::Relaxed);

        let publish = move |compositor: &mut Compositor, cx: &mut Context| {
            let editor = &mut *cx.editor;
            let Some(Overlay {
                content: picker, ..
            }) = compositor.find::<Overlay<Picker<T, D>>>()
            else {
                return;
            };
            if !Arc::ptr_eq(&picker.results.version, &picker_version)
                || picker.results.version.load(atomic::Ordering::Relaxed) != version
            {
                return;
            }
            if picker.primary_query() != query {
                return;
            }
            let Some(dynamic_query) = &mut picker.dynamic_query else {
                return;
            };
            let Some(kind) = dynamic_query.pending.take() else {
                return;
            };
            // Only invalidate injectors when a live query starts its provider.
            picker_version.fetch_add(1, atomic::Ordering::Relaxed);
            let refresh = matches!(kind, QueryKind::Refresh);
            let cancel = dynamic_query.request.restart();
            let injector = if refresh {
                picker.refresh_injector()
            } else {
                picker.results.discard_pending();

                picker.results.preserve_selection = false;
                picker.results.matcher.restart(false);
                picker.injector()
            };
            let get_options = (callback)(
                &query,
                editor,
                picker.results.editor_data.clone(),
                &injector,
            );
            tokio::spawn(async move {
                match event::cancelable_future(get_options, &cancel).await {
                    Some(Ok(())) => injector.complete(),
                    Some(Err(err)) => {
                        injector.fail();
                        log::info!("Dynamic request failed: {err}");
                    }
                    None => injector.pause(),
                }
                // NOTE: the Drop implementation of Injector will request a redraw when the
                // injector falls out of scope here so the count can show the final total.
            });
        };
        self.jobs.send(publish).await;
    }
}

#[cfg(test)]
#[path = "dynamic_query_tests.rs"]
mod tests;
