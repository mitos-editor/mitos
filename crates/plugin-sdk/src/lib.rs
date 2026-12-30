//! Use [`Plugin`] to register callbacks in `setup`. The context passed to
//! a callback exposes the operations available to it.
//!
//! # Write a command
//!
//! This command wraps each nonempty selection in brackets. For a plugin
//! named `text-tools`, run `:text-tools.wrap` to turn `hello` into `[hello]`.
//!
//! ```no_run
//! use mitos_plugin::Plugin;
//!
//! fn setup(editor: &mut Plugin) {
//!     editor.command("wrap", "Wrap each selection in brackets", |ctx, _| {
//!         ctx.selection().transform(|text| format!("[{text}]"))
//!     });
//! }
//!
//! mitos_plugin::export!(setup);
//! ```
//!
//! # Choose a callback
//!
//! | Task | Start with | What the callback receives |
//! | --- | --- | --- |
//! | Edit text or show a prompt | [`Plugin::command`] | [`CommandContext`] and parsed [`Args`] |
//! | Register language features | [`Plugin::language`] | [`ProviderContext`] |
//! | React to an edit or save | [`Plugin::on`] | [`DocumentContext`] and the triggering [`Event`] |
//! | Start a watcher in a trusted workspace | [`Plugin::on_workspace_open`] | [`WorkspaceOpenContext`] |
//! | Jump to a visible target | [`Plugin::motion`] | The [`motion::Viewport`], search text and next [`motion::Key`] |
//! | React to files changing on disk | [`Plugin::on_files_changed`] | [`WorkspaceContext`] |
//! | Suggest command arguments | [`Plugin::completer`] | [`CompletionContext`] and the partial argument |
//! | Search a list and handle a choice | [`Plugin::picker`] | [`PickerContext`] and the query or selected row ID |
//! | Suggest [`CompletionItem`] values | [`Language::completions`] | [`ProviderContext`] and the cursor [`Position`] |
//!
//! # Read and change text
//!
//! [`Document`] and [`Selections`] read the snapshot captured when the
//! callback started. Offsets count Unicode scalar values from zero. A
//! [`Range`] excludes its end. Tool diagnostics use [`FilePosition`] with
//! a one-based line and an optional one-based UTF-8 byte column.
//!
//! A command can queue one edit batch, selection change or diagnostic
//! update. Return `Ok(())` to apply it if the snapshot is still current.
//! Returning an error discards the queued change. Writes to [`Storage`]
//! and programs started with [`Process::run`] take effect immediately.
//!
//! # Build a plugin
//!
//! Run `ms --health --summary` to find your editor's plugin API version. Use the
//! matching major and minor version of [mitos-plugin](https://crates.io/crates/mitos-plugin).
//! For example, for API 0.5 add this to your plugin's `Cargo.toml`.
//!
//! ```toml
//! [lib]
//! crate-type = ["cdylib"]
//!
//! [dependencies]
//! mitos-plugin = "0.5"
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
pub mod motion;
mod picker;
mod plugin;
mod process;
mod selection;
mod storage;
mod syntax;
mod ui;
pub use command::{Arg, Args, Command, Completer, Completion, Flag};
pub use context::{
    CommandContext, CompletionContext, DocumentContext, PickerContext, PreviewContext,
    WorkspaceContext, WorkspaceOpenContext,
};
pub use decorations::{Decoration, Decorations, Layer};
pub use diagnostics::{Diagnostic, DiagnosticGroup, Diagnostics, FilePosition, Location, Severity};
pub use document::{Document, DocumentInfo, Position, Range, TextEdit};
pub use event::{Event, Events, Hook};
pub use language::{
    CodeAction, CodeLens, CompletionItem, DocumentLink, Language, ProviderContext, TextObject,
};
pub use picker::{
    FileTarget, Page, Picker, PickerAction, PickerDetail, PickerItem, PickerOptions, PickerQuery,
    PickerTone,
};
pub use plugin::Plugin;
pub use process::{
    JobEvent, OutputMode, Process, ProcessOptions, ProcessOutput, TemporaryFile, WorkingDirectory,
};
pub use selection::{Selection, SelectionRange, Selections};
pub use storage::{Storage, Values};
pub use syntax::{Syntax, SyntaxNode, SyntaxTag};
pub use ui::{Preview, Response, Ui};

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
