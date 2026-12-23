//! Prompts and pickers belong to the invoking command.
use crate::{__private::bindings::mitos::plugin::ui, CommandContext, Picker, PickerItem, Result};

/// A private callback. The editor keeps the response until the user accepts.
#[derive(Clone, Copy)]
pub struct Response(pub(crate) u32);
pub(crate) type Respond = Box<dyn FnMut(&CommandContext, &str) -> Result>;

/// Operations which may open a user interface after a successful command.
pub struct Ui<'a> {
    _command: &'a CommandContext,
}
impl<'a> Ui<'a> {
    pub(crate) fn new(command: &'a CommandContext) -> Self {
        Self { _command: command }
    }
    pub fn message(&self, text: &str) -> Result {
        crate::__private::bindings::mitos::plugin::editor::message(text)
    }
    /// Deliver the submitted text to the callback. Escape cancels the command.
    pub fn input(&self, label: &str, handler: Response) -> Result {
        ui::request_prompt(&ui::PromptRequest {
            label: label.into(),
            handler: handler.0,
            value: None,
        })
    }
    /// Deliver a value only when the user confirms.
    pub fn confirm(&self, label: &str, handler: Response, value: &str) -> Result {
        ui::request_prompt(&ui::PromptRequest {
            label: label.into(),
            handler: handler.0,
            value: Some(value.into()),
        })
    }
    /// Open a locally filtered list of choices. Each row has a unique ID and an action.
    pub fn pick(
        &self,
        title: &str,
        choices: impl IntoIterator<Item = (PickerItem, ui::PickerAction)>,
    ) -> Result {
        self.choices(ui::PickerPlacement::Overlay, title, choices)
    }

    /// Keep a list of choices beside the document after a row is selected.
    pub fn sidebar(
        &self,
        title: &str,
        choices: impl IntoIterator<Item = (PickerItem, ui::PickerAction)>,
    ) -> Result {
        self.choices(ui::PickerPlacement::Sidebar, title, choices)
    }

    fn choices(
        &self,
        placement: ui::PickerPlacement,
        title: &str,
        choices: impl IntoIterator<Item = (PickerItem, ui::PickerAction)>,
    ) -> Result {
        let items: Vec<_> = choices
            .into_iter()
            .map(|(item, action)| ui::Choice { item, action })
            .collect();
        ui::open_picker(&ui::PickerSpec {
            placement,
            title: title.into(),
            columns: Vec::new(),
            preview: items
                .iter()
                .any(|row: &ui::Choice| row.item.preview.is_some()),
            source: ui::PickerSource::Items(items),
        })
    }

    /// Queue one dynamic picker to open after the command succeeds.
    pub fn open_picker(&self, picker: &Picker, title: &str, args: &[String]) -> Result {
        self.open(ui::PickerPlacement::Overlay, picker, title, args)
    }

    /// Show a searchable provider in the sidebar, without a preview pane.
    pub fn open_sidebar(&self, picker: &Picker, title: &str, args: &[String]) -> Result {
        self.open(ui::PickerPlacement::Sidebar, picker, title, args)
    }

    fn open(
        &self,
        placement: ui::PickerPlacement,
        picker: &Picker,
        title: &str,
        args: &[String],
    ) -> Result {
        ui::open_picker(&ui::PickerSpec {
            placement,
            title: title.into(),
            columns: picker.columns.clone(),
            preview: picker.preview,
            source: ui::PickerSource::Dynamic(ui::Provider {
                name: picker.provider.clone(),
                args: args.to_vec(),
            }),
        })
    }
}
