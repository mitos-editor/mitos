use crate::compositor::DrawContext;
use crate::keymap::KeyTrieNodeExt as _;
mod render;
mod resize;
use super::highlights::primary_native_cursor_kind;
use crate::repeat::InsertEvent;
use crate::{
    commands::{self, OnKeyCallback},
    compositor::{Component, Context, Cursor, Event, EventResult},
    events::OnModeSwitch,
    key,
    keymap::{consume_count_key, KeymapResult, Keymaps},
    ui::{layout::ApplicationLayout, Completion},
};
use render::{PaneOptions, PaneRenderer};
use stdx::rope::RopeExt as _;

use editor_config::BufferLine;
use editor_core::{movement::Direction, unicode::width::UnicodeWidthStr, Range, Selection};
use std::num::NonZeroUsize;
use tokio::time::Instant;
use ui_core::{
    input::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    keyboard::{KeyCode, KeyModifiers},
};
use view::{
    document::Mode,
    features::completion::CompletionItem,
    graphics::{Modifier, Rect},
    Editor,
};

use tui::{
    buffer::Buffer as Surface,
    layout::{Alignment, Constraint, Layout},
    widgets::{Paragraph, Widget},
};

/// Keymap actions following a deferred command run through the same mode and repeat handling.
#[derive(Default)]
pub(crate) struct RemainingKeys {
    pub commands: std::vec::IntoIter<commands::MappableCommand>,
    pub count: Option<NonZeroUsize>,
    pub register: Option<char>,
}

impl RemainingKeys {
    pub(crate) fn resume(
        mut self,
        compositor: &mut crate::compositor::Compositor,
        cx: &mut Context,
    ) {
        let Some(first) = self.commands.next() else {
            return;
        };
        if cx.editor.should_close() {
            return;
        }
        let Some(editor) = compositor.find::<EditorView>() else {
            return;
        };
        let mut context = commands::Context::from_ui(cx);
        context.count = self.count;
        context.register = self.register;
        editor.execute_keys(&mut context, first, self.commands);
        if let Some(next) = context.on_next_key_callback.take() {
            editor.set_next_key_callback(next);
        }
        let callback = context.take_callback();
        if !cx.editor.should_close() {
            finish_input(cx.editor);
            if let Some(callback) = callback {
                callback(compositor, cx);
            }
        }
    }
}

/// Keep insert-mode edits together until the user leaves insert mode.
fn finish_input(editor: &mut Editor) {
    editor.ensure_cursor_in_view(editor.tree.focus());
    if editor.mode() != Mode::Insert {
        editor.commit_changes();
    }
}

pub struct EditorView {
    pub(super) sidebar: Option<super::sidebar::Sidebar>,
    sidebar_area: Option<Rect>,
    resizing: Option<resize::Resize>,
    pub keymaps: Keymaps,
    pending_auto_info_since: Option<Instant>,
    on_next_key: Option<OnKeyCallback>,
    pseudo_pending: Vec<KeyEvent>,
    pub(crate) repeat: crate::repeat::RepeatController,
    pub(crate) completion: Option<Completion>,
    renderer: PaneRenderer,
    pub(super) inlay_mouse: super::inlay_hints::MouseHints,
    /// Tracks if the terminal window is focused by reaction to terminal focus events
    terminal_focused: bool,
}

impl EditorView {
    pub fn new(keymaps: Keymaps) -> Self {
        Self {
            sidebar: None,
            sidebar_area: None,
            resizing: None,
            keymaps,
            pending_auto_info_since: None,
            on_next_key: None,
            pseudo_pending: Vec::new(),
            repeat: crate::repeat::RepeatController::default(),
            completion: None,
            renderer: PaneRenderer::default(),
            inlay_mouse: Default::default(),
            terminal_focused: true,
        }
    }

    pub(crate) fn focus_sidebar(&mut self, editor: &mut Editor) {
        editor.cancel_completions();
        self.clear_completion(editor);
        self.keymaps.reset();
        self.pending_auto_info_since = None;
        self.on_next_key = None;
        self.pseudo_pending.clear();
        editor.autoinfo = None;
        self.open_sidebar(editor);
        if let Some(sidebar) = &mut self.sidebar {
            sidebar.focus();
        }
    }

    fn open_sidebar(&mut self, editor: &mut Editor) {
        if self.sidebar.is_none() {
            match super::sidebar::Sidebar::new(editor) {
                Ok(sidebar) => self.sidebar = Some(sidebar),
                Err(error) => editor.set_error(|| error.to_string()),
            }
        }
        editor.sidebar_open = self.sidebar.is_some();
    }

    pub(crate) fn focus_visible_sidebar(&mut self, editor: &mut Editor) -> bool {
        if let Some(sidebar) = &mut self.sidebar
            && sidebar.visible()
            && self.sidebar_area.is_some()
        {
            self.focus_sidebar(editor);
            true
        } else {
            false
        }
    }

