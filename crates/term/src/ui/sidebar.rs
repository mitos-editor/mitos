//! A retained picker beside, and independent of, document splits.

use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroUsize,
    path::PathBuf,
};

use view::{features::plugins::PluginPicker, graphics::Rect, info::Info, Editor};

use crate::{
    compositor::{Context, Cursor, DeferredEvent, DrawContext, Event, EventResult},
    keymap::{
        component::{
            ComponentKeymaps, DirectoryAction, PickerAction, PickerItemAction, SidebarAction,
        },
        consume_count_key,
    },
};
use ui_core::{
    input::KeyEvent,
    keymap::{Binding, Keymap, KeymapState, Lookup},
};

use super::{
    editor::EditorView, layout::ApplicationLayout, picker::EmbeddedPicker, FileExplorer, Picker,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Hidden,
    Visible,
    Navigating,
    Filtering,
}

pub(super) struct Sidebar {
    pub(super) picker: Box<dyn EmbeddedPicker>,
    plugin: Option<PluginPicker>,
    state: State,
    active_path: Option<PathBuf>,
    keys: KeymapState,
    pub(super) count: Option<NonZeroUsize>,
    pending_action: Option<PickerAction>,
    deferred_action: event::TaskController,
    pub(super) width: Option<u16>,
    pending_input: Vec<DeferredEvent>,
}

impl Sidebar {
    pub fn new(editor: &Editor) -> std::io::Result<Self> {
        let root = workspace::ResolvedWorkspace::current().into_root();
        let picker = super::file_explorer::picker(root, editor, true)?;
        Ok(Self::with_picker(picker, None))
    }

    pub(super) fn with_picker<T: Send + Sync + 'static, D: Send + Sync + 'static>(
        picker: Picker<T, D>,
        plugin: Option<PluginPicker>,
    ) -> Self {
        let picker = picker.embedded(|compositor, _| {
            if let Some(sidebar) = compositor
                .find::<EditorView>()
                .and_then(|editor| editor.sidebar.as_mut())
            {
                sidebar.focus_buffer();
            }
        });
        Self {
            picker: Box::new(picker),
            plugin,
            state: State::Visible,
            active_path: None,
            keys: KeymapState::default(),
            count: None,
            pending_action: None,
            deferred_action: event::TaskController::new(),
            width: None,
            pending_input: Vec::new(),
        }
    }

    pub(super) fn name(&self) -> Option<&str> {
        self.plugin.as_ref().and_then(PluginPicker::sidebar_name)
    }

    pub(super) fn title(&self) -> &str {
        self.plugin
            .as_ref()
            .map_or("File Explorer", PluginPicker::title)
    }

    pub(super) fn is_explorer(&self) -> bool {
        self.plugin.is_none()
    }

    pub(super) fn expired(&self) -> bool {
        self.plugin
            .as_ref()
            .is_some_and(|session| !session.is_active())
    }

    pub fn focused(&self) -> bool {
        matches!(self.state, State::Navigating | State::Filtering)
    }

    pub fn visible(&self) -> bool {
        self.state != State::Hidden
    }

    pub fn focus(&mut self) {
        self.clear_pending_input();
        self.state = State::Navigating;
        self.reset_input();
    }

    pub fn focus_buffer(&mut self) {
        self.clear_pending_input();
        if self.visible() {
            self.state = State::Visible;
        }
        self.reset_input();
    }

    pub fn hide(&mut self, editor: &mut Editor) {
        editor.set_active_plugin_sidebar(None);
        editor.sidebar_open = false;
        self.clear_pending_input();
        self.state = State::Hidden;
        self.reset_input();
        self.picker.suspend();
    }

    fn reset_input(&mut self) {
        self.keys.clear();
        self.count = None;
        self.picker.reset_prompt(self.title().to_owned());
    }

    pub fn cursor(&self, area: Rect, cx: &DrawContext) -> Cursor {
        if self.state == State::Filtering {
            self.picker.cursor(area, cx)
        } else {
            Cursor::Hidden
        }
    }

    /// Reserve a bounded width while leaving at least 24 columns for documents.
    /// Small terminals temporarily hide the sidebar without forgetting its state.
    pub fn layout(&self, layout: &mut ApplicationLayout) -> Option<Rect> {
        if !self.visible() {
            return None;
        }
        Self::reserve_space(layout, self.width)
    }

    fn reserve_space(layout: &mut ApplicationLayout, width: Option<u16>) -> Option<Rect> {
        if layout.editor.width < 45 || layout.editor.height < 4 {
            return None;
        }
        let width = Self::fitted_width(layout.editor.width, width, 0);
        let top = layout.bufferline.map_or(layout.editor.y, |rect| rect.y);
        let area = Rect::new(layout.editor.x, top, width, layout.editor.bottom() - top);
        layout.editor.x += width;
        layout.editor.width -= width;
        if let Some(bufferline) = &mut layout.bufferline {
            bufferline.x += width;
            bufferline.width -= width;
        }
        Some(area)
    }

