//! Prompts and pickers belong to the invoking command.
use crate::{
    __private::bindings::mitos::plugin::ui, CommandContext, Picker, PickerItem, PickerOptions,
    Result,
};

pub use ui::Preview;

impl Preview {
    /// Highlight row previews with a language such as "markdown" or "json".
    pub fn code(language: impl Into<String>) -> Self {
        Self::Syntax(language.into())
    }
}

pub use ui::Comparison as Diff;

impl Diff {
    pub fn new(
        title: impl Into<String>,
        before: impl Into<String>,
        after: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            before: before.into(),
            after: after.into(),
            language: None,
        }
    }

    pub fn language(mut self, name: impl Into<String>) -> Self {
        self.language = Some(name.into());
        self
    }
}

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
    /// Replace the editor quicklist after this command succeeds.
    pub fn quicklist(&self, files: &[crate::FileTarget]) -> Result {
        ui::set_quicklist(files)
    }

    /// Open a read-only change review for two snapshots.
    pub fn diff(&self, content: Diff) -> Result {
        ui::show_diff(&content)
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

    /// Open a fixed list with a title or [PickerOptions]. Each row has a unique ID and an action.
    pub fn pick(
        &self,
        options: impl Into<PickerOptions>,
        choices: impl IntoIterator<Item = (PickerItem, ui::PickerAction)>,
    ) -> Result {
        let items: Vec<_> = choices
            .into_iter()
            .map(|(item, action)| ui::Choice { item, action })
            .collect();
        options.into().show(
            Vec::new(),
            items.iter().any(|row| row.item.preview.is_some()),
            ui::PickerSource::Items(items),
        )
    }

    /// Open a dynamic picker with a title or [PickerOptions] after the command succeeds.
    pub fn open_picker(
        &self,
        picker: &Picker,
        options: impl Into<PickerOptions>,
        args: &[String],
    ) -> Result {
        options.into().show(
            picker.columns.clone(),
            picker.preview,
            ui::PickerSource::Dynamic(ui::Provider {
                name: picker.provider.clone(),
                args: args.to_vec(),
            }),
        )
    }
}