    pub(crate) fn switch_sidebar_focus(&mut self, editor: &mut Editor) {
        if self.sidebar_focused() {
            self.sidebar.as_mut().unwrap().focus_buffer();
        } else {
            self.focus_sidebar(editor);
        }
    }

    pub(crate) fn toggle_sidebar(&mut self, editor: &mut Editor) {
        if let Some(sidebar) = &mut self.sidebar
            && sidebar.visible()
        {
            sidebar.hide(editor);
        } else {
            self.focus_sidebar(editor);
        }
    }

    fn layout(&self, editor: &Editor, area: Rect) -> (ApplicationLayout, Option<Rect>) {
        let mut layout = editor_layout(editor, area);
        let sidebar = self
            .sidebar
            .as_ref()
            .and_then(|sidebar| sidebar.layout(&mut layout));
        (layout, sidebar)
    }

    fn sidebar_focused(&self) -> bool {
        self.sidebar
            .as_ref()
            .is_some_and(|sidebar| sidebar.focused())
    }

    pub(crate) fn set_next_key_callback(&mut self, callback: commands::OnKeyCallback) {
        self.on_next_key = Some(callback);
    }

    pub(crate) fn record_insert_event(&mut self, event: InsertEvent) {
        self.repeat.record(event);
    }

    /// Handle events by looking them up in `self.keymaps`. Returns None
    /// if event was handled (a command was executed or a subkeymap was
    /// activated). Only KeymapResult::{NotFound, Cancelled} is returned
    /// otherwise.
    fn handle_keymap_event(
        &mut self,
        mode: Mode,
        cxt: &mut commands::Context,
        event: KeyEvent,
    ) -> Option<KeymapResult> {
        self.pseudo_pending.extend(self.keymaps.pending());
        let key_result = self.keymaps.get(mode, event);
        cxt.editor.autoinfo = self.keymaps.sticky();
        self.pending_auto_info_since = None;

        match key_result {
            KeymapResult::Matched(command) => {
                self.execute_keys(cxt, command, Default::default());
            }
            KeymapResult::Pending(node) => {
                if !node.is_sticky {
                    self.pending_auto_info_since = Some(Instant::now());
                }
                cxt.editor.autoinfo = Some(node.infobox());
            }
            KeymapResult::MatchedSequence(commands) => {
                let mut commands = commands.into_iter();
                if let Some(first) = commands.next() {
                    self.execute_keys(cxt, first, commands);
                }
            }
            KeymapResult::NotFound if mode == Mode::Normal => {
                let key = event.to_string();
                let mut matches = cxt.editor.plugin_commands().iter().filter(|(_, spec)| {
                    spec.rules.key.as_ref() == Some(&key)
                        && cxt.editor.plugin_command_available(spec)
                });
                let Some((name, spec)) = matches.next() else {
                    return Some(key_result);
                };
                if matches.next().is_some() {
                    return Some(key_result);
                }
                let command = commands::MappableCommand::Typable {
                    name: name.clone(),
                    args: String::new(),
                    doc: spec.description.clone(),
                };
                self.execute_keys(cxt, command, Default::default());
            }
            KeymapResult::NotFound | KeymapResult::Cancelled(_) => return Some(key_result),
        }
        None
    }

    fn execute_keys(
        &mut self,
        cxt: &mut commands::Context,
        mut command: commands::MappableCommand,
        mut commands: std::vec::IntoIter<commands::MappableCommand>,
    ) {
        let mut last_mode = cxt.editor.mode();
        loop {
            command.execute_in_sequence(cxt, &mut commands);
            if cxt.editor.should_close() {
                return;
            }

            let current_mode = cxt.editor.mode();
            if current_mode != last_mode {
                cxt.editor
                    .events()
                    .clone()
                    .dispatch(OnModeSwitch {
                        old_mode: last_mode,
                        new_mode: current_mode,
                        cx: cxt,
                    })
                    .report_to(cxt.editor.status_sender());

                // HAXX: if we just entered insert mode from normal, clear key buf
                // and record the command that got us into this mode.
                if current_mode == Mode::Insert {
                    // how we entered insert mode is important, and we should track that so
                    // we can repeat the side effect.
                    self.repeat.start_insert(command);
                }
            }

            last_mode = current_mode;
            let Some(next) = commands.next() else { break };
            command = next;
        }
    }

