//! Terminal command context, next-key callbacks, and job/compositor adapters.

use std::{future::Future, num::NonZeroUsize};

use ui_core::input::KeyEvent;
use view::{info::Info, Editor};

use crate::{
    compositor::{self, Component, Compositor},
    job::{self, Callback, Jobs},
};

pub type OnKeyCallback = Box<dyn FnOnce(&mut Context, KeyEvent)>;

/// A single key continuation owns its help, even when it asks for another key.
pub struct PendingKey {
    pub(crate) callback: OnKeyCallback,
    pub(crate) help: Option<Info>,
}

pub struct Context<'a> {
    pub config: crate::config::Context<'a>,
    pub register: Option<char>,
    pub count: Option<NonZeroUsize>,
    pub editor: &'a mut Editor,
    pub interaction: &'a mut crate::compositor::InteractionState,

    pub callback: Vec<crate::compositor::Callback>,
    pub pending_key: Option<PendingKey>,
    pub jobs: &'a mut Jobs,
}

impl<'a> Context<'a> {
    pub(crate) fn from_ui(cx: &'a mut compositor::Context<'_>) -> Self {
        Self {
            config: cx.config,
            register: None,
            count: None,
            editor: cx.editor,
            interaction: cx.interaction,
            callback: Vec::new(),
            pending_key: None,
            jobs: cx.jobs,
        }
    }

    pub(crate) fn as_ui(&mut self) -> compositor::Context<'_> {
        compositor::Context {
            config: self.config,
            editor: self.editor,
            interaction: self.interaction,
            jobs: self.jobs,
            scroll: None,
            image_picker: None,
            is_cursor_owner: false,
        }
    }

    /// Collect pending compositor work without consuming a next-key continuation.
    pub(crate) fn take_callback(&mut self) -> Option<compositor::Callback> {
        if self.callback.is_empty() {
            return None;
        }
        let callbacks = std::mem::take(&mut self.callback);
        Some(Box::new(move |compositor, cx| {
            for callback in callbacks {
                callback(compositor, cx);
            }
        }))
    }

    pub(crate) fn flush_completion_updates(&mut self) {
        while let Some(update) = view::features::completion::next_update(self.editor) {
            self.callback.push(Box::new(move |compositor, cx| {
                crate::handlers::completion::apply_update(cx.editor, compositor, update);
            }));
        }
    }

    /// Push a new component onto the compositor.
    pub fn push_layer(&mut self, component: Box<dyn Component>) {
        self.callback
            .push(Box::new(|compositor: &mut Compositor, _| {
                compositor.push(component)
            }));
    }

    /// Replace a named interaction, dropping any requests owned by its previous UI.
    pub(crate) fn replace_or_push_layer<T: Component>(&mut self, id: &'static str, component: T) {
        self.callback.push(Box::new(move |compositor, _| {
            compositor.replace_or_push(id, component);
        }));
    }

    #[inline]
    pub fn on_next_key(&mut self, callback: impl FnOnce(&mut Context, KeyEvent) + 'static) {
        self.on_next_key_with_help(None, callback);
    }

    pub(crate) fn on_next_key_with_help(
        &mut self,
        help: impl Into<Option<Info>>,
        callback: impl FnOnce(&mut Context, KeyEvent) + 'static,
    ) {
        self.pending_key = Some(PendingKey {
            callback: Box::new(callback),
            help: help.into(),
        });
    }

    #[inline]
    pub fn callback<T, F>(
        &mut self,
        call: impl Future<Output = lsp_client::Result<T>> + 'static + Send,
        callback: F,
    ) where
        T: Send + 'static,
        F: FnOnce(&mut Editor, &mut Compositor, T) + Send + 'static,
    {
        self.jobs.callback(make_job_callback(call, callback));
    }

    /// Returns 1 if no explicit count was provided
    #[inline]
    pub fn count(&self) -> usize {
        self.count.map_or(1, |v| v.get())
    }
}

#[inline]
pub(super) fn make_job_callback<T, F>(
    call: impl Future<Output = lsp_client::Result<T>> + 'static + Send,
    callback: F,
) -> std::pin::Pin<Box<impl Future<Output = Result<Callback, anyhow::Error>>>>
where
    T: Send + 'static,
    F: FnOnce(&mut Editor, &mut Compositor, T) + Send + 'static,
{
    Box::pin(async move {
        let response = call.await?;
        let call: job::Callback = Callback::ui(move |compositor, cx| {
            let editor = &mut *cx.editor;
            callback(editor, compositor, response)
        });
        Ok(call)
    })
}
