//! Prompts and pickers belong to the invoking command.
use crate::{__private::bindings::mitos::plugin::ui, CommandContext, Picker, PickerItem, Result};

pub use ui::DocumentSpec;

impl Default for DocumentSpec {
    fn default() -> Self {
        Self {
            kind: None,
            key: None,
            data: None,
            read_only: false,
            title: "Draft".into(),
            text: String::new(),
            language: None,
        }
    }
}

impl DocumentSpec {
    /// Start with an empty, editable draft.
    pub fn new() -> Self {
        Self::default()
    }

    /// Group documents that share the same actions.
    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    /// Reopen one draft or refresh one read-only result in this workspace.
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Attach up to 16 KiB of JSON for this plugin's commands.
    pub fn data(mut self, value: &(impl serde::Serialize + ?Sized)) -> Result<Self> {
        self.data = Some(serde_json::to_string(value).map_err(|error| error.to_string())?);
        Ok(self)
    }

    /// Display results the user can search and copy.
    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    /// Set a display label. This never selects a file to overwrite.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    pub fn language(mut self, name: impl Into<String>) -> Self {
        self.language = Some(name.into());
        self
    }
}

/// A live log scoped to the current command.
pub struct OutputStream<'a> {
    _command: &'a CommandContext,
}

impl OutputStream<'_> {
    pub fn append(&self, text: &str) -> Result {
        ui::append_stream(text)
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

    /// Open or revisit a document when this command succeeds.
    pub fn open_document(&self, spec: DocumentSpec) -> Result {
        ui::open_document(&spec)
    }

    /// Open a live log in a split without moving focus away from the caller.
    pub fn stream(&self, content: DocumentSpec) -> Result<OutputStream<'a>> {
        ui::open_stream(&content)?;
        Ok(OutputStream {
            _command: self._command,
        })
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
        ui::open_picker(&ui::PickerSpec {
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
        ui::open_picker(&ui::PickerSpec {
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