    pub(crate) fn insert_mode(
        &mut self,
        cx: &mut commands::Context,
        event: KeyEvent,
    ) -> Result<(), view::editing::EditError> {
        if let Some(keyresult) = self.handle_keymap_event(Mode::Insert, cx, event) {
            match keyresult {
                KeymapResult::NotFound => {
                    if let Some(ch) = event.char() {
                        commands::insert::try_insert_char(cx, ch)?
                    }
                }
                KeymapResult::Cancelled(pending) => {
                    for ev in pending {
                        match ev.char() {
                            Some(ch) => commands::insert::try_insert_char(cx, ch)?,
                            None => {
                                if let KeymapResult::Matched(command) =
                                    self.keymaps.get(Mode::Insert, ev)
                                {
                                    command.execute(cx);
                                }
                            }
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
        Ok(())
    }

    fn command_mode(&mut self, mode: Mode, cxt: &mut commands::Context, event: KeyEvent) {
        if consume_count_key(&mut cxt.interaction.count, event, || {
            !self.keymaps.contains_key(mode, event)
        }) {
            return;
        }
        match event {
            // special handling for repeat operator
            key!('.') if self.keymaps.pending().is_empty() => {
                if let Some(plan) = self.repeat.begin_replay() {
                    let count = cxt.interaction.count.map_or(1, NonZeroUsize::into);
                    let result = plan.replay(cxt, count, |cx, key| self.insert_mode(cx, key));
                    self.repeat.end_replay();
                    if let Err(error) = result {
                        cxt.editor.set_error(|| error.to_string());
                    }
                }
                cxt.interaction.count = None;
            }
            _ => {
                // Consume pending choices for this invocation; retain unfinished keymaps below.
                cxt.count = cxt.interaction.count.take();
                cxt.register = cxt.interaction.selected_register.take();

                self.handle_keymap_event(mode, cxt, event);

                if !self.keymaps.pending().is_empty() {
                    cxt.interaction.count = cxt.count;
                    cxt.interaction.selected_register = cxt.register.take();
                }
            }
        }
    }

    pub fn set_completion(
        &mut self,
        editor: &mut Editor,
        items: Vec<CompletionItem>,
        session: view::features::completion::CompletionSession,
        size: Rect,
    ) -> Option<Rect> {
        let mut completion = Completion::new(editor, items, session.clone());

        if completion.is_empty() || !editor.begin_completion(&session) {
            // skip if we got no completion results
            return None;
        }

        let area = completion.area(size, editor);
        self.record_insert_event(InsertEvent::TriggerCompletion);

        // TODO : propagate required size on resize to completion too
        self.completion = Some(completion);
        Some(area)
    }

    pub fn clear_completion(&mut self, editor: &mut Editor) {
        self.completion = None;
        if let Some(applied) = editor.finish_completion() {
            self.record_insert_event(InsertEvent::CompletionApply(applied));
        }
    }

    pub fn handle_idle_timeout(&mut self, cx: &mut commands::Context) -> EventResult {
        view::features::inlay_hints::refresh(cx.editor);

        EventResult::Ignored(None)
    }
}

/// Whether the focused doc's workspace is in restricted mode and running `trust` would
/// change something visible at the workspace level.
fn workspace_trust_indicator_visible(editor: &Editor) -> bool {
    if editor.workspace_trust.implicit_level() == workspace::trust::ImplicitTrustLevel::Insecure {
        return false;
    }
    let (_, doc) = view::current_ref!(editor);
    editor
        .workspace_trust
        .restricted_for_doc(doc.workspace_root(), doc.servers_to_load())
}

impl EditorView {
    /// must be called whenever the editor processed input that
    /// is not a `KeyEvent`. In these cases any pending keys/on next
    /// key callbacks must be canceled.
    fn handle_non_key_input(&mut self, cxt: &mut commands::Context) {
        cxt.editor.status_msg = None;
        cxt.editor.reset_idle_timer();
        // HACKS: create a fake key event that will never trigger any actual map
        // and therefore simply acts as "dismiss"
        let null_key_event = KeyEvent {
            code: KeyCode::Null,
            modifiers: KeyModifiers::empty(),
        };
        // dismiss any pending keys
        if let Some(on_next_key) = self.on_next_key.take() {
            on_next_key(cxt, null_key_event);
        }
        self.handle_keymap_event(cxt.editor.mode(), cxt, null_key_event);
        self.pseudo_pending.clear();
    }

    fn handle_mouse_event(
        &mut self,
        event: &MouseEvent,
        cxt: &mut commands::Context,
    ) -> EventResult {
        if event.kind == MouseEventKind::Moved {
            let (row, column) = (event.row, event.column);
            return EventResult::Ignored(Some(Box::new(move |compositor, cx| {
                super::inlay_hints::mouse_moved(compositor, cx, row, column);
            })));
        }
        if event.kind == MouseEventKind::Down(MouseButton::Left) {
            // A release may have been lost while another window had focus.
            self.inlay_mouse.pressed = false;
        }
        if self.inlay_mouse.pressed {
            match event.kind {
                MouseEventKind::Up(MouseButton::Left) => {
                    self.inlay_mouse.pressed = false;
                    return EventResult::Consumed(None);
                }
                MouseEventKind::Drag(MouseButton::Left) => return EventResult::Consumed(None),
                _ => {}
            }
        }
        if event.kind == MouseEventKind::Down(MouseButton::Left)
            && (event.modifiers.is_empty() || event.modifiers == KeyModifiers::CONTROL)
            && let Some((view, hit)) =
                super::inlay_hints::mouse_hit_at(cxt.editor, event.row, event.column)
        {
            self.handle_non_key_input(cxt);
            self.inlay_mouse.pressed = true;
            let (row, column, follow) = (
                event.row,
                event.column,
                event.modifiers == KeyModifiers::CONTROL,
            );
            return EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                if !hit.target.is_current(cx.editor) {
                    return;
                }
                super::inlay_hints::mouse_clicked(compositor, cx, view, row, column, follow);
            })));
        }
        if event.kind != MouseEventKind::Moved {
            self.handle_non_key_input(cxt)
        }

        let config = cxt.editor.config();
        let MouseEvent {
            kind,
            row,
            column,
            modifiers,
            ..
        } = *event;

        let pos_and_view = |editor: &Editor, row, column, ignore_virtual_text| {
            editor.tree.views().find_map(|(view, _focus)| {
                view.pos_at_screen_coords(
                    &editor.documents[&view.document_id()],
                    row,
                    column,
                    ignore_virtual_text,
                )
                .map(|pos| (pos, view.id))
            })
        };

        let gutter_coords_and_view = |editor: &Editor, row, column| {
            editor.tree.views().find_map(|(view, _focus)| {
                view.gutter_coords_at_screen_coords(
                    &editor.documents[&view.document_id()],
                    row,
                    column,
                )
                .map(|coords| (coords, view.id))
            })
        };

        match kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let editor = &mut cxt.editor;

                if let Some((pos, view_id)) = pos_and_view(editor, row, column, true) {
                    editor.focus(view_id);

                    let prev_view_id = view!(editor).id;
                    let mode = editor.mode();
                    let doc = doc_mut!(editor, &view!(editor, view_id).document_id());

                    if modifiers == KeyModifiers::ALT {
                        let selection = doc.selection(view_id).clone();
                        doc.set_selection(view_id, selection.push(Range::point(pos)));
                    } else if mode == Mode::Select {
                        // Discards non-primary selections for consistent UX with normal mode
                        let primary = doc.selection(view_id).primary().put_cursor(
                            doc.text().slice(..),
                            pos,
                            true,
                        );
                        cxt.interaction.mouse_down_range = Some(primary);
                        doc.set_selection(view_id, Selection::single(primary.anchor, primary.head));
                    } else {
                        doc.set_selection(view_id, Selection::point(pos));
                    }

                    if view_id != prev_view_id {
                        self.clear_completion(editor);
                    }

                    editor.ensure_cursor_in_view(view_id);

                    return EventResult::Consumed(None);
                }

                if let Some((coords, view_id)) = gutter_coords_and_view(editor, row, column) {
                    editor.focus(view_id);

                    let (view, doc) = current!(cxt.editor);

                    let Some(path) = doc.path().map(ToOwned::to_owned) else {
                        return EventResult::Ignored(None);
                    };

                    if let Some(char_idx) =
                        view.pos_at_visual_coords(doc, coords.row as u16, coords.col as u16, true)
                    {
                        let line = doc.text().char_to_line_idx(char_idx);
                        commands::dap_toggle_breakpoints_impl(cxt, path, &[line]);
                        return EventResult::Consumed(None);
                    }
                }

                EventResult::Ignored(None)
            }

            MouseEventKind::Drag(MouseButton::Left) => {
                let (view, doc) = current!(cxt.editor);

                let pos = match view.pos_at_screen_coords(doc, row, column, true) {
                    Some(pos) => pos,
                    None => return EventResult::Ignored(None),
                };

                let mut selection = doc.selection(view.id).clone();
                let primary = selection.primary_mut();
                *primary = primary.put_cursor(doc.text().slice(..), pos, true);
                doc.set_selection(view.id, selection);
                let view_id = view.id;
                cxt.editor.ensure_cursor_in_view(view_id);
                EventResult::Consumed(None)
            }

            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let direction = match event.kind {
                    MouseEventKind::ScrollUp => Direction::Backward,
                    MouseEventKind::ScrollDown => Direction::Forward,
                    _ => unreachable!(),
                };

                let Some((_, view_id)) = pos_and_view(cxt.editor, row, column, false) else {
                    return EventResult::Ignored(None);
                };
                let behaviour = if cxt.editor.mode() == Mode::Select {
                    editor_core::movement::Movement::Extend
                } else {
                    editor_core::movement::Movement::Move
                };
                cxt.editor.scroll_view(
                    view_id,
                    config.scroll.wheel_lines.unsigned_abs(),
                    direction,
                    view::editing::movement::ScrollCursor::KeepVisible,
                    behaviour,
                );

                EventResult::Consumed(None)
            }

