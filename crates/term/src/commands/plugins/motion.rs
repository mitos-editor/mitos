//! Own the keys and transient labels for a WASM motion session.

use std::{collections::VecDeque, sync::Arc};

use anyhow::{ensure, Context as _, Result};
use editor_core::{graphemes, Selection, Tendril};
use plugins::{CharMotion, Completion, Edge, Key, LineMotion, Outcome, Viewport};
use stdx::rope::RopeExt as _;
use text_layout::text_annotations::Overlay;
use ui_core::input::{KeyCode, KeyEvent, KeyModifiers, MouseEventKind};
use view::{graphics::Rect, DocumentId, Editor, ViewId};

use crate::{
    commands::{self, movement, navigation},
    compositor::{Callback, Component, Compositor, Context, DrawContext, Event, EventResult},
    job, ui,
};

const ID: &str = "plugin-motion";
const MAX_VIEWPORT_BYTES: usize = 64 * 1024;
const MAX_PENDING_KEYS: usize = 16;

pub(in crate::commands) fn start(name: String, fallback: Option<CharMotion>) -> Callback {
    Box::new(move |compositor, cx| {
        if let Some(previous) = compositor.find::<MotionLayer>() {
            previous.clear_labels(cx.editor);
            compositor.remove(ID);
        }
        let (view, doc) = current_ref!(cx.editor);
        if doc.selection(view.id).len() > 1 {
            let Some(fallback) = fallback else {
                cx.editor
                    .set_error(|| "This plugin motion requires one selection");
                return;
            };
            let command = match fallback {
                CharMotion::Forward => movement::extend_next_char,
                CharMotion::Backward => movement::extend_prev_char,
                CharMotion::ForwardTill => movement::extend_till_char,
                CharMotion::BackwardTill => movement::extend_till_prev_char,
            };
            run_native(compositor, cx, command);
        } else {
            match MotionLayer::new(name, cx.editor) {
                Ok(layer) => compositor.push(Box::new(layer)),
                Err(error) => cx.editor.set_error(|| error.to_string()),
            }
        }
    })
}

fn run_native(compositor: &mut Compositor, cx: &mut Context, command: fn(&mut commands::Context)) {
    let mut context = commands::Context::from_ui(cx);
    command(&mut context);
    if let Some(next_key) = context.on_next_key_callback.take()
        && let Some(editor) = compositor.find::<ui::EditorView>()
    {
        editor.set_next_key_callback(next_key);
    }
    if let Some(callback) = context.take_callback() {
        callback(compositor, cx);
    }
    let padding = cx.editor.config().scroll.padding;
    let (view, doc) = current!(cx.editor);
    view.ensure_cursor_in_view(doc, padding);
}

struct MotionLayer {
    name: String,
    token: Arc<()>,
    command: Arc<plugins::Command>,
    document: DocumentId,
    view: ViewId,
    binding: u64,
    version: i32,
    selection: Selection,
    viewport: Arc<Viewport>,
    end: usize,
    query: String,
    queued: VecDeque<(Key, KeyEvent)>,
    pending: bool,
    closed: bool,
}

impl MotionLayer {
    fn new(name: String, editor: &Editor) -> Result<Self> {
        let (view, doc) = current_ref!(editor);
        let rope = doc.text().slice(..);
        let start = rope.line_to_char_idx(rope.char_to_line_idx(doc.view_offset(view.id).anchor));
        let last =
            (view.estimate_last_doc_line(doc) + 1).min(rope.len_lines(stdx::rope::LINE_TYPE));
        let end = if last == rope.len_lines(stdx::rope::LINE_TYPE) {
            rope.len_chars()
        } else {
            rope.line_to_char_idx(last)
        };
        let text = rope.slice_chars(start..end);
        u32::try_from(end)?;
        ensure!(
            text.len() <= MAX_VIEWPORT_BYTES,
            "too much visible text for a plugin motion"
        );
        let selection = doc.selection(view.id).clone();
        let cursor = selection.primary().cursor(rope);
        ensure!(
            (start..=end).contains(&cursor),
            "the cursor must be visible to use a plugin motion"
        );
        let viewport = Viewport {
            offset: start.try_into()?,
            text: text.to_string(),
            cursor: cursor.try_into()?,
            alphabet: editor
                .config()
                .jump_label_alphabet
                .iter()
                .take(128)
                .map(|&ch| ch as u32)
                .collect(),
        };
        let command = editor
            .plugin_commands()
            .get(&name)
            .context("plugin motion is no longer available")?
            .clone();
        Ok(Self {
            name,
            token: Arc::new(()),
            command,
            document: doc.id(),
            view: view.id,
            binding: view.binding_revision(),
            version: doc.version(),
            selection,
            viewport: Arc::new(viewport),
            end,
            query: String::new(),
            queued: VecDeque::new(),
            pending: false,
            closed: false,
        })
    }

