//! Prompts and pickers belong to the invoking command.
use crate::{__private::bindings::mitos::plugin::ui, CommandContext, Picker, PickerItem, Result};

pub use ui::Preview;

impl Preview {
    /// Highlight row previews with a language such as "markdown" or "json".
    pub fn code(language: impl Into<String>) -> Self {
        Self::Syntax(language.into())
    }
}

/// A private callback. The editor keeps the response until the user accepts.
#[derive(Clone, Copy)]
pub struct Response(pub(crate) u32);
pub(crate) type Respond = Box<dyn FnMut(&CommandContext, &str) -> Result>;

/// Operations which may open a user interface after a successful command.
pub struct Ui<'a> {
    _command: &'a CommandContext,
    preview: Option<Preview>,
    select: Option<Response>,
    actions: Vec<(String, Response)>,
}
impl<'a> Ui<'a> {
    pub(crate) fn new(command: &'a CommandContext) -> Self {
        Self {
            _command: command,
            preview: None,
            select: None,
            actions: Vec::new(),
        }
    }
    pub fn message(&self, text: &str) -> Result {
        crate::__private::bindings::mitos::plugin::editor::message(text)
    }
    /// Replace the editor quicklist after this command succeeds.
    pub fn quicklist(&self, files: &[crate::FileTarget]) -> Result {
        ui::set_quicklist(files)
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

    /// Choose how a fixed or searchable picker previews a result.
    pub fn with_preview(mut self, preview: Preview) -> Self {
        self.preview = Some(preview);
        self
    }

    /// Handle Enter with the row ID. Split keys still use the row's original action.
    pub fn on_select(mut self, handler: Response) -> Self {
        self.select = Some(handler);
        self
    }

    /// Offer an action for every row in the Alt-a menu.
    pub fn picker_action(mut self, title: impl Into<String>, handler: Response) -> Self {
        self.actions.push((title.into(), handler));
        self
    }

    fn show_picker(&self, spec: &ui::PickerSpec) -> Result {
        match &self.preview {
            Some(mode) => ui::open_preview_picker(spec, mode),
            None => ui::open_picker(spec),
        }?;
        if let Some(handler) = self.select {
            ui::picker_callback(None, handler.0)?;
        }
        for (title, handler) in &self.actions {
            ui::picker_callback(Some(title), handler.0)?;
        }
        Ok(())
    }

    /// Open a locally filtered list of choices. Each row has a unique ID and an action.
    pub fn pick(
        &self,
        title: &str,
        choices: impl IntoIterator<Item = (PickerItem, ui::PickerAction)>,
    ) -> Result {
        let items: Vec<_> = choices
            .into_iter()
            .map(|(item, action)| ui::Choice { item, action })
            .collect();
        self.show_picker(&ui::PickerSpec {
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
        self.show_picker(&ui::PickerSpec {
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