            MouseEventKind::Up(MouseButton::Left) => {
                if !config.mouse.middle_click_paste {
                    return EventResult::Ignored(None);
                }

                let (view, doc) = current!(cxt.editor);

                let should_yank = match cxt.interaction.mouse_down_range.take() {
                    Some(down_range) => doc.selection(view.id).primary() != down_range,
                    None => {
                        // This should not happen under normal cases. We fall back to the original
                        // behavior of yanking on non-single-char selections.
                        doc.selection(view.id)
                            .primary()
                            .slice(doc.text().slice(..))
                            .len_chars()
                            > 1
                    }
                };

                if should_yank {
                    commands::yank_main_selection_to_register(
                        cxt.editor,
                        config.mouse.yank_register,
                    );
                    EventResult::Consumed(None)
                } else {
                    EventResult::Ignored(None)
                }
            }

            MouseEventKind::Up(MouseButton::Right) => {
                if let Some((pos, view_id)) = gutter_coords_and_view(cxt.editor, row, column) {
                    cxt.editor.focus(view_id);

                    if let Some((pos, _)) = pos_and_view(cxt.editor, row, column, true) {
                        doc_mut!(cxt.editor).set_selection(view_id, Selection::point(pos));
                    } else {
                        let (view, doc) = current!(cxt.editor);

                        if let Some(pos) = view.pos_at_visual_coords(doc, pos.row as u16, 0, true) {
                            doc.set_selection(view_id, Selection::point(pos));
                            match modifiers {
                                KeyModifiers::ALT => {
                                    commands::MappableCommand::debug_edit_breakpoint_log_message
                                        .execute(cxt)
                                }
                                _ => commands::MappableCommand::debug_edit_breakpoint_condition
                                    .execute(cxt),
                            };
                        }
                    }

                    cxt.editor.ensure_cursor_in_view(view_id);
                    return EventResult::Consumed(None);
                }
                EventResult::Ignored(None)
            }

