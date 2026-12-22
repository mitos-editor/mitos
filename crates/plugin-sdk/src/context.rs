use crate::__private::bindings::exports::mitos::plugin::callbacks::CommandOptions;
use crate::{
    __private::bindings::mitos::plugin::{editor, process, syntax, ui},
    Picker, PickerItem, Result,
};

pub use editor::{
    Decoration, Diagnostic, DocumentInfo as BufferMetadata, FilePosition, LanguageFeature,
    Location, Position, Range, Selection, SelectionRange, Severity, TextEdit,
};
pub use process::{JobEvent, OutputMode, ProcessOptions, ProcessOutput};
pub use syntax::{SyntaxNode, SyntaxTag};

impl Default for ProcessOptions {
    /// Capture both output streams.
    fn default() -> Self {
        Self {
            stdout: OutputMode::Capture,
            stderr: OutputMode::Capture,
        }
    }
}

impl From<std::ops::Range<u32>> for Range {
    fn from(range: std::ops::Range<u32>) -> Self {
        Self {
            start: range.start,
            end: range.end,
        }
    }
}

impl TextEdit {
    /// Replace a character range. Use an empty range for insertion or empty text for deletion.
    pub fn new(range: impl Into<Range>, text: impl Into<String>) -> Self {
        Self {
            range: range.into(),
            text: text.into(),
        }
    }
}

impl Selection {
    /// A single directional range. Equal endpoints create an empty cursor.
    pub fn single(anchor: u32, head: u32) -> Self {
        Self {
            ranges: vec![SelectionRange { anchor, head }],
            primary: 0,
        }
    }
}

impl LanguageFeature {
    pub fn hover(range: impl Into<Range>, text: impl Into<String>) -> Self {
        Self::Hover((range.into(), text.into()))
    }
    pub fn symbol(range: impl Into<Range>, name: impl Into<String>) -> Self {
        Self::Symbol((range.into(), name.into()))
    }
    pub fn link(range: impl Into<Range>, url: impl Into<String>) -> Self {
        Self::Link((range.into(), url.into()))
    }
    pub fn inlay_hint(offset: u32, text: impl Into<String>) -> Self {
        Self::InlayHint((offset, text.into()))
    }
    pub fn text_object(key: char, inner: impl Into<Range>, outer: impl Into<Range>) -> Self {
        Self::TextObject((key, inner.into(), outer.into()))
    }
}

impl Decoration {
    pub fn highlight(span: impl Into<Range>, scope: &str) -> Self {
        Self {
            kind: editor::DecorationKind::Highlight,
            span: span.into(),
            scope: scope.into(),
            text: String::new(),
        }
    }
    pub fn virtual_text(offset: u32, text: &str, scope: &str) -> Self {
        Self {
            kind: editor::DecorationKind::VirtualText,
            span: (offset..offset).into(),
            scope: scope.into(),
            text: text.into(),
        }
    }
    pub fn gutter(offset: u32, marker: char, scope: &str) -> Self {
        Self {
            kind: editor::DecorationKind::Gutter,
            span: (offset..offset).into(),
            scope: scope.into(),
            text: marker.to_string(),
        }
    }
}
impl Diagnostic {
    fn document(range: impl Into<Range>, severity: Severity, message: impl Into<String>) -> Self {
        Self {
            location: Location::Document(range.into()),
            severity,
            message: message.into(),
        }
    }

    /// Report an error in a document range.
    pub fn error(range: impl Into<Range>, message: impl Into<String>) -> Self {
        Self::document(range, Severity::Error, message)
    }

    /// Report a warning in a document range.
    pub fn warning(range: impl Into<Range>, message: impl Into<String>) -> Self {
        Self::document(range, Severity::Warning, message)
    }

    /// Report information in a document range.
    pub fn info(range: impl Into<Range>, message: impl Into<String>) -> Self {
        Self::document(range, Severity::Info, message)
    }

    /// Report a hint in a document range.
    pub fn hint(range: impl Into<Range>, message: impl Into<String>) -> Self {
        Self::document(range, Severity::Hint, message)
    }
}

/// An interactive command with the focused document and selection.
pub struct CommandContext(pub(crate) CommandOptions);

/// A hook with the triggering document.
#[non_exhaustive]
pub struct DocumentContext;

/// A workspace-open hook.
#[non_exhaustive]
pub struct WorkspaceContext;

/// A dynamic picker callback.
#[non_exhaustive]
pub struct PickerContext;

impl CommandContext {
    /// Ask for text, then pass it to another command in this plugin as the final argument.
    pub fn prompt(&self, label: &str, command: &str, args: &[String]) -> Result {
        ui::request_prompt(&ui::PromptRequest {
            label: label.into(),
            command: command.into(),
            confirm: false,
            args: args.to_vec(),
        })
    }

    /// Run a command in this plugin only if the user answers yes.
    pub fn confirm(&self, question: &str, command: &str, args: &[String]) -> Result {
        ui::request_prompt(&ui::PromptRequest {
            label: question.into(),
            command: command.into(),
            confirm: true,
            args: args.to_vec(),
        })
    }

