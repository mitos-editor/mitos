//! Documents, prompts and pickers opened by a command.
use crate::{__private::bindings::mitos::plugin::ui, CommandContext, Picker, PickerItem, Result};

/// Initial content for a draft, read-only result or live log.
/// A plain title is enough to start an empty document.
///
/// ```
/// use mitos_plugin::{CommandContext, DocumentSpec, Result};
/// fn show(ctx: &CommandContext, body: &str) -> Result {
///     let content = DocumentSpec::new("Response").language("json").text(body);
///     ctx.ui().open_output(content, Some("response"))
/// }
/// ```
pub struct DocumentSpec(ui::DocumentSpec);

impl DocumentSpec {
    /// Set a display label. This never selects a file to overwrite.
    pub fn new(title: impl Into<String>) -> Self {
        Self(ui::DocumentSpec {
            kind: None,
            key: None,
            data: None,
            read_only: false,
            title: title.into(),
            text: String::new(),
            language: None,
        })
    }

    /// Group documents that share the same actions.
    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.0.kind = Some(kind.into());
        self
    }

    /// Attach up to 16 KiB of JSON for this plugin's commands.
    pub fn data(mut self, value: &(impl serde::Serialize + ?Sized)) -> Result<Self> {
        self.0.data = Some(serde_json::to_string(value).map_err(|error| error.to_string())?);
        Ok(self)
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.0.text = text.into();
        self
    }

    pub fn language(mut self, name: impl Into<String>) -> Self {
        self.0.language = Some(name.into());
        self
    }

    fn into_spec(mut self, key: Option<&str>, read_only: bool) -> ui::DocumentSpec {
        self.0.key = key.map(str::to_owned);
        self.0.read_only = read_only;
        self.0
    }
}

impl<T: Into<String>> From<T> for DocumentSpec {
    fn from(title: T) -> Self {
        Self::new(title)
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

/// User interface operations for the invoking command.
pub struct Ui<'a> {
    _command: &'a CommandContext,
}
impl<'a> Ui<'a> {
    pub(crate) fn new(command: &'a CommandContext) -> Self {
        Self { _command: command }
    }

    /// Open an editable draft after success. Reusing its key preserves edits,
    /// undo history and attached data. Pass `None` to always open a new draft.
    ///
    /// ```
    /// use mitos_plugin::{CommandContext, DocumentSpec, Result};
    /// fn edit_issue(ctx: &CommandContext, key: &str) -> Result {
    ///     let draft = DocumentSpec::new("Issue").kind("issue").data(&key)?;
    ///     ctx.ui().open_draft(draft, Some(key))
    /// }
    /// ```
    pub fn open_draft(&self, content: impl Into<DocumentSpec>, key: Option<&str>) -> Result {
        ui::open_document(&content.into().into_spec(key, false))
    }

    /// Show read-only output after success. Reusing its key replaces the contents.
    /// Pass `None` to always open a new result.
    pub fn open_output(&self, content: impl Into<DocumentSpec>, key: Option<&str>) -> Result {
        ui::open_document(&content.into().into_spec(key, true))
    }

    /// Immediately open a fresh read-only log without moving focus.
    /// The log stays open if this command fails.
    ///
    /// ```
    /// use mitos_plugin::{CommandContext, Result};
    /// fn start(ctx: &CommandContext) -> Result {
    ///     let log = ctx.ui().stream("Build log")?;
    ///     log.append("Starting build…\n")
    /// }
    /// ```
    pub fn stream(&self, content: impl Into<DocumentSpec>) -> Result<OutputStream<'a>> {
        ui::open_stream(&content.into().into_spec(None, true))?;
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