            MouseEventKind::Up(MouseButton::Middle) => {
                let editor = &mut cxt.editor;
                if !config.mouse.middle_click_paste {
                    return EventResult::Ignored(None);
                }

                if modifiers == KeyModifiers::ALT {
                    commands::replace_selections_with_register(
                        cxt.editor,
                        config.mouse.yank_register,
                        cxt.count(),
                    );

                    return EventResult::Consumed(None);
                }

                if let Some((pos, view_id)) = pos_and_view(editor, row, column, true) {
                    let doc = doc_mut!(editor, &view!(editor, view_id).document_id());
                    doc.set_selection(view_id, Selection::point(pos));
                    cxt.editor.focus(view_id);

                    commands::paste(
                        cxt.editor,
                        config.mouse.yank_register,
                        editor_core::transform::PastePosition::Before,
                        cxt.count(),
                    );

                    return EventResult::Consumed(None);
                }

                EventResult::Ignored(None)
            }

            _ => EventResult::Ignored(None),
        }
    }
    fn on_next_key(&mut self, ctx: &mut commands::Context, event: KeyEvent) -> bool {
        if let Some(callback) = self.on_next_key.take() {
            callback(ctx, event);
            true
        } else {
            false
        }
    }
}

fn editor_layout(editor: &Editor, area: Rect) -> ApplicationLayout {
    let config = editor.config();
    let use_bufferline = match config.bufferline.show {
        BufferLine::Always => true,
        BufferLine::Multiple if editor.documents.len() > 1 => true,
        _ => false,
    };
    ApplicationLayout::new(
        area,
        use_bufferline,
        config.statusline.global,
        config.command_line,
    )
}

impl Component for EditorView {
    fn handle_event(
        &mut self,
        event: &Event,
        context: &mut crate::compositor::Context,
    ) -> EventResult {
        if matches!(event, Event::Resize(_, _) | Event::FocusLost) {
            self.inlay_mouse.clear();
            context
                .jobs
                .sender()
                .enqueue(crate::job::Callback::ui(|compositor, _| {
                    super::inlay_hints::remove_hover(compositor);
                }));
        }
        if self.handle_resize_event(event, context) {
            return EventResult::Consumed(None);
        }
        if let Event::Mouse(mouse) = event {
            let in_sidebar = self.sidebar_area.is_some_and(|area| {
                mouse.column >= area.x
                    && mouse.column < area.right()
                    && mouse.row >= area.y
                    && mouse.row < area.bottom()
            });
            if !context.editor.config().mouse.enable {
                return EventResult::Consumed(None);
            }
            if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
                if in_sidebar && !self.sidebar_focused() {
                    let callback = {
                        let mut cx = commands::Context::from_ui(context);
                        self.handle_non_key_input(&mut cx);
                        cx.interaction.count = None;
                        cx.interaction.selected_register = None;
                        cx.take_callback()
                    };
                    self.focus_visible_sidebar(context.editor);
                    return EventResult::Consumed(callback);
                } else if !in_sidebar && let Some(sidebar) = &mut self.sidebar {
                    sidebar.focus_buffer();
                }
            }
            if in_sidebar {
                return self.sidebar.as_mut().unwrap().handle_event(event, context);
            }
        }
        if self.sidebar_focused() && matches!(event, Event::Key(_) | Event::Paste(_)) {
            return self.sidebar.as_mut().unwrap().handle_event(event, context);
        }
        let mut cx = commands::Context::from_ui(context);