    /// Update the editor status before this command finishes.
    pub fn progress(&self, message: &str) -> Result {
        process::progress(message)
    }

    /// Read output as it arrives. Return an error from the handler to stop the child.
    pub fn run_streaming(
        &self,
        argv: &[impl AsRef<str>],
        mut receive: impl FnMut(JobEvent) -> Result,
    ) -> Result<Option<i32>> {
        let argv = argv
            .iter()
            .map(|arg| arg.as_ref().to_owned())
            .collect::<Vec<_>>();
        process::start_job(&argv)?;
        struct Stop;
        impl Drop for Stop {
            fn drop(&mut self) {
                process::stop_job();
            }
        }
        let _stop = Stop;
        loop {
            match process::read_job()? {
                JobEvent::Exited(code) => return Ok(code),
                chunk => receive(chunk)?,
            }
        }
    }

    /// Set extra column names and enable the text preview for this picker.
    pub fn picker_layout(&self, columns: &[&str], preview: bool) -> Result {
        ui::picker_layout(
            &columns
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>(),
            preview,
        )
    }

    /// True if the caller supplied this long flag. Omit the leading hyphens.
    pub fn flag(&self, name: &str) -> bool {
        self.0.flags.iter().any(|flag| flag == name) || self.flag_value(name).is_some()
    }

    /// Return the value supplied with `--name=value`.
    pub fn flag_value(&self, name: &str) -> Option<&str> {
        self.0.flags.iter().find_map(|s| {
            let (key, value) = s.split_once('=')?;
            (key == name).then_some(value)
        })
    }

    /// The count supplied to the keybinding, if any.
    pub fn count(&self) -> Option<u32> {
        self.0.count
    }

    /// The register supplied to the keybinding, if any.
    pub fn register(&self) -> Option<char> {
        self.0.register
    }

    /// All original ranges, including empty cursors, and the primary index.
    pub fn selection(&self) -> Result<Selection> {
        editor::get_selection()
    }

    /// The primary cursor's character offset, accounting for grapheme boundaries.
    pub fn cursor(&self) -> Result<u32> {
        editor::cursor()
    }

    /// Read the line containing the primary cursor, without the line ending.
    pub fn line_at_cursor(&self) -> Result<String> {
        self.line(self.position(self.cursor()?)?.line)
    }

    /// Read the same inner word as the editor's word text object.
    pub fn word_at_cursor(&self) -> Result<String> {
        editor::word_at_cursor()
    }

    /// Queue a selection change in the original document.
    pub fn set_selection(&self, selection: &Selection) -> Result {
        editor::set_selection(selection)
    }

    /// Queue ordered, non-overlapping edits to the snapshot in one undo step.
    pub fn edit(&self, edits: &[TextEdit]) -> Result {
        editor::edit(edits)
    }

    /// Return the nonempty selections in document order.
    pub fn selected_texts(&self) -> Result<Vec<String>> {
        editor::selected_texts()
    }

    /// Queue one replacement per nonempty selection, in the order returned by [Self::selected_texts].
    pub fn replace_selections(&self, replacements: &[String]) -> Result {
        editor::replace_selections(replacements)
    }

    /// Transform each nonempty selection. Mitos applies the changes as one undo step.
    pub fn transform_selections(&self, mut transform: impl FnMut(&str) -> String) -> Result {
        let replacements: Vec<_> = self
            .selected_texts()?
            .iter()
            .map(|text| transform(text))
            .collect();
        self.replace_selections(&replacements)
    }

    /// Show a status message after a command succeeds.
    pub fn message(&self, text: &str) -> Result {
        editor::message(text)
    }

    /// Find the innermost matching declaration around the primary cursor.
    pub fn tag_at_cursor(&self, kind: &str, name_pattern: &str) -> Result<Option<SyntaxTag>> {
        syntax::tag_at_cursor(kind, name_pattern)
    }

    /// Read named syntax nodes at a character offset, innermost first.
    pub fn syntax_path(&self, offset: u32) -> Result<Vec<SyntaxNode>> {
        syntax::syntax_path(offset)
    }

    /// Open a locally filtered list of choices. Each row has a unique ID and an action.
    pub fn pick(
        &self,
        title: &str,
        choices: impl IntoIterator<Item = (PickerItem, ui::PickerAction)>,
    ) -> Result {
        let items = choices
            .into_iter()
            .map(|(item, action)| ui::Choice { item, action })
            .collect();
        ui::open_picker(&ui::PickerSpec {
            title: title.into(),
            source: ui::PickerSource::Items(items),
        })
    }

    /// Queue one dynamic picker to open after the command succeeds.
    pub fn open_picker(&self, picker: &Picker, title: &str, args: &[String]) -> Result {
        ui::open_picker(&ui::PickerSpec {
            title: title.into(),
            source: ui::PickerSource::Dynamic(ui::Provider {
                name: picker.provider.clone(),
                args: args.to_vec(),
            }),
        })
    }
}

