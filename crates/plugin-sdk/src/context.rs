use crate::__private::bindings::exports::mitos::plugin::callbacks::CommandOptions;
use crate::__private::bindings::mitos::plugin::{editor, syntax};
use crate::{
    Decorations, Diagnostic, Document, Event, Layer, Process, Result, Selections, Storage, Syntax,
};

pub use editor::{FileEdit, OpenFile, SearchMatch, SearchResults};

impl FileEdit {
    /// Group all edits for a single workspace-relative path.
    pub fn new(path: impl Into<String>, edits: impl IntoIterator<Item = crate::TextEdit>) -> Self {
        Self {
            path: path.into(),
            edits: edits.into_iter().collect(),
        }
    }
}

/// An interactive command with the focused document and selection.
pub struct CommandContext(pub(crate) CommandOptions);

/// A hook with the triggering document.
#[non_exhaustive]
pub struct DocumentContext(pub(crate) Event);

/// A workspace or configuration change.
#[non_exhaustive]
pub struct WorkspaceContext;

/// Search a dynamic picker or accept a row.
#[non_exhaustive]
pub struct PickerContext;

/// Load a preview for the selected row. A preview can use trusted tools
/// and read settings and saved values, but cannot update storage.
///
/// ```compile_fail
/// use mitos_plugin::PreviewContext;
/// fn cache(ctx: &PreviewContext) {
///     let _ = ctx.storage().session().set("row", "42");
/// }
/// ```
#[non_exhaustive]
pub struct PreviewContext;

/// Read settings and saved suggestions without starting external tools.
#[non_exhaustive]
pub struct CompletionContext;

/// Workspace activation can start a background process.
#[non_exhaustive]
pub struct WorkspaceOpenContext;

impl CommandContext {
    /// Display a prompt, picker or message.
    pub fn ui(&self) -> crate::Ui<'_> {
        crate::Ui::new(self)
    }

    /// Read or change the focused selection.
    pub fn selection(&self) -> Selections<'_, Self> {
        Selections { _context: self }
    }

    /// Count supplied with a keybinding.
    pub fn count(&self) -> Option<u32> {
        self.0.count
    }

    /// The register supplied to the keybinding, if any.
    pub fn register(&self) -> Option<char> {
        self.0.register
    }
}

// Keep shared operations visible on each concrete type in Rustdoc and completion.
macro_rules! impl_context {
    ($($context:ty),+ => $methods:tt) => {
        $(impl $context $methods)+
    };
}

impl_context!(CommandContext, DocumentContext, WorkspaceContext, WorkspaceOpenContext => {
    /// Set the workspace label shown by the optional plugins status line element.
    /// Pass an empty string to remove it.
    pub fn set_statusline(&self, label: &str) -> Result {
        editor::set_statusline(label)
    }

    /// Refresh this plugin's document-wide providers after updating cached data.
    pub fn refresh_providers(&self) -> Result {
        editor::refresh_providers()
    }
});

impl_context!(CommandContext, crate::ProviderContext => {
    /// Inspect this snapshot's syntax tree. Returns `None` if the language has
    /// no grammar or the editor has not finished the initial parse.
    pub fn syntax(&self) -> Option<Syntax<'_, Self>> {
        syntax::available().then_some(Syntax { _context: self })
    }
});

impl_context!(CommandContext, DocumentContext => {
    /// Replace or clear one layer in this document.
    pub fn decorations(&self, layer: Layer) -> Decorations<'_, Self> {
        Decorations { _context: self, layer }
    }

    /// The editor mode for a focused view.
    pub fn mode(&self) -> Option<String> {
        editor::mode()
    }

    /// Replace or clear findings shared by several commands and hooks.
    pub fn diagnostics(&self, group: crate::DiagnosticGroup) -> crate::Diagnostics<'_, Self> {
        crate::Diagnostics { _context: self, group }
    }

    /// Replace this command's or hook's findings. An empty slice clears them.
    /// For file positions, run a tool first and report against its saved files.
    pub fn set_diagnostics(&self, findings: &[Diagnostic]) -> Result {
        editor::set_diagnostics(findings)
    }
});

impl_context!(CommandContext, DocumentContext, crate::ProviderContext => {
    /// Read the original text or queue edits in a command.
    pub fn document(&self) -> Document<'_, Self> {
        Document { _context: self }
    }
});

impl_context!(CommandContext, PickerContext, PreviewContext, WorkspaceOpenContext => {
    /// Run external programs in a trusted workspace.
    pub fn process(&self) -> Process<'_, Self> {
        Process { _context: self }
    }
});

impl DocumentContext {
    /// Read the captured selection when this hook has a focused text view.
    /// Open, save and close hooks run without a selection.
    pub fn selection(&self) -> Option<Selections<'_, Self>> {
        editor::has_selection().then_some(Selections { _context: self })
    }

    /// The closed document can be read but cannot start a tool.
    pub fn process(&self) -> Option<Process<'_, Self>> {
        (!matches!(self.0, Event::DocumentClose)).then_some(Process { _context: self })
    }
}

impl_context!(CommandContext, DocumentContext, WorkspaceContext, WorkspaceOpenContext, CompletionContext, PickerContext, PreviewContext, crate::ProviderContext => {
    /// Access private session, workspace or user values.
    pub fn storage(&self) -> Storage<'_, Self> {
        Storage { context: self }
    }

    /// Deserialize this plugin's user settings. With no settings, the input is an empty object.
    /// Fields come from `[plugins.<name>.config]` in the user's `config.toml`.
    /// Use `#[serde(default)]` on your settings type to supply defaults.
    pub fn settings<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(&editor::settings()?)
            .map_err(|error| format!("invalid plugin settings: {error}"))
    }

    /// Access the workspace for this invocation.
    pub fn workspace(&self) -> Workspace<'_, Self> {
        Workspace { _context: self }
    }
});

/// The workspace of the current callback. Only commands in trusted workspaces
/// can search or read other files.
///
/// ```
/// use mitos_plugin::{CommandContext, Result};
/// fn modified_manifest(ctx: &CommandContext) -> Result<Option<String>> {
///     let workspace = ctx.workspace();
///     for file in workspace.open_files()? {
///         if file.modified && file.path == "Cargo.toml" {
///             return workspace.read_open_file(&file.path).map(Some);
///         }
///     }
///     Ok(None)
/// }
/// ```
///
/// ```compile_fail
/// use mitos_plugin::ProviderContext;
/// fn search(ctx: &ProviderContext) {
///     let _ = ctx.workspace().search("TODO");
/// }
/// ```
pub struct Workspace<'a, C> {
    _context: &'a C,
}

impl<C> Workspace<'_, C> {
    /// Return the workspace root for this invocation.
    pub fn root(&self) -> Result<String> {
        editor::workspace_root()
    }
}

impl Workspace<'_, CommandContext> {
    /// List open text files in the trusted workspace, in path order.
    pub fn open_files(&self) -> Result<Vec<OpenFile>> {
        editor::open_files()
    }

    /// Read one open file by its workspace-relative path, including unsaved edits.
    /// The text comes from the start of this command.
    pub fn read_open_file(&self, path: &str) -> Result<String> {
        editor::open_file_text(path)
    }

    /// Apply one group of edits per open file. Each file gets its own undo step.
    pub fn edit_files(&self, changes: &[FileEdit]) -> Result {
        editor::edit_files(changes)
    }

    /// Search once for literal text using the workspace's smart case and ignore rules.
    pub fn search(&self, query: &str) -> Result<SearchResults> {
        editor::search_workspace(query)
    }
}