    fn is_current(&self, editor: &Editor) -> bool {
        !self.closed
            && editor
                .plugin_commands()
                .get(&self.name)
                .is_some_and(|command| Arc::ptr_eq(&self.command, command))
            && editor.tree.focus() == self.view
            && editor.tree.try_get(self.view).is_some_and(|view| {
                view.binding_revision() == self.binding && view.document_id() == self.document
            })
            && editor.document(self.document).is_some_and(|doc| {
                doc.version() == self.version && doc.selection(self.view) == &self.selection
            })
    }

    fn clear_labels(&mut self, editor: &mut Editor) {
        self.closed = true;
        if let Some(doc) = editor.document_mut(self.document) {
            doc.remove_jump_labels(self.view);
        }
    }

    fn dispatch(&mut self, cx: &mut Context) -> Result<()> {
        if !self.pending
            && let Some((key, _)) = self.queued.pop_front()
        {
            let invocation = cx.editor.prepare_plugin_command(&self.name, Vec::new())?;
            let (query, viewport, token) = (
                self.query.clone(),
                self.viewport.clone(),
                self.token.clone(),
            );
            self.pending = true;
            cx.jobs.callback(async move {
                let completion = tokio::task::spawn_blocking(move || {
                    invocation.run_motion(&viewport, &query, key)
                })
                .await;
                Ok(job::Callback::ui(move |compositor, cx| {
                    complete(compositor, cx, &token, completion.map_err(Into::into));
                }))
            });
        }
        Ok(())
    }

    fn label_position(&self, position: u32) -> Result<usize> {
        let position = position as usize;
        ensure!(
            (self.viewport.offset as usize..self.end).contains(&position),
            "plugin motion position is outside its viewport"
        );
        Ok(position)
    }

    fn apply(&mut self, cx: &mut Context, outcome: Outcome) -> Result<Action> {
        match outcome {
            Outcome::Preview(preview) => {
                let mut labels = Vec::new();
                for label in preview.labels {
                    let position = self.label_position(label.position)?;
                    let character = char::from_u32(label.character)
                        .filter(|ch| !ch.is_control())
                        .context("invalid plugin motion label")?;
                    let mut grapheme = Tendril::new();
                    grapheme.push(character);
                    labels.push(Overlay::new(position, grapheme));
                }
                labels.sort_unstable_by_key(|label| label.char_idx);
                labels.dedup_by_key(|label| label.char_idx);
                doc_mut!(cx.editor, &self.document).set_jump_labels(self.view, labels);
                self.query = preview.query;
                self.dispatch(cx)?;
                Ok(Action::Stay)
            }
            Outcome::Jump(jump) => {
                let position = self.label_position(jump.position)?;
                let padding = cx.editor.config().scroll.padding;
                let (view, doc) = current!(cx.editor);
                let text = doc.text().slice(..);
                let position = graphemes::ensure_grapheme_boundary_prev(text, position);
                let target = match jump.edge {
                    Edge::Before => graphemes::prev_grapheme_boundary(text, position),
                    Edge::At => position,
                    Edge::After => graphemes::next_grapheme_boundary(text, position),
                };
                let range = self.selection.primary().put_cursor(text, target, true);
                navigation::push_jump(view, doc);
                doc.set_selection(view.id, range.into());
                view.ensure_cursor_in_view(doc, padding);
                Ok(Action::Close)
            }
            Outcome::Line(line) => Ok(Action::Line(line)),
            Outcome::Cancel => Ok(Action::Close),
        }
    }
}

