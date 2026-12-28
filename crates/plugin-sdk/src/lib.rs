//! Register commands, event hooks, and pickers in a setup function exported with [`export!`].
//! Each callback receives only the operations available to it.
//!
//! Run `ms --health --summary` to find your editor's plugin API version. Use the
//! matching major and minor version of [mitos-plugin](https://crates.io/crates/mitos-plugin).
//! For example, for API 0.4 add this to your plugin's `Cargo.toml`.
//!
//! ```toml
//! [lib]
//! crate-type = ["cdylib"]
//!
//! [dependencies]
//! mitos-plugin = "0.4"
//! ```
//!
//! [Write a plugin](https://github.com/mitos-editor/mitos/blob/main/book/src/writing-plugins.md)
//! walks through building and testing your first command. For an unreleased API,
//! use the SDK from the same Git revision as Mitos. To generate bindings for
//! another language, use the `plugin` world in the SDK's `wit/plugin.wit` file.

mod command;
mod context;
mod decorations;
mod diagnostics;
mod document;
mod event;
mod language;
mod picker;
mod plugin;
mod process;
mod selection;
mod storage;
mod syntax;
mod ui;
pub use command::{Arg, Args, Command, Completer, Completion, Flag};
pub use context::{
    CommandContext, CompletionContext, DocumentContext, PickerContext, WorkspaceContext,
    WorkspaceOpenContext,
};
pub use decorations::{Decoration, Decorations, Layer};
pub use diagnostics::{Diagnostic, DiagnosticGroup, Diagnostics, FilePosition, Location, Severity};
pub use document::{Document, DocumentInfo, Position, Range, TextEdit};
pub use event::{Event, Events, Hook};
pub use language::{CodeLens, CompletionItem, DocumentLink, ProviderContext, TextObject};
pub use picker::{FileTarget, Page, Picker, PickerAction, PickerDetail, PickerItem, PickerTone};
pub use plugin::Plugin;
pub use process::{
    JobEvent, OutputMode, Process, ProcessOptions, ProcessOutput, TemporaryFile, WorkingDirectory,
};
pub use selection::{Selection, SelectionRange, Selections};
pub use storage::{Storage, Values};
pub use syntax::{Syntax, SyntaxNode, SyntaxTag};
pub use ui::{DocumentSpec, OutputStream, Response, Ui};

/// A callback error message for Mitos to display or log.
pub type Result<T = ()> = std::result::Result<T, String>;

/// Export one setup function. Use `fn setup(editor: &mut mitos_plugin::Plugin)`.
/// Register the same commands and hooks each time Mitos creates an instance.
#[macro_export]
macro_rules! export {
    ($setup:path) => {
        struct MitosPluginSetup;

        impl $crate::__private::Setup for MitosPluginSetup {
            fn setup(editor: &mut $crate::Plugin) {
                $setup(editor);
            }
        }

        type MitosPlugin = $crate::__private::Component<MitosPluginSetup>;
        $crate::__private::bindings::export!(MitosPlugin with_types_in $crate::__private::bindings);
    };
}

#[doc(hidden)]
#[path = "bindings.rs"]
pub mod __private;