        // Lifecycle updates may be queued while input is already ready. Never let
        // a stale menu consume input after its shared session was invalidated.
        if self.completion.is_some() && !view::features::completion::is_active(cx.editor) {
            self.clear_completion(cx.editor);
        }

        match event {
            Event::Paste(contents) => {
                self.handle_non_key_input(&mut cx);
                cx.count = cx.interaction.count.take();
                commands::paste_bracketed_value(&mut cx, contents.clone());

                finish_input(cx.editor);
                EventResult::Consumed(None)
            }
            Event::Resize(_width, _height) => {
                // Ignore this event, we handle resizing just before rendering to screen.
                // Handling it here but not re-rendering will cause flashing
                EventResult::Consumed(None)
            }
            &Event::Key(mut key) => {
                cx.editor.reset_idle_timer();
                canonicalize_key(&mut key);
                if cx.jobs.command_expansion.is_running()
                    && matches!(key, key!(Esc) | crate::ctrl!('c'))
                {
                    cx.jobs.command_expansion.cancel();
                    cx.editor.set_status("Command cancelled");
                    return EventResult::Consumed(None);
                }

                if key == crate::ctrl!('c') {
                    if self.on_next_key.take().is_some()
                        || !self.keymaps.pending().is_empty()
                        || self.keymaps.sticky().is_some()
                        || cx.interaction.count.is_some()
                        || cx.interaction.selected_register.is_some()
                    {
                        self.keymaps.reset();
                        self.pseudo_pending.clear();
                        self.pending_auto_info_since = None;
                        cx.editor.autoinfo = None;
                        cx.interaction.count = None;
                        cx.interaction.selected_register = None;
                        return EventResult::Consumed(None);
                    }
                    if self.completion.is_some() {
                        self.clear_completion(cx.editor);
                        return EventResult::Consumed(None);
                    }
                    if cx.editor.cancel_activity(view::doc!(cx.editor).id()) {
                        return EventResult::Consumed(None);
                    }
                }

                // clear status
                cx.editor.status_msg = None;

                let mode = cx.editor.mode();

                if !self.on_next_key(&mut cx, key) {
                    match mode {
                        Mode::Insert => {
                            // let completion swallow the event if necessary
                            let mut consumed = false;
                            if let Some(completion) = &mut self.completion {
                                let preserves_completion =
                                    self.keymaps.preserves_completion(mode, key);
                                let pending_command = !self.keymaps.pending().is_empty()
                                    || self.keymaps.sticky().is_some();
                                let res = {
                                    // use a fake context here
                                    let mut cx = cx.as_ui();

                                    let result = if pending_command {
                                        EventResult::Ignored(None)
                                    } else {
                                        completion.handle_event(event, &mut cx)
                                    };
                                    match result {
                                        EventResult::Consumed(callback) => {
                                            consumed = true;
                                            Some(callback)
                                        }
                                        _ if preserves_completion => None,
                                        _ => match completion.accept(&mut cx) {
                                            EventResult::Consumed(callback) => Some(callback),
                                            _ => None,
                                        },
                                    }
                                };

                                if let Some(callback) = res
                                    && callback.is_some()
                                {
                                    // assume close_fn
                                    self.clear_completion(cx.editor);
                                }
                            }

                            // if completion didn't take the event, we pass it onto commands
                            if !consumed {
                                match self.insert_mode(&mut cx, key) {
                                    Ok(()) => self.record_insert_event(InsertEvent::Key(key)),
                                    Err(error) => cx.editor.set_error(|| error.to_string()),
                                }
                            }
                        }
                        mode => self.command_mode(mode, &mut cx, key),
                    }
                }

                self.on_next_key = cx.on_next_key_callback.take();
                if self.on_next_key.is_some() {
                    self.pseudo_pending.push(key);
                } else {
                    self.pseudo_pending.clear();
                }

                // appease borrowck
                let callback = cx.take_callback();
                let callback = if self.inlay_mouse.is_hovering() {
                    Some(Box::new(
                        move |compositor: &mut crate::compositor::Compositor, cx: &mut Context| {
                            super::inlay_hints::remove_hover(compositor);
                            if let Some(callback) = callback {
                                callback(compositor, cx);
                            }
                        },
                    ) as crate::compositor::Callback)
                } else {
                    callback
                };

                // if the command consumed the last view, skip the render.
                // on the next loop cycle the Application will then terminate.
                if cx.editor.should_close() {
                    return EventResult::Ignored(None);
                }

                finish_input(cx.editor);
                EventResult::Consumed(callback)
            }

            Event::Mouse(event) => {
                let result = self.handle_mouse_event(event, &mut cx);
                if event.kind == MouseEventKind::Moved {
                    result
                } else {
                    self.inlay_mouse.clear();
                    let (consumed, callback) = match result {
                        EventResult::Consumed(callback) => (true, callback),
                        EventResult::Ignored(callback) => (false, callback),
                    };
                    let callback: crate::compositor::Callback = Box::new(move |compositor, cx| {
                        super::inlay_hints::remove_hover(compositor);
                        if let Some(callback) = callback {
                            callback(compositor, cx);
                        }
                    });
                    if consumed {
                        EventResult::Consumed(Some(callback))
                    } else {
                        EventResult::Ignored(Some(callback))
                    }
                }
            }
            Event::IdleTimeout => self.handle_idle_timeout(&mut cx),
            Event::FocusGained => {
                self.terminal_focused = true;
                view::features::auto_reload::check_unwatched(context.editor);
                EventResult::Consumed(None)
            }
            Event::FocusLost => {
                view::features::auto_save::focus_lost(context.editor);
                self.terminal_focused = false;
                EventResult::Consumed(None)
            }
        }
    }

    fn update(&mut self, area: Rect, cx: &mut Context) {
        // Restore the explorer without moving focus out of the active pane.
        if cx.editor.sidebar_open && self.sidebar.is_none() {
            self.open_sidebar(cx.editor);
        }
        let (layout, sidebar_area) = self.layout(cx.editor, area);
        if sidebar_area.is_none() && self.resizing.as_ref().is_some_and(|resize| resize.sidebar) {
            self.finish_resize(cx.editor, true);
            cx.interaction.count = None;
        }
        self.sidebar_area = sidebar_area;
        cx.interaction.sidebar_visible = sidebar_area.is_some();
        if let Some(sidebar) = &mut self.sidebar {
            if let Some(sidebar_area) = sidebar_area {
                sidebar.update(sidebar_area, cx);
            } else {
                sidebar.focus_buffer();
                sidebar.picker.suspend();
            }
        }
        cx.editor.resize(layout.editor);
        cx.editor.refresh_debugger_inline_values();
        self.renderer
            .prepare_images(cx.editor, cx.image_picker, &cx.jobs.image_cache);
        if let Some(completion) = &mut self.completion {
            completion.update(area, cx);
        }
    }

    fn render(&mut self, area: Rect, surface: &mut Surface, cx: &mut DrawContext) {
        let config = cx.editor.config();
        let (layout, sidebar_area) = self.layout(cx.editor, area);
        let sidebar_focused = self.sidebar_focused();
        cx.editor_cursor = self.renderer.render(
            layout,
            surface,
            PaneOptions {
                area,
                terminal_focused: self.terminal_focused,
                is_cursor_owner: cx.is_cursor_owner && !sidebar_focused,
                true_color: cx.config.terminal.true_color || crate::true_color(),
                selected_register: cx.interaction.selected_register,
            },
            cx,
        );

        if let Some(sidebar_area) = sidebar_area {
            let owner = cx.is_cursor_owner;
            cx.is_cursor_owner = owner && sidebar_focused;
            self.sidebar
                .as_mut()
                .unwrap()
                .picker
                .render(sidebar_area, surface, cx);
            cx.is_cursor_owner = owner;
        }

        let sidebar_info = self
            .sidebar
            .as_ref()
            .filter(|sidebar| sidebar.focused())
            .and_then(|sidebar| sidebar.infobox(&cx.config.component_keys));
        let info = if !config.auto_info {
            None
        } else if sidebar_focused && self.resizing.is_none() {
            sidebar_info.as_ref()
        } else if let Some(since) = self.pending_auto_info_since
            && since.elapsed() < config.auto_info_delay
        {
            if let Some(due) = since.checked_add(config.auto_info_delay) {
                cx.request_animation_at(due);
            }
            None
        } else {
            cx.editor.autoinfo.as_ref()
        };
        if let Some(info) = info {
            // Global statuslines are already outside layout.editor; per-view
            // statuslines occupy its bottom row.
            let info_area = layout
                .editor
                .clip_bottom(u16::from(!config.statusline.global));
            super::info::render(info, info_area, surface, cx);
        }

        let key_width = 15u16; // for showing pending keys
        let status_msg_width = cx
            .editor
            .status_msg
            .as_ref()
            .map_or(0, |(status_msg, _)| status_msg.width());
        let macro_width = if cx.interaction.macro_recording.is_some() {
            3
        } else {
            0
        };
        let restricted = workspace_trust_indicator_visible(cx.editor);
        let trust_width = if restricted { 3 } else { 0 };
        let show_pending = layout
            .commandline
            .width
            .saturating_sub(status_msg_width as u16)
            > key_width;
        let (status_area, pending_area, trust_area, macro_area) = if show_pending {
            let [status_area, pending_area, trust_area, macro_area] = Layout::horizontal([
                Constraint::Min(0),
                Constraint::Length(key_width),
                Constraint::Length(trust_width),
                Constraint::Length(macro_width),
            ])
            .areas(layout.commandline);
            (status_area, pending_area, trust_area, macro_area)
        } else {
            (
                layout.commandline,
                Rect::default(),
                Rect::default(),
                Rect::default(),
            )
        };

        let overlay = config.command_line.reserved_height() == 0;
        let background = cx.editor.theme.get("ui.background");
        // A message replaces the whole statusline; transient indicators replace only
        // their own cells so an idle command line leaves the statusline visible.
        if overlay && cx.editor.status_msg.is_some() {
            cx.exclude_cursor(layout.commandline);
            cx.clear_area(surface, layout.commandline, background);
        }

        // render status msg
        if let Some((status_msg, severity)) = &cx.editor.status_msg {
            use ::diagnostics::Severity;
            let style = if *severity == Severity::Error {
                cx.editor.theme.get("error")
            } else if *severity == Severity::Warning {
                cx.editor.theme.get("warning")
            } else {
                cx.editor.theme.get("ui.text")
            };

            Paragraph::new(status_msg.as_ref())
                .style(style)
                .render(status_area, surface);
        }

        if show_pending {
            let mut disp = String::new();
            let (count, pending, pseudo_pending) = match &self.sidebar {
                Some(sidebar) if sidebar_focused && self.resizing.is_none() => {
                    (sidebar.count, sidebar.pending_keys(), &[][..])
                }
                _ => (
                    cx.interaction.count,
                    self.keymaps.pending(),
                    self.pseudo_pending.as_slice(),
                ),
            };
            if let Some(count) = count {
                disp.push_str(&count.to_string())
            }
            for key in pending.iter().chain(pseudo_pending) {
                disp.push_str(&key.key_sequence_format());
            }
            let style = cx.editor.theme.get("ui.text");
            let disp = disp
                .get(disp.len().saturating_sub(key_width as usize)..)
                .unwrap_or(&disp);
            if !overlay || !disp.is_empty() {
                if overlay {
                    cx.exclude_cursor(pending_area);
                    cx.clear_area(surface, pending_area, background);
                }
                Paragraph::new(disp)
                    .style(style)
                    .alignment(Alignment::Right)
                    .render(pending_area, surface);
            }

            if restricted {
                if overlay {
                    cx.exclude_cursor(trust_area);
                    cx.clear_area(surface, trust_area, background);
                }
                let style = style
                    .fg(view::graphics::Color::Yellow)
                    .add_modifier(Modifier::BOLD);
                Paragraph::new("[⚠]")
                    .style(style)
                    .render(trust_area, surface);
            }
            if let Some((reg, _)) = cx.interaction.macro_recording {
                if overlay {
                    cx.exclude_cursor(macro_area);
                    cx.clear_area(surface, macro_area, background);
                }
                let disp = format!("[{}]", reg);
                let style = style
                    .fg(view::graphics::Color::Yellow)
                    .add_modifier(Modifier::BOLD);
                Paragraph::new(disp)
                    .style(style)
                    .render(macro_area, surface);
            }
        }

        if let Some(completion) = self.completion.as_mut() {
            completion.render(area, surface, cx);
        }
    }

    fn owns_cursor(&self) -> bool {
        true
    }

    fn has_pending_keys(&self) -> bool {
        if self.resizing.is_some() {
            return true;
        }
        if self.sidebar_focused() {
            self.sidebar.as_ref().unwrap().has_pending_keys()
        } else {
            self.on_next_key.is_some() || !self.keymaps.pending().is_empty()
        }
    }

    fn has_pending_render(&self) -> bool {
        self.sidebar_area.is_some()
            && self
                .sidebar
                .as_ref()
                .is_some_and(|sidebar| sidebar.visible() && sidebar.has_pending_render())
    }

    fn cursor(&self, area: Rect, cx: &DrawContext) -> Cursor {
        if self.sidebar_focused()
            && let Some(sidebar_area) = self.layout(cx.editor, area).1
        {
            return self.sidebar.as_ref().unwrap().cursor(sidebar_area, cx);
        }
        let editor = cx.editor;
        if current_ref!(editor).1.is_binary() {
            return Cursor::Hidden;
        }
        let config = editor.config();
        let kind = editor.mode().cursor_shape(&config.cursor.shape);
        let Some(pos) = cx.editor_cursor else {
            return Cursor::Hidden;
        };
        let pos = (pos.col as u16, pos.row as u16).into();
        if let Some(kind) = primary_native_cursor_kind(
            kind,
            config.cursor.block_rendering,
            self.terminal_focused,
            true,
        ) {
            let color = match config.cursor.native_color {
                editor_config::NativeCursorColor::Terminal => None,
                editor_config::NativeCursorColor::Theme => {
                    super::highlights::native_cursor_color(&editor.theme, editor.mode())
                }
            };
            Cursor::Native(pos, kind, color)
        } else {
            Cursor::Software(pos)
        }
    }
}

fn canonicalize_key(key: &mut KeyEvent) {
    if let KeyEvent {
        code: KeyCode::Char(_),
        modifiers: _,
    } = key
    {
        key.modifiers.remove(KeyModifiers::SHIFT)
    }
}
use view::graphics::RectExt as _;