    pub(super) fn resize_width(&mut self, total: u16, delta: isize) {
        self.width = Some(Self::fitted_width(total, self.width, delta));
    }

    fn fitted_width(total: u16, width: Option<u16>, delta: isize) -> u16 {
        let max = total.saturating_sub(24).max(20) as isize;
        let width = width.unwrap_or_else(|| (total / 3).clamp(20, 36)) as isize;
        let visible_width = width.clamp(20, max);
        visible_width.saturating_add(delta).clamp(20, max) as u16
    }

    fn keymap<'a>(&self, maps: &'a ComponentKeymaps) -> &'a Keymap<SidebarAction> {
        match (self.is_explorer(), self.state == State::Filtering) {
            (true, false) => &maps.sidebar,
            (true, true) => &maps.sidebar_filter,
            (false, false) => &maps.plugin_sidebar,
            (false, true) => &maps.plugin_sidebar_filter,
        }
    }

    pub fn infobox(&self, maps: &ComponentKeymaps) -> Option<Info> {
        let keys = self.keys.pending_map(self.keymap(maps))?;
        let mut body = BTreeMap::<String, BTreeSet<_>>::new();
        for (&key, binding) in &keys.bindings {
            let description = match binding {
                Binding::Action(action) => action.description().to_owned(),
                Binding::Sequence(_, actions) if !actions.is_empty() => actions
                    .iter()
                    .map(|action| action.description())
                    .collect::<Vec<_>>()
                    .join("; "),
                Binding::Node(_) => "More keys".to_owned(),
                _ => continue,
            };
            body.entry(description).or_default().insert(key);
        }
        let body: Vec<_> = body
            .into_iter()
            .map(|(description, keys)| {
                let keys = keys.iter().map(ToString::to_string).collect::<Vec<_>>();
                (keys.join(", "), description)
            })
            .collect();
        (!body.is_empty()).then(|| Info::new(self.title().to_owned(), &body))
    }

    pub fn has_pending_keys(&self) -> bool {
        self.keys.is_pending() || self.picker.has_pending_keys()
    }

    pub(super) fn pending_keys(&self) -> &[KeyEvent] {
        self.keys.pending()
    }

    pub fn has_pending_render(&self) -> bool {
        // The picker can settle while its deferred input still needs to run.
        self.deferred_action.is_running() || self.picker.has_pending_render()
    }

    fn clear_pending_input(&mut self) {
        self.pending_action = None;
        self.deferred_action.cancel();
        self.pending_input.clear();
    }

    pub fn update(&mut self, area: Rect, cx: &mut Context) {
        let path = view::current_ref!(cx.editor).1.path();
        if self.state != State::Filtering
            && path != self.active_path.as_deref()
            && let Some(files) =
                (&mut *self.picker as &mut dyn std::any::Any).downcast_mut::<FileExplorer>()
        {
            self.active_path = path.map(PathBuf::from);
            if let Some(path) = path
                && path.starts_with(&files.editor_data().root)
                && !files
                    .selection()
                    .is_some_and(|(selected, _)| selected == path)
            {
                files.reveal_query_item(cx.editor, &(path.to_owned(), false));
            }
        }
        self.picker.update(area, cx);
        if self.picker.take_query_failure() {
            self.clear_pending_input();
        }
        if self.picker.has_pending_render()
            || (self.pending_action.is_none() && self.pending_input.is_empty())
            || self.deferred_action.is_running()
        {
            return;
        }
        // Keep collecting input until the callback has applied the action and
        // established its target, which may be a file-operation prompt.
        let action = self.deferred_action.restart();
        cx.jobs
            .sender()
            .enqueue(crate::job::Callback::ui(move |compositor, cx| {
                // A different sidebar may have replaced this one while input was queued.
                if action.is_canceled() {
                    return;
                }
                drop(action);
                let Some(sidebar) = compositor
                    .find::<EditorView>()
                    .and_then(|view| view.sidebar.as_mut())
                else {
                    return;
                };
                let action = sidebar.pending_action.take();
                let input = std::mem::take(&mut sidebar.pending_input);
                let result = action.map(|action| sidebar.picker_action(action, 1, cx));
                if let Some(EventResult::Consumed(Some(callback))) = result {
                    callback(compositor, cx);
                }
                compositor.replay_deferred(input, cx);
            }));
    }

    fn picker_action(&mut self, action: PickerAction, steps: u32, cx: &mut Context) -> EventResult {
        let result = self.picker.execute(action, steps, cx);
        let navigated = matches!(
            action,
            PickerAction::Item(PickerItemAction::Directory(
                DirectoryAction::Expand | DirectoryAction::Collapse
            ))
        ) && self.state == State::Filtering
            && !self.picker.filtering();
        if !matches!(result, EventResult::Consumed(Some(_)))
            && (action == PickerAction::Accept || navigated)
        {
            self.state = State::Navigating;
            self.reset_input();
        }
        result
    }

    pub fn handle_event(&mut self, event: &Event, cx: &mut Context) -> EventResult {
        if self.pending_action.is_some()
            || !self.pending_input.is_empty()
            || (self.state == State::Navigating && self.picker.has_pending_render())
        {
            self.pending_input
                .push(DeferredEvent::capture(event, cx.interaction));
            return EventResult::Consumed(None);
        }
        let Event::Key(key) = event else {
            self.keys.clear();
            self.count = None;
            return if self.state == State::Filtering || matches!(event, Event::Mouse(_)) {
                self.picker.handle_event(event, cx)
            } else {
                EventResult::Consumed(None)
            };
        };
        cx.editor.reset_idle_timer();
        cx.editor.status_msg = None;
        if self.picker.has_pending_keys() {
            return self.picker.handle_event(event, cx);
        }
        let map = self.keymap(&cx.config.current.component_keys);
        if self.state == State::Navigating
            && consume_count_key(&mut self.count, *key, || {
                !self.keys.pending_map(map).unwrap_or(map).contains_key(key)
            })
        {
            return EventResult::Consumed(None);
        }
        let actions = match self.keys.lookup(map, *key) {
            Lookup::Pending => return EventResult::Consumed(None),
            Lookup::Unbound => {
                self.count = None;
                if self.state == State::Filtering {
                    self.pending_action = None;
                    return self.picker.prompt_handle_event(event, cx);
                }
                return EventResult::Consumed(None);
            }
            Lookup::Actions(actions) => actions.to_vec(),
        };
        let count = self.count.take();
        let steps = count.map_or(1, |count| count.get() as u32);
        for action in actions {
            match action {
                SidebarAction::Resize => {
                    return EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                        if let Some(view) = compositor.find::<EditorView>() {
                            view.start_resize(cx.editor, count);
                            cx.interaction.count = count;
                        }
                    })));
                }
                SidebarAction::Filter => {
                    self.picker.clear_filter(cx.editor);
                    self.state = State::Filtering;
                    self.picker
                        .reset_prompt(format!("{} (filter)", self.title()));
                    return EventResult::Consumed(None);
                }
                SidebarAction::FocusEditor => self.focus_buffer(),
                SidebarAction::Hide => self.hide(cx.editor),
                SidebarAction::Close => {
                    cx.editor.close_plugin_sidebar();
                    self.hide(cx.editor);
                }
                SidebarAction::ChooseView => {
                    return EventResult::Consumed(Some(Box::new(EditorView::sidebar_picker)));
                }
                SidebarAction::Explorer => {
                    return EventResult::Consumed(Some(Box::new(|compositor, cx| {
                        if let Some(view) = compositor.find::<EditorView>() {
                            view.select_sidebar(cx, None);
                        }
                    })));
                }
                SidebarAction::NextView | SidebarAction::PreviousView => {
                    let view = if action == SidebarAction::NextView {
                        cx.editor.tree.views().next().map(|(view, _)| view.id)
                    } else {
                        cx.editor.tree.views().last().map(|(view, _)| view.id)
                    };
                    if let Some(view) = view {
                        cx.editor.focus(view);
                    }
                    self.focus_buffer();
                }
                SidebarAction::Picker(PickerAction::Cancel)
                    if self.state == State::Filtering || self.picker.filtering() =>
                {
                    self.clear_pending_input();
                    self.picker.clear_filter(cx.editor);
                    self.focus();
                }
                SidebarAction::Picker(PickerAction::Cancel) if *key == crate::ctrl!('c') => {
                    if !cx.editor.cancel_activity(view::doc!(cx.editor).id()) {
                        self.focus_buffer();
                    }
                }
                SidebarAction::Picker(PickerAction::Accept) if self.state == State::Filtering => {
                    self.state = State::Navigating;
                    self.reset_input();
                }
                SidebarAction::Picker(action) => {
                    if self.picker.has_pending_render()
                        && matches!(
                            action,
                            PickerAction::Accept
                                | PickerAction::AcceptKeepOpen
                                | PickerAction::AcceptHorizontalSplit
                                | PickerAction::AcceptVerticalSplit
                                | PickerAction::OpenAll
                                | PickerAction::Item(_)
                                | PickerAction::PopulateQuicklist
                        )
                    {
                        self.pending_action = Some(action);
                        return EventResult::Consumed(None);
                    }
                    let result = self.picker_action(action, steps, cx);
                    if matches!(result, EventResult::Consumed(Some(_)))
                        || action == PickerAction::Accept
                    {
                        return result;
                    }
                    continue;
                }
            }
            return EventResult::Consumed(None);
        }
        EventResult::Consumed(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::Component;

    #[tokio::test]
    async fn shrinking_returns_focus_without_losing_the_visible_sidebar() -> anyhow::Result<()> {
        use crate::{config::Config, job::Jobs, keymap::Keymaps};
        let mut config = Config::default();
        config.editor.files.watch.enable = false;
        config.editor.files.watch.watch_vcs = false;
        let mut app = crate::application::test::with_config(config.clone())?;
        let mut view = EditorView::new(Keymaps::new(Box::new(arc_swap::access::Constant(
            crate::keymap::default(),
        ))));
        let mut jobs = Jobs::new();
        let updates = tokio::sync::mpsc::unbounded_channel().0;
        let mut cx = app.component_context(&config, &updates, &mut jobs);
        view.focus_sidebar(&mut cx);
        view.update(Rect::new(0, 0, 80, 24), &mut cx);
        assert!(view.sidebar.as_ref().unwrap().focused());
        assert!(cx.editor.tree.area().x > 0);
        view.sidebar.as_mut().unwrap().width = Some(50);
        view.update(Rect::new(0, 0, 120, 24), &mut cx);
        assert_eq!(cx.editor.tree.area().x, 50);
        view.update(Rect::new(0, 0, 60, 24), &mut cx);
        assert_eq!(cx.editor.tree.area().x, 36);
        // Hiding in a tiny terminal cancels an in-progress resize, while
        // preserving the previously confirmed width for a larger terminal.
        view.start_resize(cx.editor, None);
        view.sidebar.as_mut().unwrap().width = Some(60);
        for (width, height) in [(20, 24), (80, 3), (0, 0)] {
            let area = Rect::new(0, 0, width, height);
            view.update_and_render(area, &mut tui::buffer::Buffer::empty(area), &mut cx);
            assert!(!view.sidebar.as_ref().unwrap().focused());
            assert!(view.sidebar.as_ref().unwrap().visible());
            assert_eq!(cx.editor.tree.area().x, 0);
            assert!(!view.has_pending_render());
        }
        view.update(Rect::new(0, 0, 80, 24), &mut cx);
        assert_eq!(cx.editor.tree.area().x, 50);
        assert!(!view.has_pending_keys());
        assert!(!view.sidebar.as_ref().unwrap().focused());
        Ok(())
    }

    #[test]
    fn dock_respects_application_chrome_and_nonzero_origins() {
        for bufferline in [false, true] {
            for global in [false, true] {
                let mut layout = ApplicationLayout::new(
                    Rect::new(3, 5, 120, 30),
                    bufferline,
                    global,
                    Default::default(),
                );
                let original = layout;
                let sidebar = Sidebar::reserve_space(&mut layout, None).unwrap();
                assert_eq!(sidebar, Rect::new(3, 5, 36, original.editor.bottom() - 5));
                assert_eq!(sidebar.right(), layout.editor.x);
                assert_eq!(layout.editor.right(), original.editor.right());
                assert_eq!(layout.commandline, original.commandline);
                assert_eq!(layout.statusline, original.statusline);
                if let Some(bufferline) = layout.bufferline {
                    assert_eq!(bufferline.x, layout.editor.x);
                    assert_eq!(bufferline.width, layout.editor.width);
                }
            }
        }
    }

    #[test]
    fn custom_width_is_constrained_without_losing_the_requested_size() {
        for width in [45, 60, 120] {
            let mut layout =
                ApplicationLayout::new(Rect::new(3, 5, width, 30), false, true, Default::default());
            let sidebar = Sidebar::reserve_space(&mut layout, Some(80)).unwrap();
            assert_eq!(sidebar.width, 80.min(width - 24));
            assert_eq!(layout.editor.width, width - sidebar.width);
        }
    }

    #[test]
    fn tiny_terminals_keep_all_available_space_for_documents() {
        for width in [0, 1, 20, 44, 45, 80] {
            for height in [0, 1, 3, 4, 24] {
                let mut layout = ApplicationLayout::new(
                    Rect::new(3, 5, width, height),
                    false,
                    true,
                    Default::default(),
                );
                let original = layout;
                match Sidebar::reserve_space(&mut layout, None) {
                    Some(sidebar) => {
                        assert!(layout.editor.width >= 24);
                        assert_eq!(sidebar.width + layout.editor.width, width);
                        assert_eq!(sidebar.right(), layout.editor.x);
                    }
                    None => assert_eq!(layout, original),
                }
            }
        }
    }
}