enum Action {
    Stay,
    Close,
    Discard,
    Line(LineMotion),
}

fn complete(
    compositor: &mut Compositor,
    cx: &mut Context,
    token: &Arc<()>,
    completion: Result<Completion<Outcome>>,
) {
    let Some(layer) = compositor
        .find::<MotionLayer>()
        .filter(|layer| Arc::ptr_eq(&layer.token, token))
    else {
        return;
    };
    layer.pending = false;
    let result = if layer.is_current(cx.editor) {
        completion.and_then(
            |completion| match cx.editor.finish_plugin_motion(completion)? {
                Some(outcome) => layer.apply(cx, outcome),
                None => Ok(Action::Discard),
            },
        )
    } else {
        Ok(Action::Discard)
    };
    let action = match result {
        Ok(Action::Stay) => return,
        Ok(action) => action,
        Err(error) => {
            cx.editor
                .set_error(|| format!("'{}': {error:#}", layer.name));
            Action::Discard
        }
    };
    let remaining = std::mem::take(&mut layer.queued);
    layer.clear_labels(cx.editor);
    compositor.remove(ID);
    if let Action::Line(line) = action {
        let command = match line {
            LineMotion::Start => movement::extend_to_line_start,
            LineMotion::FirstNonblank => movement::extend_to_first_nonwhitespace,
            LineMotion::End => movement::extend_to_line_end,
            LineMotion::EndWithNewline => movement::extend_to_line_end_newline,
        };
        run_native(compositor, cx, command);
    }
    if !matches!(action, Action::Discard) {
        for (_, key) in remaining {
            compositor.replay_event(&Event::Key(key), cx);
        }
    }
}

impl Component for MotionLayer {
    fn id(&self) -> Option<&'static str> {
        Some(ID)
    }

    fn has_pending_keys(&self) -> bool {
        !self.closed
    }

    fn render(&mut self, _: Rect, _: &mut tui::buffer::Buffer, _: &mut DrawContext) {}

    fn update(&mut self, _: Rect, cx: &mut Context) {
        if !self.closed && !self.is_current(cx.editor) {
            self.clear_labels(cx.editor);
        }
    }

    fn handle_event(&mut self, event: &Event, cx: &mut Context) -> EventResult {
        if matches!(event, Event::IdleTimeout | Event::FocusGained)
            || matches!(event, Event::Mouse(mouse) if mouse.kind == MouseEventKind::Moved)
        {
            return EventResult::Ignored(None);
        }
        let remove: Callback = Box::new(|compositor, _| {
            compositor.remove(ID);
        });
        if !self.is_current(cx.editor) {
            self.clear_labels(cx.editor);
            return EventResult::Ignored(Some(remove));
        }
        let Event::Key(event) = event else {
            self.clear_labels(cx.editor);
            return EventResult::Ignored(Some(remove));
        };
        let key = match event.code {
            KeyCode::Esc => {
                self.clear_labels(cx.editor);
                return EventResult::Consumed(Some(remove));
            }
            KeyCode::Backspace => Key::Backspace,
            KeyCode::Enter => Key::Enter,
            KeyCode::Char(ch)
                if event.modifiers.difference(KeyModifiers::SHIFT).is_empty()
                    && !ch.is_control() =>
            {
                Key::Character(ch as u32)
            }
            _ => return EventResult::Consumed(None),
        };
        if self.queued.len() < MAX_PENDING_KEYS {
            self.queued.push_back((key, *event));
        }
        if let Err(error) = self.dispatch(cx) {
            cx.editor
                .set_error(|| format!("'{}': {error:#}", self.name));
            self.clear_labels(cx.editor);
            return EventResult::Consumed(Some(remove));
        }
        EventResult::Consumed(None)
    }
}