// Keep shared operations visible on each concrete type in Rustdoc and completion.
macro_rules! impl_context {
    ($($context:ty),+ => $methods:tt) => {
        $(impl $context $methods)+
    };
}

impl_context!(CommandContext,PickerContext => {
    /// Attach preview text, actions, columns or a quicklist location to this row.
    pub fn describe_row(&self,item:&PickerItem,options:&ui::RowOptions)->Result{
        ui::describe_row(&item.id,options)
    }
});

impl PickerContext {
    /// The zero-based page for this query.
    pub fn page(&self) -> u32 {
        ui::page_index()
    }

    /// Ask Mitos to fetch another page after displaying these results.
    pub fn more_results(&self) {
        ui::more_results()
    }
}

impl_context!(CommandContext, DocumentContext => {
    /// Replace the language information for this revision of the document.
    pub fn set_language_features(&self,items:&[LanguageFeature])->Result{editor::set_language_features(items)}

    /// Replace the plugin's document decorations until the next edit.
    pub fn set_decorations(&self,items:&[Decoration])->Result{editor::set_decorations(items)}

    /// The editor mode for a focused view.
    pub fn mode(&self)->Option<String>{editor::mode()}

    /// Read the invocation's language and filename without copying document text.
    pub fn buffer_info(&self) -> Option<BufferMetadata> {
        editor::document_metadata()
    }

    /// Read the document text as it was at the start of this invocation.
    pub fn buffer_text(&self) -> Result<String> {
        editor::buffer_text()
    }

    /// Read a half-open range of character offsets.
    pub fn text(&self, range: impl Into<Range>) -> Result<String> {
        editor::text(range.into())
    }

    /// Read one zero-based line without its line ending.
    pub fn line(&self, index: u32) -> Result<String> {
        editor::line(index)
    }

    /// Count lines, including any final empty line.
    pub fn line_count(&self) -> Result<u32> {
        editor::line_count()
    }

    /// Convert a character offset to a zero-based line and character column.
    pub fn position(&self, offset: u32) -> Result<Position> {
        editor::position_at(offset)
    }

    /// Convert a zero-based line and character column to an offset.
    pub fn offset(&self, position: Position) -> Result<u32> {
        editor::offset_at(position)
    }

    /// Replace this command's or hook's findings. An empty slice clears them.
    /// For file positions, run a tool first and report against its saved files.
    pub fn set_diagnostics(&self, findings: &[Diagnostic]) -> Result {
        editor::set_diagnostics(findings)
    }
});

pub use editor::StorageScope;

/// Values belong to this plugin and are serialized as JSON.
pub struct Storage(StorageScope);

impl Storage {
    pub fn get<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        editor::storage_get(self.0, key)?
            .map(|s| serde_json::from_str(&s).map_err(|error| error.to_string()))
            .transpose()
    }
    pub fn set<T: serde::Serialize + ?Sized>(&self, key: &str, value: &T) -> Result {
        let text = serde_json::to_string(value).map_err(|error| error.to_string())?;
        editor::storage_set(self.0, key, Some(&text))
    }
    pub fn remove(&self, key: &str) -> Result {
        editor::storage_set(self.0, key, None)
    }
}

impl_context!(CommandContext, DocumentContext, WorkspaceContext, PickerContext => {
    /// Access private session, workspace or user values.
    pub fn storage(&self,scope:StorageScope)->Storage {Storage(scope)}

    /// Deserialize this plugin's user settings. With no settings, the input is an empty object.
    /// Fields come from `[plugins.<name>.config]` in the user's `config.toml`.
    /// Use `#[serde(default)]` on your settings type to supply defaults.
    pub fn settings<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(&editor::settings()?)
            .map_err(|error| format!("invalid plugin settings: {error}"))
    }

    /// Return the workspace root for this invocation.
    pub fn workspace_root(&self) -> Result<String> {
        editor::workspace_root()
    }
});

impl DocumentContext {
    /// Read the selection when the event belongs to the focused document.
    pub fn selection(&self) -> Result<Selection> {
        editor::get_selection()
    }
    /// Read the primary cursor for a focused document event.
    pub fn cursor(&self) -> Result<u32> {
        editor::cursor()
    }
}

impl WorkspaceContext {
    /// Queue a program and its arguments to start after a successful workspace-open hook.
    /// Background processes discard stdout and stderr.
    pub fn spawn_process(&self, argv: &[impl AsRef<str>]) -> Result {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::spawn(&argv)
    }
}

impl_context!(CommandContext, DocumentContext, PickerContext => {
    /// Run a program in a trusted workspace. Picker callbacks run from the workspace root.
    /// Commands and document hooks run from the saved file's directory. Both output streams
    /// are captured, up to 512 KiB per stream.
    pub fn run_process(&self, argv: &[impl AsRef<str>]) -> Result<ProcessOutput> {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::run(&argv)
    }

    /// Run a program with the same limits as [Self::run_process] and choose which streams to keep.
    pub fn run_process_with(
        &self,
        argv: &[impl AsRef<str>],
        options: ProcessOptions,
    ) -> Result<ProcessOutput> {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::run_with_options(&argv, options)
    }
});
