//! Prepare newly visible buffers and draw terminal frames.

use std::{collections::HashSet, time::Duration};

use tokio::time::Instant;
use view::{graphics::Rect, Document, DocumentId};

use super::App;
use crate::{compositor, job::Callback};

const BACKGROUND_FRAME_DELAY: Duration = Duration::from_millis(33);
const PROGRESS_REFRESH: Duration = Duration::from_secs(1);
const SYNTAX_GRACE: Duration = Duration::from_millis(16);
const CALLBACK_BATCH_SIZE: usize = 64;

#[derive(Default)]
pub(super) struct RenderState {
    /// Documents presented in the previous frame, including unfocused splits.
    visible_documents: HashSet<DocumentId>,
    pub(super) requested: Option<Instant>,
    syntax_deadline: Option<Instant>,
    pub(super) animation_deadline: Option<Instant>,
    pub(super) terminal_progress_sent: Option<Instant>,
}

impl<B: tui::backend::Backend + tui::backend::BackendExt> App<B>
where
    B::Error: std::error::Error + Send + Sync + 'static,
{
    pub(super) fn request_frame(&mut self) {
        self.render_state.requested = Some(Instant::now());
    }

    pub(super) fn request_redraw(&mut self) {
        let due = Instant::now() + BACKGROUND_FRAME_DELAY;
        self.render_state.requested =
            Some(self.render_state.requested.map_or(due, |old| old.min(due)));
    }

    /// The ordinary event pump keeps progressing while a first frame waits for syntax.
    pub(super) fn frame_deadline(&mut self) -> Option<Instant> {
        let due = self.render_state.requested?;
        if due > Instant::now() {
            return Some(due);
        }
        if self.has_new_pending_syntax() {
            Some(
                *self
                    .render_state
                    .syntax_deadline
                    .get_or_insert_with(|| Instant::now() + SYNTAX_GRACE),
            )
        } else {
            self.render_state.syntax_deadline = None;
            Some(due)
        }
    }

    pub(super) fn update_components(&mut self) -> Rect {
        // Preparation may spawn work that finishes before drawing starts. Clear
        // only requests preceding this update; later completions need another turn.
        self.editor.begin_frame();
        let area = Rect::from(self.terminal.size().expect("Cannot read terminal size"));
        self.prepare_components(area);
        area
    }

    fn prepare_components(&mut self, area: Rect) {
        let config = self.config.load();
        let (compositor, mut cx) = self.compositor_with_context(&config);
        compositor.update(area, &mut cx);
        view::features::code_lenses::prepare_visible_code_lenses(cx.editor);
    }

    pub(super) fn draw_frame(&mut self, prepared_area: Rect) {
        if self.editor.should_close() {
            return;
        }
        let progress_deadline = self.update_terminal_progress();
        self.terminal
            .backend_mut()
            .start_sync()
            .expect("Cannot start synchronized rendering");
        if self.compositor.full_redraw {
            // Fullscreen resize also clears the screen and invalidates the back buffer.
            // Unlike clear(), it does not query the cursor position: that query can
            // block behind the event reader, which filters out cursor reports.
            let area = Rect::from(self.terminal.size().expect("Cannot read terminal size"));
            self.terminal
                .resize(area)
                .expect("Cannot clear the terminal");
            self.compositor.full_redraw = false;
        } else {
            self.terminal.autoresize().expect("Cannot resize terminal");
        }

        // The terminal can resize between preparation and drawing. Rebuild the
        // layout for the actual buffer while preserving redraws raised during preparation.
        let area = self.terminal.current_buffer_mut().area;
        if area != prepared_area {
            self.prepare_components(area);
        }

        let config = self.config.load();
        let mut draw = compositor::DrawContext {
            hyperlinks: Default::default(),
            cursor_exclusions: Vec::new(),
            config: &config,
            editor: &self.editor,
            interaction: &self.interaction,
            editor_cursor: None,
            animation_deadline: None,
            scroll: None,
            is_cursor_owner: false,
        };

        if let Some(due) = progress_deadline {
            draw.request_animation_at(due);
        }

        tui::terminal::draw_with_hyperlinks(&mut self.terminal, |buffer| {
            let cursor = self.compositor.render(buffer.area, buffer, &mut draw);
            (cursor, std::mem::take(draw.hyperlinks.get_mut()))
        })
        .unwrap();

        self.terminal.backend_mut().end_sync().unwrap();
        self.terminal.backend_mut().flush().unwrap();
        self.render_state.requested = None;
        self.render_state.syntax_deadline = None;
        self.render_state.animation_deadline = draw.animation_deadline;
        self.render_state.visible_documents.clear();
        self.render_state
            .visible_documents
            .extend(self.editor.tree.views().map(|(view, _)| view.document_id()));
    }

    fn update_terminal_progress(&mut self) -> Option<Instant> {
        let backend = self.terminal.backend_mut();
        if !backend.supports_progress() {
            return None;
        }
        let visible_at = self
            .editor
            .activities()
            .next()
            .map(|activity| activity.started + crate::ui::ACTIVITY_DELAY);
        let sent = &mut self.render_state.terminal_progress_sent;
        let now = Instant::now();
        let running = visible_at.is_some_and(|due| due <= now);
        if !running {
            if sent.take().is_some()
                && let Err(error) = backend.set_progress(false)
            {
                log::debug!("Could not clear terminal progress: {error}");
            }
            return visible_at;
        }
        if sent.is_none_or(|last| now >= last + PROGRESS_REFRESH) {
            if let Err(error) = backend.set_progress(true) {
                log::debug!("Could not report terminal progress: {error}");
            }
            *sent = Some(now);
        }
        sent.map(|last| last + PROGRESS_REFRESH)
    }

    /// Only newly visible documents may postpone a frame for pending syntax.
    fn has_new_pending_syntax(&self) -> bool {
        self.editor.tree.views().any(|(view, _)| {
            !self
                .render_state
                .visible_documents
                .contains(&view.document_id())
                && self
                    .editor
                    .document(view.document_id())
                    .is_some_and(Document::is_syntax_pending)
        })
    }

    /// Process a bounded batch without waiting for background work to finish.
    pub(super) fn drain_ready_callbacks(&mut self) -> usize {
        let mut handled = 0;
        for _ in 0..CALLBACK_BATCH_SIZE {
            let Ok(callback) = self.jobs.callbacks.try_recv() else {
                break;
            };
            handled += 1;
            self.apply_callback(Ok(Some(callback)));
        }
        handled
    }

    pub(super) fn apply_callback(&mut self, callback: anyhow::Result<Option<Callback>>) {
        let outcome = self.jobs.handle_callback(
            crate::config::Context {
                current: &self.config.load(),
                updates: &self.config_updates.0,
            },
            &mut self.editor,
            &mut self.interaction,
            &mut self.compositor,
            callback,
        );
        match outcome {
            view::callbacks::CallbackOutcome::Redraw => self.request_redraw(),
            view::callbacks::CallbackOutcome::Frame => self.request_frame(),
            view::callbacks::CallbackOutcome::None => {}
        }
    }
}

#[cfg(test)]
mod tests;
