//! One visible sidebar. Switching views keeps the other pickers and their state.

use super::{EditorView, DISMISS_KEY};
use crate::{
    commands,
    compositor::{Compositor, Context},
    ui::{overlay::overlaid, picker::PickerCallbackResult, sidebar::Sidebar, Picker, PickerColumn},
};
use view::{features::plugins::PluginPicker, Editor};

struct Choice {
    name: Option<String>,
    label: String,
}

impl EditorView {
    pub(crate) fn sidebar_picker(compositor: &mut Compositor, cx: &mut Context) {
        let Some(view) = compositor.find::<Self>() else {
            return;
        };
        let mut choices = vec![Choice {
            name: None,
            label: "File Explorer".into(),
        }];
        for sidebar in view.sidebar.iter().chain(&view.parked_sidebars) {
            if let Some(name) = sidebar.name()
                && !sidebar.expired()
            {
                choices.push(Choice {
                    name: Some(name.to_owned()),
                    label: format!("{}  ({name})", sidebar.title()),
                });
            }
        }
        choices[1..].sort_by(|a, b| a.label.cmp(&b.label));
        let picker = Picker::new_with_callback_result(
            cx.editor.redraw().clone(),
            [PickerColumn::new("view", |item: &Choice, _| {
                item.label.as_str().into()
            })],
            0,
            choices,
            (),
            |_, item, _, _| {
                let name = item.name.clone();
                PickerCallbackResult::CloseWithCallback(Box::new(move |compositor, cx| {
                    if let Some(view) = compositor.find::<Self>() {
                        view.select_sidebar(cx, name.as_deref());
                    }
                }))
            },
        )
        .with_title("Sidebar views");
        compositor.push(Box::new(overlaid(picker)));
    }

    pub(crate) fn select_sidebar(&mut self, cx: &mut Context, name: Option<&str>) {
        self.discard_expired_sidebar(cx.editor);
        if self
            .sidebar
            .as_ref()
            .is_some_and(|view| view.name() == name)
        {
            self.focus_sidebar(cx);
        } else if let Some(index) = self
            .parked_sidebars
            .iter()
            .position(|view| view.name() == name)
        {
            let next = self.parked_sidebars.swap_remove(index);
            self.show_sidebar(cx, next);
        } else if name.is_none() {
            match Sidebar::new(cx.editor) {
                Ok(files) => self.show_sidebar(cx, files),
                Err(error) => cx.editor.set_error(|| error.to_string()),
            }
        } else {
            cx.editor
                .set_error(|| "Sidebar view is no longer available");
        }
    }

    pub(crate) fn open_plugin_sidebar<T: Send + Sync + 'static, D: Send + Sync + 'static>(
        &mut self,
        cx: &mut Context,
        picker: Picker<T, D>,
        session: PluginPicker,
    ) {
        self.show_sidebar(cx, Sidebar::with_picker(picker, Some(session)));
    }

    fn show_sidebar(&mut self, cx: &mut Context, mut next: Sidebar) {
        if let Some(mut previous) = self.sidebar.take() {
            next.width = previous.width;
            previous.hide(cx.editor);
            if !previous.expired() {
                self.parked_sidebars.push(previous);
            }
        }
        self.sidebar = Some(next);
        self.focus_sidebar(cx);
    }

    pub(super) fn discard_expired_sidebar(&mut self, editor: &mut Editor) {
        self.parked_sidebars.retain(|view| !view.expired());
        if let Some(sidebar) = &self.sidebar
            && sidebar.expired()
        {
            editor.sidebar_open = false;
            let width = sidebar.width;
            self.sidebar = self
                .parked_sidebars
                .iter()
                .position(Sidebar::is_explorer)
                .map(|index| self.parked_sidebars.swap_remove(index));
            if let Some(files) = &mut self.sidebar {
                files.width = width;
            }
        }
    }

    pub(crate) fn focus_sidebar(&mut self, cx: &mut Context) {
        self.run_pending_key(&mut commands::Context::from_ui(cx), DISMISS_KEY);
        cx.editor.cancel_completions();
        self.clear_completion(cx.editor);
        self.keymaps.reset();
        self.pending_auto_info_since = None;
        self.pseudo_pending.clear();
        cx.editor.autoinfo = None;
        self.open_sidebar(cx.editor);
        if let Some(sidebar) = &mut self.sidebar {
            sidebar.focus();
        }
    }

    pub(super) fn open_sidebar(&mut self, editor: &mut Editor) {
        self.discard_expired_sidebar(editor);
        if self.sidebar.is_none() {
            match Sidebar::new(editor) {
                Ok(sidebar) => self.sidebar = Some(sidebar),
                Err(error) => editor.set_error(|| error.to_string()),
            }
        }
        editor.sidebar_open = self.sidebar.is_some();
        editor.set_active_plugin_sidebar(self.sidebar.as_ref().and_then(Sidebar::name));
    }

    pub(crate) fn focus_visible_sidebar(&mut self, cx: &mut Context) -> bool {
        if let Some(sidebar) = &mut self.sidebar
            && sidebar.visible()
            && self.sidebar_area.is_some()
        {
            self.focus_sidebar(cx);
            true
        } else {
            false
        }
    }

    pub(crate) fn switch_sidebar_focus(&mut self, cx: &mut Context) {
        if self.sidebar_focused() {
            self.sidebar.as_mut().unwrap().focus_buffer();
        } else {
            self.focus_sidebar(cx);
        }
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context) {
        if let Some(sidebar) = &mut self.sidebar
            && sidebar.visible()
        {
            sidebar.hide(cx.editor);
        } else {
            self.focus_sidebar(cx);
        }
    }
}
