//! Shared services run through the public view API without a terminal or compositor.
#[path = "../support/mod.rs"]
mod support;
use support::Fixture;

mod auto_save;
#[cfg(feature = "git")]
mod blame;
mod buffer_search;
#[cfg(feature = "git")]
mod change_review;
#[cfg(feature = "git")]
mod change_review_live;
mod clipboard;
mod command_expansion;
mod completion;
mod configuration;
mod debugger;
mod debugger_breakpoints;
mod diagnostic_refresh;
mod document_lifecycle;
mod document_mutation;
mod document_settings;
mod document_transactions;
mod editor_signals;
mod file_navigation;
mod file_watching;
mod formatting;
#[cfg(feature = "git")]
mod git_operations;
#[cfg(feature = "integration")]
mod lsp_dispatch;
mod mode;
mod panes;
mod plugins;
mod save;
mod save_paths;
mod server_navigation;
#[cfg(unix)]
mod shell;
mod snippets;
mod syntax_symbols;
mod user_snippets;
mod word_completion;
mod workspace_changes;
mod workspace_confirmations;
mod workspace_edits;
mod workspace_resources;
mod workspace_search;
mod workspace_snippets;
mod workspace_trust;
mod write_completion;
