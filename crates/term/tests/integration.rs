#[cfg(feature = "integration")]
mod test {
    mod helpers;
    mod sidebar;

    use editor_core::Selection;
    use language_config::AutoPairConfig;
    use term::config::Config;

    use indoc::indoc;

    use self::helpers::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn hello_world() -> anyhow::Result<()> {
        test(("#[\n|]#", "ihello world<esc>", "hello world#[|\n]#")).await?;
        Ok(())
    }

    mod auto_pairs;
    mod auto_reload;
    mod auto_save;
    mod buffer_picker;
    mod buffer_search_picker;
    mod code_action_hints;
    mod code_actions;
    mod code_lenses;
    mod command_line;
    mod command_line_visibility;
    mod command_palette;
    mod commands;
    mod completion;
    mod component_keymaps;
    mod config_application;
    mod cursor;
    mod debugger_inline_values;
    mod debugger_sessions;
    mod debugger_terminal;
    mod debugger_variables;
    mod diagnostics;
    mod document_features;
    mod document_symbols;
    mod editing_hooks;
    mod file_explorer;
    mod file_operations;
    mod folding;
    mod formatting;
    #[cfg(feature = "git")]
    mod git_diff;
    mod goto_hover;
    mod inlay_mouse_targets;
    mod inline_completion;
    mod language_features;
    mod linked_editing;
    mod long_lines;
    mod lsp_alternatives;
    mod lsp_interactions;
    mod lsp_lifecycle;
    mod lsp_workspace;
    mod movement;
    mod navigation;
    mod paste_all;
    mod picker_layout;
    mod prompt_completion;
    mod pull_diagnostics;
    mod quicklist;
    mod rename;
    mod rulers;
    mod selection_undo;
    mod semantic_tokens;
    mod signature_help;
    mod smooth_scroll;
    mod spelling;
    mod splits;
    mod startup;
    mod statusline;
    mod structural_ranges;
    mod user_snippets;
    mod workspace_confirmations;
    mod workspace_symbols;
    mod workspace_trust;
}
