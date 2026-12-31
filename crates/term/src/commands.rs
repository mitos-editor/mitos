//! Terminal command facade. Implementations and metadata live in their owning modules.

mod application;
mod buffers;
mod catalog;
mod command_line;
mod completion;
mod config;
mod conflicts;
mod context;
pub(crate) mod dap;
mod diagnostics;
mod editing;
mod files;
mod folding;
mod formatting;
mod history;
pub mod insert;
pub(crate) mod lsp;
mod macros;
mod mappable;
mod mode;
mod movement;
mod navigation;
mod palette;
mod picker;
pub(crate) mod plugins;
mod quicklist;
mod registers;
mod search;
mod selection;
pub(crate) mod shell;
mod snippets;
mod spelling;
mod symbols;
pub(crate) mod syntax;
mod textobjects;
mod vcs;
mod windows;
mod workspace;

pub use catalog::{
    CommandAction, CommandArgs, TypableCommand, SHELL_ARGS, TYPABLE_COMMAND_LIST,
    TYPABLE_COMMAND_MAP,
};
pub use command_line::complete_command_args;
pub use completion::completion;
pub use context::{Context, OnKeyCallback, PendingKey};
pub use dap::dap_toggle_breakpoints_impl;
pub use diagnostics::{diagnostics_picker, workspace_diagnostics_picker};
pub(crate) use editing::replace_selections;
pub(crate) use files::open_file_explorer;
pub use files::typed::{write_all_impl, MoveBufferOptions};
pub use insert::{CommentContinuation, Open};
pub use mappable::MappableCommand;
pub use movement::scroll;
pub(crate) use navigation::push_jump;
pub use palette::command_palette;
pub(crate) use registers::{
    paste, paste_bracketed_value, replace_selections_with_register, yank_main_selection_to_register,
};
pub(crate) use vcs::blame_commit_files;
pub use view::save::{WriteAllOptions, WriteOptions};
