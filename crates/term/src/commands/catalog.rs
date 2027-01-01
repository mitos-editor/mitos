//! Static and typable command metadata, handler mappings, and alias lookup.

use super::{
    diagnostics::{
        diagnostic,
        Destination::{First, Last, Next, Previous},
    },
    mappable::MappableCommand,
    movement::word,
};
use crate::{
    compositor,
    ui::{
        completers::{self, Completer, CompletionResult},
        PromptEvent,
    },
};
use ::command_line::{Args, Flag, Signature};
use ::diagnostics::Severity::{Error, Hint, Info, Warning};
use editor_core::movement::{
    Movement::{Extend, Move},
    WordMotionTarget::*,
};
use std::{collections::HashMap, sync::LazyLock};

macro_rules! static_commands {
    (@preserve keep_completion) => { true };
    (@preserve) => { false };
    ( $($name:ident => $handler:expr, $doc:literal $(; $preserve:ident)? $(=> [$($alias:literal),+])?,)* ) => {
        $(
            #[allow(non_upper_case_globals)]
            pub const $name: Self = Self::Static {
                name: stringify!($name),
                fun: $handler,
                doc: $doc,
                preserves_completion: static_commands!(@preserve $($preserve)?)
            };
        )*

        pub const STATIC_COMMAND_LIST: &'static [Self] = &[
            $( Self::$name, )*
        ];

        pub(super) fn static_command_alias(name: &str) -> Option<Self> {
            match name {
                $( $( $($alias)|+ => Some(Self::$name), )? )*
                _ => None,
            }
        }
    }
}

impl MappableCommand {
    #[rustfmt::skip]
    static_commands!(
        no_op => super::application::no_op, "Do nothing",
        move_char_left => super::movement::move_char_left, "Move left",
        move_char_right => super::movement::move_char_right, "Move right",
        move_line_up => super::movement::move_line_up, "Move up",
        move_line_down => super::movement::move_line_down, "Move down",
        move_visual_line_up => super::movement::move_visual_line_up, "Move up",
        move_visual_line_down => super::movement::move_visual_line_down, "Move down",
        extend_char_left => super::movement::extend_char_left, "Extend left",
        extend_char_right => super::movement::extend_char_right, "Extend right",
        extend_line_up => super::movement::extend_line_up, "Extend up",
        extend_line_down => super::movement::extend_line_down, "Extend down",
        extend_visual_line_up => super::movement::extend_visual_line_up, "Extend up",
        extend_visual_line_down => super::movement::extend_visual_line_down, "Extend down",
        copy_selection_on_next_line => super::selection::copy_selection_on_next_line, "Copy selection on next line",
        copy_selection_on_previous_line => super::selection::copy_selection_on_prev_line, "Copy selection on previous line",
        move_next_word_start => |cx| word(cx, NextWordStart, Move), "Move to start of next word",
        move_previous_word_start => |cx| word(cx, PrevWordStart, Move), "Move to start of previous word",
        move_next_word_end => |cx| word(cx, NextWordEnd, Move), "Move to end of next word",
        move_previous_word_end => |cx| word(cx, PrevWordEnd, Move), "Move to end of previous word",
        move_next_long_word_start => |cx| word(cx, NextLongWordStart, Move), "Move to start of next long word",
        move_previous_long_word_start => |cx| word(cx, PrevLongWordStart, Move), "Move to start of previous long word",
        move_next_long_word_end => |cx| word(cx, NextLongWordEnd, Move), "Move to end of next long word",
        move_previous_long_word_end => |cx| word(cx, PrevLongWordEnd, Move), "Move to end of previous long word",
        move_next_sub_word_start => |cx| word(cx, NextSubWordStart, Move), "Move to start of next sub word",
        move_previous_sub_word_start => |cx| word(cx, PrevSubWordStart, Move), "Move to start of previous sub word",
        move_next_sub_word_end => |cx| word(cx, NextSubWordEnd, Move), "Move to end of next sub word",
        move_previous_sub_word_end => |cx| word(cx, PrevSubWordEnd, Move), "Move to end of previous sub word",
        move_parent_node_end => super::syntax::move_parent_node_end, "Move to end of the parent node",
        move_parent_node_start => super::syntax::move_parent_node_start, "Move to beginning of the parent node",
        extend_next_word_start => |cx| word(cx, NextWordStart, Extend), "Extend to start of next word",
        extend_previous_word_start => |cx| word(cx, PrevWordStart, Extend), "Extend to start of previous word",
        extend_next_word_end => |cx| word(cx, NextWordEnd, Extend), "Extend to end of next word",
        extend_previous_word_end => |cx| word(cx, PrevWordEnd, Extend), "Extend to end of previous word",
        extend_next_long_word_start => |cx| word(cx, NextLongWordStart, Extend), "Extend to start of next long word",
        extend_previous_long_word_start => |cx| word(cx, PrevLongWordStart, Extend), "Extend to start of previous long word",
        extend_next_long_word_end => |cx| word(cx, NextLongWordEnd, Extend), "Extend to end of next long word",
        extend_previous_long_word_end => |cx| word(cx, PrevLongWordEnd, Extend), "Extend to end of prev long word",
        extend_next_sub_word_start => |cx| word(cx, NextSubWordStart, Extend), "Extend to start of next sub word",
        extend_previous_sub_word_start => |cx| word(cx, PrevSubWordStart, Extend), "Extend to start of previous sub word",
        extend_next_sub_word_end => |cx| word(cx, NextSubWordEnd, Extend), "Extend to end of next sub word",
        extend_previous_sub_word_end => |cx| word(cx, PrevSubWordEnd, Extend), "Extend to end of prev sub word",
        extend_parent_node_end => super::syntax::extend_parent_node_end, "Extend to end of the parent node",
        extend_parent_node_start => super::syntax::extend_parent_node_start, "Extend to beginning of the parent node",
        find_till_next_char => super::movement::find_till_char, "Move till next occurrence of char",
        find_next_char => super::movement::find_next_char, "Move to next occurrence of char",
        extend_till_next_char => super::movement::extend_till_char, "Extend till next occurrence of char",
        extend_next_char => super::movement::extend_next_char, "Extend to next occurrence of char",
        find_till_previous_char => super::movement::till_prev_char, "Move till previous occurrence of char",
        find_previous_char => super::movement::find_prev_char, "Move to previous occurrence of char",
        extend_till_previous_char => super::movement::extend_till_prev_char, "Extend till previous occurrence of char",
        extend_previous_char => super::movement::extend_prev_char, "Extend to previous occurrence of char",
        repeat_last_motion => super::movement::repeat_last_motion, "Repeat last motion",
        replace_char => super::editing::replace_char, "Replace each selected grapheme with a character",
        replace => super::editing::replace, "Replace selections with entered text",
        switch_case => super::editing::switch_case, "Switch (toggle) case",
        switch_to_uppercase => super::editing::switch_to_uppercase, "Switch to uppercase",
        switch_to_lowercase => super::editing::switch_to_lowercase, "Switch to lowercase",
        switch_to_kebab_case => super::editing::switch_to_kebab_case, "Switch to kebab-case",
        switch_to_lower_camel_case => super::editing::switch_to_lower_camel_case, "Switch to lowerCamelCase",
        switch_to_shouty_kebab_case => super::editing::switch_to_shouty_kebab_case, "Switch to SHOUTY-KEBAB-CASE",
        switch_to_shouty_snake_case => super::editing::switch_to_shouty_snake_case, "Switch to SHOUTY_SNAKE_CASE",
        switch_to_snake_case => super::editing::switch_to_snake_case, "Switch to snake_case",
        switch_to_title_case => super::editing::switch_to_title_case, "Switch to Title Case",
        switch_to_upper_camel_case => super::editing::switch_to_upper_camel_case, "Switch to UpperCamelCase",
        switch_to_train_case => super::editing::switch_to_train_case, "Switch to Train-Case",
        page_up => super::movement::page_up, "Move page up",
        page_down => super::movement::page_down, "Move page down",
        half_page_up => super::movement::half_page_up, "Move half page up",
        half_page_down => super::movement::half_page_down, "Move half page down",
        page_cursor_up => super::movement::page_cursor_up, "Move page and cursor up",
        page_cursor_down => super::movement::page_cursor_down, "Move page and cursor down",
        page_cursor_half_up => super::movement::page_cursor_half_up, "Move page and cursor half up",
        page_cursor_half_down => super::movement::page_cursor_half_down, "Move page and cursor half down",
        select_all => super::selection::select_all, "Select whole document",
        select_regex => super::selection::select_regex, "Select all regex matches inside selections",
        split_selection => super::selection::split_selection, "Split selections on regex matches",
        split_selection_on_newline => super::selection::split_selection_on_newline, "Split selection on newlines",
        merge_selections => super::selection::merge_selections, "Merge selections",
        merge_consecutive_selections => super::selection::merge_consecutive_selections, "Merge consecutive selections",
        search_forward => super::search::search, "Search forward for regex pattern",
        search_backward => super::search::rsearch, "Search backward for regex pattern",
        search_next => super::search::search_next, "Select next search match",
        search_previous => super::search::search_prev, "Select previous search match",
        extend_search_next => super::search::extend_search_next, "Add next search match to selection",
        extend_search_previous => super::search::extend_search_prev, "Add previous search match to selection",
        search_selection => super::search::search_selection, "Use current selection as search pattern",
        search_selection_detect_word_boundaries => super::search::search_selection_detect_word_boundaries, "Use current selection as the search pattern, automatically wrapping with `\\b` on word boundaries",
        make_search_word_bounded => super::search::make_search_word_bounded, "Modify current search to make it word bounded",
        search_picker_in_current_working_directory => super::search::global_search, "Search text in the current working directory",
        search_picker_in_current_buffer => super::search::search_picker_in_current_buffer, "Search text in the current buffer",
        extend_line => super::selection::extend_line, "Select current line, if already selected, extend to another line based on the anchor",
        extend_line_below => super::selection::extend_line_below, "Select current line, if already selected, extend to next line",
        extend_line_above => super::selection::extend_line_above, "Select current line, if already selected, extend to previous line",
        select_line_above => super::selection::select_line_above, "Select current line, if already selected, extend or shrink line above based on the anchor",
        select_line_below => super::selection::select_line_below, "Select current line, if already selected, extend or shrink line below based on the anchor",
        extend_to_line_bounds => super::selection::extend_to_line_bounds, "Extend selection to line bounds",
        shrink_to_line_bounds => super::selection::shrink_to_line_bounds, "Shrink selection to line bounds",
        delete_selection => super::editing::delete_selection, "Delete selection",
        delete_selection_noyank => super::editing::delete_selection_noyank, "Delete selection without yanking",
        change_selection => super::editing::change_selection, "Change selection",
        change_selection_noyank => super::editing::change_selection_noyank, "Change selection without yanking",
        fold_close => super::folding::fold_close, "Close the innermost fold",
        fold_open => super::folding::fold_open, "Open the fold at each cursor",
        fold_toggle => super::folding::fold_toggle, "Toggle the fold at each cursor",
        fold_selection => super::folding::fold_selection, "Fold selected lines",
        fold_all => super::folding::fold_all, "Close all folds",
        fold_comments => super::folding::fold_comments, "Close all LSP comment folds",
        fold_imports => super::folding::fold_imports, "Close all LSP import folds",
        fold_regions => super::folding::fold_regions, "Close all LSP region folds",
        unfold_all => super::folding::unfold_all, "Open all folds",
        fold_toggle_all => super::folding::fold_toggle_all, "Open all folds if any are closed, otherwise close all folds",
        collapse_selection => super::selection::collapse_selection, "Collapse selection into single cursor",
        flip_selections => super::selection::flip_selections, "Flip selection cursor and anchor",
        undo_selection => super::selection::undo_selection, "Go to previous selection",
        redo_selection => super::selection::redo_selection, "Go to next selection",
        ensure_selections_forward => super::selection::ensure_selections_forward, "Ensure all selections face forward",
        insert_mode => super::mode::insert_mode, "Insert before selection"; keep_completion,
        append_mode => super::mode::append_mode, "Append after selection"; keep_completion,
        command_mode => super::command_line::command_mode, "Enter command mode",
        file_picker => super::files::file_picker, "Open file picker",
        recent_file_picker => super::files::pick_recent_files, "Open recent files picker",
        file_picker_in_current_buffer_directory => super::files::file_picker_in_current_buffer_directory, "Open file picker at current buffer's directory",
        file_picker_in_current_working_directory => super::files::file_picker_in_current_directory, "Open file picker at current working directory",
        file_explorer => super::files::file_explorer, "Open file explorer in workspace root",
        file_explorer_in_current_buffer_directory => super::files::file_explorer_in_current_buffer_directory, "Open file explorer at current buffer's directory",
        file_explorer_in_current_working_directory => super::files::file_explorer_in_current_directory, "Open file explorer at current working directory",
        code_action => super::lsp::code_action, "Perform code action",
        buffer_picker => super::buffers::buffer_picker, "Open buffer picker",
        jumplist_picker => super::navigation::jumplist_picker, "Open jumplist picker",
        quicklist_picker => super::quicklist::quicklist_picker, "Open quicklist picker",
        add_to_quicklist => super::quicklist::add_to_quicklist, "Add each selection to quicklist",
        symbol_picker => super::lsp::symbol_picker, "Open symbol picker",
        syntax_symbol_picker => super::syntax::syntax_symbol_picker, "Open symbol picker from syntax information",
        lsp_or_syntax_symbol_picker => super::symbols::lsp_or_syntax_symbol_picker, "Open symbol picker from LSP or syntax information",
        vcs_show_change => super::vcs::show_change, "Show hunk diff",
        vcs_goto_next_conflict => super::conflicts::next, "Go to the next unresolved conflict",
        vcs_goto_previous_conflict => super::conflicts::previous, "Go to the previous unresolved conflict",
        vcs_blame_line => super::vcs::blame_line, "Show line blame",
        vcs_toggle_inline_blame => super::vcs::toggle_inline_blame, "Toggle inline blame",
        vcs_history_picker => super::vcs::git_history, "Browse commits",
        vcs_file_history_picker => super::vcs::git_file_history, "Browse file history",
        vcs_stash_picker => super::vcs::git_stash_picker, "Browse stashes",
        vcs_changed_file_picker => super::vcs::changed_file_picker, "Browse changed files",
        vcs_diff => super::vcs::diff, "Show file diff",
        extend_excerpt => super::vcs::extend_excerpt, "Show more lines around the cursor",
        vcs_diff_toggle_context => super::vcs::diff_toggle_context, "Expand or collapse unchanged lines at the cursor",
        vcs_diff_toggle_full => super::vcs::diff_toggle_full, "Show or hide the rest of the file in this diff",
        vcs_diff_increase_context => super::vcs::diff_increase_context, "Show more lines around each change in this diff",
        vcs_diff_decrease_context => super::vcs::diff_decrease_context, "Show fewer lines around each change in this diff",
        vcs_diff_refresh => super::vcs::diff_refresh, "Retry loading the current diff review buffer",
        vcs_diff_open_source => super::vcs::diff_open_source, "Jump from a diff review to its source location",
        vcs_diff_open_file => super::vcs::diff_open_file, "Open the current file from a diff review",
        vcs_changed_file_picker_in_repository => super::vcs::changed_file_picker_in_repository, "Open changed file picker in repository",
        select_references_to_symbol_under_cursor => super::lsp::select_references_to_symbol_under_cursor, "Select symbol references",
        workspace_symbol_picker => super::lsp::workspace_symbol_picker, "Open workspace symbol picker",
        syntax_workspace_symbol_picker => super::syntax::syntax_workspace_symbol_picker, "Open workspace symbol picker from syntax information",
        lsp_or_syntax_workspace_symbol_picker => super::symbols::lsp_or_syntax_workspace_symbol_picker, "Open workspace symbol picker from LSP or syntax information",
        diagnostics_picker => super::diagnostics::diagnostics_picker, "Open diagnostic picker",
        workspace_diagnostics_picker => super::diagnostics::workspace_diagnostics_picker, "Open workspace diagnostic picker",
        last_picker => super::palette::last_picker, "Open last picker",
        insert_at_line_start => super::insert::insert_at_line_start, "Insert at start of line",
        insert_at_line_end => super::insert::insert_at_line_end, "Insert at end of line",
        open_below => super::insert::open_below, "Open new line below selection",
        open_above => super::insert::open_above, "Open new line above selection",
        normal_mode => super::mode::normal_mode, "Enter normal mode",
        select_mode => super::mode::select_mode, "Enter selection extend mode",
        exit_select_mode => super::mode::exit_select_mode, "Exit selection mode",
        goto_definition => super::lsp::goto_definition, "Go to definition",
        goto_declaration => super::lsp::goto_declaration, "Go to declaration",
        add_newline_above => super::insert::add_newline_above, "Add newline above",
        add_newline_below => super::insert::add_newline_below, "Add newline below",
        move_lines_up => super::editing::move_lines_up, "Move current line selection up",
        move_lines_down => super::editing::move_lines_down, "Move current line selection down",
        goto_type_definition => super::lsp::goto_type_definition, "Go to type definition",
        goto_implementation => super::lsp::goto_implementation, "Go to implementation",
        show_code_lenses_under_cursor => super::lsp::show_code_lenses_under_cursor, "Show code lenses under cursor",
        goto_file_start => super::navigation::goto_file_start, "Go to line number `<n>` else file start",
        goto_file_end => super::navigation::goto_file_end, "Go to file end",
        extend_to_file_start => super::navigation::extend_to_file_start, "Extend to line number `<n>` else file start",
        extend_to_file_end => super::navigation::extend_to_file_end, "Extend to file end",
        goto_file => super::files::goto_file, "Go to files/URLs in selections",
        goto_file_in_split_down => super::files::goto_file_hsplit, "Open files in selections below" => ["goto_file_in_horizontal_split"],
        goto_file_in_split_right => super::files::goto_file_vsplit, "Open files in selections to the right" => ["goto_file_in_vertical_split"],
        goto_reference => super::lsp::goto_reference, "Go to references",
        goto_window_top => super::movement::goto_window_top, "Go to window top",
        goto_window_center => super::movement::goto_window_center, "Go to window center",
        goto_window_bottom => super::movement::goto_window_bottom, "Go to window bottom",
        goto_last_accessed_file => super::navigation::goto_last_accessed_file, "Go to last accessed file",
        goto_last_modified_file => super::navigation::goto_last_modified_file, "Go to last modified file",
        goto_last_modification => super::navigation::goto_last_modification, "Go to last modification",
        goto_older_edit => super::navigation::goto_older_edit, "Go to an older edit location",
        goto_newer_edit => super::navigation::goto_newer_edit, "Go to a newer edit location",
        goto_line => super::navigation::goto_line, "Go to line",
        goto_last_line => super::navigation::goto_last_line, "Go to last line",
        extend_to_last_line => super::navigation::extend_to_last_line, "Extend to last line",
        goto_first_error => |cx| diagnostic(cx, First, Some(Error)), "Go to first error",
        goto_last_error => |cx| diagnostic(cx, Last, Some(Error)), "Go to last error",
        goto_next_error => |cx| diagnostic(cx, Next, Some(Error)), "Go to next error",
        goto_previous_error => |cx| diagnostic(cx, Previous, Some(Error)), "Go to previous error",
        goto_first_warning => |cx| diagnostic(cx, First, Some(Warning)), "Go to first warning diagnostic",
        goto_last_warning => |cx| diagnostic(cx, Last, Some(Warning)), "Go to last warning diagnostic",
        goto_next_warning => |cx| diagnostic(cx, Next, Some(Warning)), "Go to next warning diagnostic",
        goto_previous_warning => |cx| diagnostic(cx, Previous, Some(Warning)), "Go to previous warning diagnostic",
        goto_first_info => |cx| diagnostic(cx, First, Some(Info)), "Go to first info diagnostic",
        goto_last_info => |cx| diagnostic(cx, Last, Some(Info)), "Go to last info diagnostic",
        goto_next_info => |cx| diagnostic(cx, Next, Some(Info)), "Go to next info diagnostic",
        goto_previous_info => |cx| diagnostic(cx, Previous, Some(Info)), "Go to previous info diagnostic",
        goto_first_hint => |cx| diagnostic(cx, First, Some(Hint)), "Go to first hint diagnostic",
        goto_last_hint => |cx| diagnostic(cx, Last, Some(Hint)), "Go to last hint diagnostic",
        goto_next_hint => |cx| diagnostic(cx, Next, Some(Hint)), "Go to next hint diagnostic",
        goto_previous_hint => |cx| diagnostic(cx, Previous, Some(Hint)), "Go to previous hint diagnostic",
        goto_first_diagnostic => |cx| diagnostic(cx, First, None), "Go to first diagnostic",
        goto_last_diagnostic => |cx| diagnostic(cx, Last, None), "Go to last diagnostic",
        goto_next_diagnostic => |cx| diagnostic(cx, Next, None), "Go to next diagnostic",
        goto_previous_diagnostic => |cx| diagnostic(cx, Previous, None), "Go to previous diagnostic",
        goto_next_spelling => super::spelling::goto_next_spelling, "Go to next spelling finding",
        goto_previous_spelling => super::spelling::goto_prev_spelling, "Go to previous spelling finding",
        goto_next_quicklist => super::quicklist::goto_next_quicklist, "Go to next quicklist entry",
        goto_previous_quicklist => super::quicklist::goto_prev_quicklist, "Go to previous quicklist entry",
        goto_next_file_quicklist => super::quicklist::goto_next_file_quicklist, "Go to next quicklist entry in current file",
        goto_previous_file_quicklist => super::quicklist::goto_prev_file_quicklist, "Go to previous quicklist entry in current file",
        vcs_goto_next_change => super::vcs::goto_next_change, "Go to next change",
        vcs_goto_previous_change => super::vcs::goto_prev_change, "Go to previous change",
        vcs_goto_first_change => super::vcs::goto_first_change, "Go to first change",
        vcs_goto_last_change => super::vcs::goto_last_change, "Go to last change",
        goto_line_start => super::movement::goto_line_start, "Go to line start",
        goto_line_end => super::movement::goto_line_end, "Go to line end",
        goto_column => super::navigation::goto_column, "Go to column",
        extend_to_column => super::navigation::extend_to_column, "Extend to column",
        goto_next_buffer => super::navigation::goto_next_buffer, "Go to next buffer",
        goto_previous_buffer => super::navigation::goto_previous_buffer, "Go to previous buffer",
        goto_line_end_newline => super::movement::goto_line_end_newline, "Go to newline at line end",
        goto_first_nonwhitespace => super::movement::goto_first_nonwhitespace, "Go to first non-blank in line",
        trim_selections => super::selection::trim_selections, "Trim whitespace from selections",
        extend_to_line_start => super::movement::extend_to_line_start, "Extend to line start",
        extend_to_first_nonwhitespace => super::movement::extend_to_first_nonwhitespace, "Extend to first non-blank in line",
        extend_to_line_end => super::movement::extend_to_line_end, "Extend to line end",
        extend_to_line_end_newline => super::movement::extend_to_line_end_newline, "Extend to line end",
        signature_help => super::lsp::signature_help, "Show signature help",
        smart_tab => super::insert::smart_tab, "Insert tab if all cursors have all whitespace to their left; otherwise, run a separate command.",
        insert_tab => super::insert::insert_tab, "Insert tab char"; keep_completion,
        insert_newline => super::insert::insert_newline, "Insert newline char"; keep_completion,
        insert_char_interactive => super::insert::insert_char_interactive, "Insert an interactively-chosen char",
        append_char_interactive => super::insert::append_char_interactive, "Append an interactively-chosen char",
        delete_char_backward => super::insert::delete_char_backward, "Delete previous char"; keep_completion,
        delete_char_forward => super::insert::delete_char_forward, "Delete next char"; keep_completion,
        delete_sub_word_backward => super::insert::delete_sub_word_backward, "Delete previous subword"; keep_completion,
        delete_sub_word_forward => super::insert::delete_sub_word_forward, "Delete next subword"; keep_completion,
        delete_word_backward => super::insert::delete_word_backward, "Delete previous word"; keep_completion,
        delete_word_forward => super::insert::delete_word_forward, "Delete next word"; keep_completion,
        kill_to_line_start => super::insert::kill_to_line_start, "Delete till start of line"; keep_completion,
        kill_to_line_end => super::insert::kill_to_line_end, "Delete till end of line"; keep_completion,
        undo => super::history::undo, "Undo change",
        redo => super::history::redo, "Redo change",
        earlier => super::history::earlier, "Move backward in history",
        later => super::history::later, "Move forward in history",
        commit_undo_checkpoint => super::history::commit_undo_checkpoint, "Start a new undo step without leaving insert mode",
        yank => super::registers::yank, "Yank selection",
        yank_to_clipboard => super::registers::yank_to_clipboard, "Yank selections to clipboard",
        yank_to_primary_clipboard => super::registers::yank_to_primary_clipboard, "Yank selections to primary clipboard",
        yank_joined => super::registers::yank_joined, "Join and yank selections",
        yank_joined_to_clipboard => super::registers::yank_joined_to_clipboard, "Join and yank selections to clipboard",
        yank_primary_selection_to_clipboard => super::registers::yank_main_selection_to_clipboard, "Yank primary selection to clipboard",
        yank_joined_to_primary_clipboard => super::registers::yank_joined_to_primary_clipboard, "Join and yank selections to primary clipboard",
        yank_primary_selection_to_primary_clipboard => super::registers::yank_main_selection_to_primary_clipboard, "Yank primary selection to primary clipboard",
        replace_with_yanked => super::registers::replace_with_yanked, "Replace with yanked text",
        replace_selections_with_clipboard => super::registers::replace_selections_with_clipboard, "Replace selections by clipboard content",
        replace_selections_with_primary_clipboard => super::registers::replace_selections_with_primary_clipboard, "Replace selections by primary clipboard",
        paste_after => super::registers::paste_after, "Paste after selection",
        paste_before => super::registers::paste_before, "Paste before selection",
        paste_after_all => super::registers::paste_after_all, "Paste every register value after each selection",
        paste_before_all => super::registers::paste_before_all, "Paste every register value before each selection",
        paste_clipboard_after => super::registers::paste_clipboard_after, "Paste clipboard after selections",
        paste_clipboard_before => super::registers::paste_clipboard_before, "Paste clipboard before selections",
        paste_primary_clipboard_after => super::registers::paste_primary_clipboard_after, "Paste primary clipboard after selections",
        paste_primary_clipboard_before => super::registers::paste_primary_clipboard_before, "Paste primary clipboard before selections",
        indent => super::editing::indent, "Indent selection",
        unindent => super::editing::unindent, "Unindent selection",
        format_selections => super::formatting::format_selections, "Format selection",
        join_lines => super::editing::join_selections, "Join lines inside selection",
        join_lines_and_select_spaces => super::editing::join_selections_space, "Join lines inside selection and select spaces",
        keep_selections => super::selection::keep_selections, "Keep selections matching regex",
        remove_selections => super::selection::remove_selections, "Remove selections matching regex",
        align_selections => super::editing::align_selections, "Align selections in column",
        keep_primary_selection => super::selection::keep_primary_selection, "Keep primary selection",
        remove_primary_selection => super::selection::remove_primary_selection, "Remove primary selection",
        completion => super::completion::completion, "Invoke completion popup"; keep_completion,
        inline_completion_accept => super::completion::inline_completion_accept, "Accept inline completion"; keep_completion,
        inline_completion_dismiss => super::completion::inline_completion_dismiss, "Dismiss inline completion"; keep_completion,
        inline_completion_next => super::completion::inline_completion_next, "Cycle to next inline completion"; keep_completion,
        inline_completion_previous => super::completion::inline_completion_prev, "Cycle to previous inline completion"; keep_completion,
        inline_completion_trigger => super::completion::inline_completion_trigger, "Trigger inline completion"; keep_completion,
        hover => super::lsp::hover, "Show docs for item under cursor",
        goto_hover => super::lsp::goto_hover, "Show docs for item under cursor in a new buffer",
        toggle_comments => super::editing::toggle_comments, "Comment/uncomment selections",
        toggle_line_comments => super::editing::toggle_line_comments, "Line comment/uncomment selections",
        toggle_block_comments => super::editing::toggle_block_comments, "Block comment/uncomment selections",
        cycle_primary_selection_forward => super::selection::rotate_selections_forward, "Make the next selection primary",
        cycle_primary_selection_backward => super::selection::rotate_selections_backward, "Make the previous selection primary",
        rotate_selection_contents_forward => super::editing::rotate_selection_contents_forward, "Rotate selection contents forward",
        rotate_selection_contents_backward => super::editing::rotate_selection_contents_backward, "Rotate selections contents backward",
        reverse_selection_contents => super::editing::reverse_selection_contents, "Reverse selections contents",
        expand_selection => super::syntax::expand_selection, "Expand selection to enclosing structure",
        shrink_selection => super::syntax::shrink_selection, "Shrink selection to previously expanded structure",
        select_next_sibling => super::syntax::select_next_sibling, "Select next sibling in the syntax tree",
        select_previous_sibling => super::syntax::select_prev_sibling, "Select previous sibling in the syntax tree",
        select_all_siblings => super::syntax::select_all_siblings, "Select all siblings of the current node",
        select_all_children => super::syntax::select_all_children, "Select all children of the current node",
        jump_forward => super::navigation::jump_forward, "Jump forward on jumplist",
        jump_backward => super::navigation::jump_backward, "Jump backward on jumplist",
        save_selection => super::navigation::save_selection, "Record current selections in the jumplist",
        jump_view_right => super::windows::jump_view_right, "Jump to right split",
        jump_view_left => super::windows::jump_view_left, "Jump to left split",
        toggle_sidebar => super::windows::toggle_sidebar, "Toggle file explorer sidebar",
        focus_sidebar => super::windows::focus_sidebar, "Open and focus file explorer sidebar",
        switch_sidebar_focus => super::windows::switch_sidebar_focus, "Switch focus between editor and file explorer sidebar",
        jump_view_up => super::windows::jump_view_up, "Jump to split above",
        jump_view_down => super::windows::jump_view_down, "Jump to split below",
        swap_view_right => super::windows::swap_view_right, "Swap with right split",
        swap_view_left => super::windows::swap_view_left, "Swap with left split",
        swap_view_up => super::windows::swap_view_up, "Swap with split above",
        swap_view_down => super::windows::swap_view_down, "Swap with split below",
        transpose_view => super::windows::transpose_view, "Transpose splits",
        resize_mode => super::windows::resize_mode, "Resize windows (Enter to confirm, Escape to cancel)",
        resize_view_left => super::windows::resize_view_left, "Resize window left",
        resize_view_right => super::windows::resize_view_right, "Resize window right",
        resize_view_up => super::windows::resize_view_up, "Resize window up",
        resize_view_down => super::windows::resize_view_down, "Resize window down",
        grow_view_width => super::windows::grow_view_width, "Grow split width",
        shrink_view_width => super::windows::shrink_view_width, "Shrink split width",
        grow_view_height => super::windows::grow_view_height, "Grow split height",
        shrink_view_height => super::windows::shrink_view_height, "Shrink split height",
        equalize_views => super::windows::equalize_views, "Make all splits the same size",
        rotate_view => super::windows::rotate_view, "Go to next window",
        rotate_view_reverse => super::windows::rotate_view_reverse, "Go to previous window",
        split_down => super::windows::hsplit, "Split down" => ["split_horizontal"],
        split_down_new => super::windows::hsplit_new, "Open a scratch buffer below" => ["split_horizontal_new"],
        split_right => super::windows::vsplit, "Split right" => ["split_vertical"],
        split_right_new => super::windows::vsplit_new, "Open a scratch buffer to the right" => ["split_vertical_new"],
        split_left => super::windows::split_left, "Split left",
        split_left_new => super::windows::split_left_new, "Open a scratch buffer to the left",
        split_up => super::windows::split_up, "Split up",
        split_up_new => super::windows::split_up_new, "Open a scratch buffer above",
        close_view => super::windows::wclose, "Close current view",
        close_other_views => super::windows::wonly, "Close views except current",
        select_register => super::registers::select_register, "Select register",
        insert_register => super::registers::insert_register, "Insert register",
        copy_between_registers => super::registers::copy_between_registers, "Copy between two registers",
        center_view_horizontally => super::movement::align_view_middle, "Scroll horizontally to center the primary cursor",
        align_view_top => super::movement::align_view_top, "Align view top",
        center_view_vertically => super::movement::align_view_center, "Scroll vertically to center the primary cursor",
        align_view_bottom => super::movement::align_view_bottom, "Align view bottom",
        scroll_up => super::movement::scroll_up, "Scroll view up",
        scroll_down => super::movement::scroll_down, "Scroll view down",
        match_brackets => super::syntax::match_brackets, "Go to matching bracket",
        surround_add => super::editing::surround_add, "Surround add",
        surround_replace => super::editing::surround_replace, "Surround replace",
        surround_delete => super::editing::surround_delete, "Surround delete",
        select_textobject_around => super::textobjects::select_textobject_around, "Select around object",
        select_textobject_inner => super::textobjects::select_textobject_inner, "Select inside object",
        select_all_textobjects_around => super::textobjects::select_all_textobjects_around, "Select all textobjects around selections",
        select_all_textobjects_inner => super::textobjects::select_all_textobjects_inner, "Select all textobjects inside selections",
        goto_next_function => super::syntax::goto_next_function, "Go to next function",
        goto_previous_function => super::syntax::goto_prev_function, "Go to previous function",
        goto_next_class => super::syntax::goto_next_class, "Go to next type definition",
        goto_previous_class => super::syntax::goto_prev_class, "Go to previous type definition",
        goto_next_parameter => super::syntax::goto_next_parameter, "Go to next parameter",
        goto_previous_parameter => super::syntax::goto_prev_parameter, "Go to previous parameter",
        goto_next_comment => super::syntax::goto_next_comment, "Go to next comment",
        goto_previous_comment => super::syntax::goto_prev_comment, "Go to previous comment",
        goto_next_test => super::syntax::goto_next_test, "Go to next test",
        goto_previous_test => super::syntax::goto_prev_test, "Go to previous test",
        goto_next_xml_element => super::syntax::goto_next_xml_element, "Go to next (X)HTML element",
        goto_previous_xml_element => super::syntax::goto_prev_xml_element, "Go to previous (X)HTML element",
        goto_next_entry => super::syntax::goto_next_entry, "Go to next pairing",
        goto_previous_entry => super::syntax::goto_prev_entry, "Go to previous pairing",
        goto_next_paragraph => super::movement::goto_next_paragraph, "Go to next paragraph",
        goto_previous_paragraph => super::movement::goto_prev_paragraph, "Go to previous paragraph",
        debug_launch_picker => super::dap::dap_launch, "Choose a launch configuration and start debugging",
        debug_restart => super::dap::dap_restart, "Restart debugging session",
        debug_toggle_breakpoints => super::dap::dap_toggle_breakpoints, "Toggle breakpoints",
        debug_continue => super::dap::dap_continue, "Continue program execution",
        debug_pause => super::dap::dap_pause, "Pause program execution",
        debug_step_in => super::dap::dap_step_in, "Step in",
        debug_step_out => super::dap::dap_step_out, "Step out",
        debug_step_over => super::dap::dap_next, "Step over the current statement",
        debug_variables => super::dap::dap_variables, "Browse variables",
        debug_terminate => super::dap::dap_terminate, "End debug session",
        debug_edit_breakpoint_condition => super::dap::dap_edit_condition, "Edit breakpoint condition on current line",
        debug_edit_breakpoint_log_message => super::dap::dap_edit_log, "Edit breakpoint log message on current line",
        debug_session_picker => super::dap::dap_switch_session, "Open debug session picker",
        debug_thread_picker => super::dap::dap_switch_thread, "Choose the current debug thread",
        debug_stack_frame_picker => super::dap::dap_switch_stack_frame, "Open debug stack frame picker",
        debug_enable_exception_breakpoints => super::dap::dap_enable_exceptions, "Enable exception breakpoints",
        debug_disable_exception_breakpoints => super::dap::dap_disable_exceptions, "Disable exception breakpoints",
        shell_pipe => super::shell::shell_pipe, "Pipe selections through shell command",
        shell_pipe_to => super::shell::shell_pipe_to, "Pipe selections into shell command ignoring output",
        shell_insert_output => super::shell::shell_insert_output, "Insert shell command output before selections",
        shell_append_output => super::shell::shell_append_output, "Append shell command output after selections",
        shell_keep_pipe => super::shell::shell_keep_pipe, "Filter selections with shell predicate",
        suspend => super::application::suspend, "Suspend and return to shell",
        rename_symbol => super::lsp::rename_symbol, "Rename symbol",
        increment => super::editing::increment, "Increment item under cursor",
        decrement => super::editing::decrement, "Decrement item under cursor",
        record_macro => super::macros::record_macro, "Record macro",
        replay_macro => super::macros::replay_macro, "Replay macro",
        command_palette => super::palette::command_palette, "Open command palette",
        goto_word => super::navigation::goto_word, "Jump to a two-character label",
        extend_to_word => super::navigation::extend_to_word, "Extend to a two-character label",
        snippet_picker => super::snippets::snippet_picker, "Choose and insert a user-defined snippet",
        snippet_next_choice => super::snippets::next_snippet_choice, "Choose the next snippet placeholder value",
        snippet_previous_choice => super::snippets::prev_snippet_choice, "Choose the previous snippet placeholder value",
        snippet_next_tabstop => super::snippets::goto_next_tabstop, "Go to next snippet placeholder",
        snippet_previous_tabstop => super::snippets::goto_prev_tabstop, "Go to previous snippet placeholder",
        make_first_selection_primary => super::selection::rotate_selections_first, "Make the first selection your primary one",
        make_last_selection_primary => super::selection::rotate_selections_last, "Make the last selection your primary one",
    );
}

/// A consistent snapshot for command lookup, help, completion and the palette.
#[derive(Default)]
pub(super) struct Catalog {
    pub custom: editor_config::CustomCommands,
    pub plugins: plugins::Commands,
}

#[derive(Clone, Copy)]
pub(super) enum Entry<'a> {
    Builtin(&'static TypableCommand),
    Plugin(&'a str, &'a std::sync::Arc<plugins::Command>),
}

impl<'a> Entry<'a> {
    pub fn name(self) -> &'a str {
        match self {
            Self::Builtin(command) => command.name,
            Self::Plugin(name, _) => name,
        }
    }

    pub fn description(self) -> &'a str {
        match self {
            Self::Builtin(command) => command.doc,
            Self::Plugin(_, command) => &command.description,
        }
    }
}

impl Catalog {
    pub fn new(editor: &view::Editor) -> Self {
        Self {
            custom: editor.config().commands.clone(),
            plugins: editor.plugin_commands().clone(),
        }
    }

    /// Custom commands may shadow a provider. Their own definitions resolve
    /// directly against providers so a custom command can call its namesake.
    pub fn custom(&self, name: &str) -> Option<&editor_config::CustomCommand> {
        if name.starts_with(editor_config::CustomCommand::ESCAPE) {
            return None;
        }
        self.custom.get(name)
    }

    pub fn provider(&self, name: &str) -> Option<Entry<'_>> {
        let builtin = name.strip_prefix(editor_config::CustomCommand::ESCAPE);
        if let Some(command) = TYPABLE_COMMAND_MAP.get(builtin.unwrap_or(name)) {
            return Some(Entry::Builtin(command));
        }
        let (name, command) = self.plugins.get_key_value(name).or_else(|| {
            let (package, alias) = name.split_once('.')?;
            self.plugins.iter().find(|(key, spec)| {
                plugins::belongs_to_package(key, package)
                    && spec.rules.aliases.iter().any(|s| s == alias)
            })
        })?;
        Some(Entry::Plugin(name, command))
    }

    pub fn providers(&self) -> impl Iterator<Item = Entry<'_>> {
        TYPABLE_COMMAND_LIST
            .iter()
            .map(Entry::Builtin)
            .chain(
                self.plugins
                    .iter()
                    .map(|(name, command)| Entry::Plugin(name, command)),
            )
            .filter(|entry| self.custom(entry.name()).is_none())
    }
}

#[derive(Clone)]
pub struct TypableCommand {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub doc: &'static str,
    pub action: CommandAction,
    pub args: CommandArgs,
}

/// Ordinary commands run only on submission; previews receive prompt lifecycle events.
#[derive(Clone, Copy)]
pub enum CommandAction {
    Committed(fn(&mut compositor::Context, Args) -> anyhow::Result<()>),
    CommittedWithCallback(
        fn(&mut compositor::Context, Args) -> anyhow::Result<compositor::Callback>,
    ),
    Deferred(
        fn(
            &mut compositor::Context,
            Args,
            compositor::Callback,
        ) -> anyhow::Result<compositor::Callback>,
    ),
    Preview(fn(&mut compositor::Context, Args, PromptEvent) -> anyhow::Result<()>),
}

impl CommandAction {
    pub(super) fn execute(
        self,
        cx: &mut compositor::Context,
        args: Args,
        event: PromptEvent,
    ) -> anyhow::Result<Option<compositor::Callback>> {
        match self {
            Self::Committed(run) if event == PromptEvent::Validate => run(cx, args).map(|()| None),
            Self::CommittedWithCallback(run) if event == PromptEvent::Validate => {
                run(cx, args).map(Some)
            }
            Self::Committed(_) | Self::CommittedWithCallback(_) | Self::Deferred(_) => Ok(None),
            Self::Preview(run) => run(cx, args, event).map(|()| None),
        }
    }
}

/// Positional arity and completion come from the same required, optional and repeating arguments.
#[derive(Clone, Copy)]
pub struct CommandArgs {
    required: &'static [Completer],
    optional: &'static [Completer],
    rest: Option<Completer>,
    raw_after: Option<u8>,
    raw_words: bool,
    flags: &'static [Flag],
}

impl CommandArgs {
    const fn new(required: &'static [Completer], optional: &'static [Completer]) -> Self {
        Self {
            required,
            optional,
            rest: None,
            raw_after: None,
            raw_words: false,
            flags: &[],
        }
    }

    const fn rest(mut self, completer: Completer) -> Self {
        self.rest = Some(completer);
        self
    }

    const fn raw_after(mut self, count: u8) -> Self {
        self.raw_after = Some(count);
        self
    }

    const fn raw_words_after(mut self, count: u8) -> Self {
        self.raw_after = Some(count);
        self.raw_words = true;
        self
    }

    pub(super) fn complete(
        &self,
        editor: &view::Editor,
        n: usize,
        input: &str,
    ) -> CompletionResult {
        let complete = *self.for_argument_number(n);
        if self.raw_words && self.raw_after.is_some_and(|count| n >= usize::from(count)) {
            completers::last_word(editor, input, complete)
        } else {
            complete(editor, input)
        }
    }

    const fn flags(mut self, flags: &'static [Flag]) -> Self {
        self.flags = flags;
        self
    }

    pub const fn signature(&self) -> Signature {
        Signature {
            positionals: (
                self.required.len(),
                if self.rest.is_some() {
                    None
                } else {
                    Some(self.required.len() + self.optional.len())
                },
            ),
            raw_after: self.raw_after,
            flags: self.flags,
            ..Signature::DEFAULT
        }
    }

    pub(super) fn for_argument_number(&self, n: usize) -> &Completer {
        const NONE: Completer = completers::none;
        self.required
            .iter()
            .chain(self.optional)
            .nth(n)
            .or(self.rest.as_ref())
            .unwrap_or(&NONE)
    }
}

const BUFFER_CLOSE_OTHERS_ARGS: CommandArgs = CommandArgs::new(&[], &[]).flags(&[Flag {
    name: "skip-visible",
    alias: Some('s'),
    doc: "don't close buffers that are visible",
    ..Flag::DEFAULT
}]);

/// The raw tail stays one parsed argument and completes individual shell words.
pub const SHELL_ARGS: CommandArgs =
    CommandArgs::new(&[completers::program], &[completers::filename]).raw_words_after(1);

pub(super) const WRITE_NO_FORMAT_FLAG: Flag = Flag {
    name: "no-format",
    doc: "skip auto-formatting",
    ..Flag::DEFAULT
};

pub(super) const WRITE_NO_CODE_ACTIONS_FLAG: Flag = Flag {
    name: "no-code-actions",
    doc: "skip code actions on save",
    ..Flag::DEFAULT
};

pub const TYPABLE_COMMAND_LIST: &[TypableCommand] = &[
    TypableCommand {
        name: "exit",
        aliases: &["x", "xit"],
        doc: "Write changes to disk if the buffer is modified and then quit. Accepts an optional path (`:exit some/path.txt`).",
        action: CommandAction::Committed(super::application::typed::exit::<false>),
        args: CommandArgs::new(&[], &[completers::filename]).flags(&[WRITE_NO_FORMAT_FLAG, WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "exit!",
        aliases: &["x!", "xit!"],
        doc: "Force write changes to disk, creating necessary subdirectories, if the buffer is modified and then quit. Accepts an optional path (`:exit! some/path.txt`).",
        action: CommandAction::Committed(super::application::typed::exit::<true>),
        args: CommandArgs::new(&[], &[completers::filename]).flags(&[WRITE_NO_FORMAT_FLAG, WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "quit",
        aliases: &["q"],
        doc: "Close the current view.",
        action: CommandAction::Committed(super::application::typed::quit::<false>),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "quit!",
        aliases: &["q!"],
        doc: "Force close the current view, ignoring unsaved changes.",
        action: CommandAction::Committed(super::application::typed::quit::<true>),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "open",
        aliases: &["o", "edit", "e"],
        doc: "Open a file from disk into the current view.",
        action: CommandAction::Deferred(super::files::typed::open),
        args: CommandArgs::new(&[completers::filename], &[]).rest(completers::filename),
    },
    TypableCommand {
        name: "recent-files",
        aliases: &["oldfiles"],
        doc: "Open the recent files picker.",
        action: CommandAction::CommittedWithCallback(super::files::typed::recent_files),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "recover",
        aliases: &[],
        doc: "Review and recover unsaved file edits from a previous editor run.",
        action: CommandAction::Committed(crate::application::recover),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "recover-policy",
        aliases: &[],
        doc: "Choose whether to keep recovery drafts for this workspace.",
        action: CommandAction::CommittedWithCallback(crate::application::recover_policy),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "buffer-close",
        aliases: &["bc", "bclose"],
        doc: "Close the current buffer.",
        action: CommandAction::Committed(super::buffers::typed::buffer_close::<false>),
        args: CommandArgs::new(&[], &[]).rest(completers::buffer),
    },
    TypableCommand {
        name: "buffer-close!",
        aliases: &["bc!", "bclose!"],
        doc: "Close the current buffer forcefully, ignoring unsaved changes.",
        action: CommandAction::Committed(super::buffers::typed::buffer_close::<true>),
        args: CommandArgs::new(&[], &[]).rest(completers::buffer),
    },
    TypableCommand {
        name: "buffer-close-others",
        aliases: &["bco", "bcloseother"],
        doc: "Close all buffers but the currently focused one.",
        action: CommandAction::Committed(super::buffers::typed::buffer_close_others::<false>),
        args: BUFFER_CLOSE_OTHERS_ARGS,
    },
    TypableCommand {
        name: "buffer-close-others!",
        aliases: &["bco!", "bcloseother!"],
        doc: "Force close all buffers but the currently focused one.",
        action: CommandAction::Committed(super::buffers::typed::buffer_close_others::<true>),
        args: BUFFER_CLOSE_OTHERS_ARGS,
    },
    TypableCommand {
        name: "buffer-close-all",
        aliases: &["bca", "bcloseall"],
        doc: "Close all buffers without quitting.",
        action: CommandAction::Committed(super::buffers::typed::buffer_close_all::<false>),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "buffer-close-all!",
        aliases: &["bca!", "bcloseall!"],
        doc: "Force close all buffers ignoring unsaved changes without quitting.",
        action: CommandAction::Committed(super::buffers::typed::buffer_close_all::<true>),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "buffer-next",
        aliases: &["bn", "bnext"],
        doc: "Go to next buffer.",
        action: CommandAction::Committed(super::buffers::typed::buffer_next),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "buffer-previous",
        aliases: &["bp", "bprev"],
        doc: "Go to previous buffer.",
        action: CommandAction::Committed(super::buffers::typed::buffer_previous),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "buffer-move-previous",
        aliases: &[],
        doc: "Move current buffer one position earlier in the buffer list.",
        action: CommandAction::Committed(super::buffers::typed::buffer_move_previous),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "buffer-move-next",
        aliases: &[],
        doc: "Move current buffer one position later in the buffer list.",
        action: CommandAction::Committed(super::buffers::typed::buffer_move_next),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "buffer-move-start",
        aliases: &[],
        doc: "Move current buffer to the start of the buffer list.",
        action: CommandAction::Committed(super::buffers::typed::buffer_move_start),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "buffer-move-end",
        aliases: &[],
        doc: "Move current buffer to the end of the buffer list.",
        action: CommandAction::Committed(super::buffers::typed::buffer_move_end),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "write",
        aliases: &["w"],
        doc: "Write changes to disk. Accepts an optional path (`:write some/path.txt`).",
        action: CommandAction::Committed(super::files::typed::write::<false>),
        args: CommandArgs::new(&[], &[completers::filename]).flags(&[WRITE_NO_FORMAT_FLAG, WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "write!",
        aliases: &["w!"],
        doc: "Force write changes to disk creating necessary subdirectories. Accepts an optional path (`:write! some/path.txt`).",
        action: CommandAction::Committed(super::files::typed::write::<true>),
        args: CommandArgs::new(&[], &[completers::filename]).flags(&[WRITE_NO_FORMAT_FLAG,WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "write-buffer-close",
        aliases: &["wbc"],
        doc: "Write changes to disk and closes the buffer. Accepts an optional path (`:write-buffer-close some/path.txt`).",
        action: CommandAction::Committed(super::files::typed::write_buffer_close::<false>),
        args: CommandArgs::new(&[], &[completers::filename]).flags(&[WRITE_NO_FORMAT_FLAG,WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "write-buffer-close!",
        aliases: &["wbc!"],
        doc: "Force write changes to disk creating necessary subdirectories and closes the buffer. Accepts an optional path (`:write-buffer-close! some/path.txt`).",
        action: CommandAction::Committed(super::files::typed::write_buffer_close::<true>),
        args: CommandArgs::new(&[], &[completers::filename]).flags(&[WRITE_NO_FORMAT_FLAG,WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "new",
        aliases: &["n"],
        doc: "Create a new scratch buffer.",
        action: CommandAction::Committed(super::files::typed::new_file),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "format",
        aliases: &["fmt"],
        doc: "Format the file using an external formatter or language server.",
        action: CommandAction::Committed(super::formatting::typed::format),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "indent-style",
        aliases: &[],
        doc: "Set the indentation style for editing. ('t' for tabs or 1-16 for number of spaces.)",
        action: CommandAction::Committed(super::files::typed::set_indent_style),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "line-ending",
        aliases: &[],
        #[cfg(not(feature = "unicode-lines"))]
        doc: "Set the document's default line ending. Options: crlf, lf.",
        #[cfg(feature = "unicode-lines")]
        doc: "Set the document's default line ending. Options: crlf, lf, cr, ff, nel.",
        action: CommandAction::Committed(super::files::typed::set_line_ending),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "earlier",
        aliases: &["ear"],
        doc: "Jump back to an earlier point in edit history. Accepts a number of steps or a time span.",
        action: CommandAction::Committed(super::history::typed::earlier),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "later",
        aliases: &["lat"],
        doc: "Jump to a later point in edit history. Accepts a number of steps or a time span.",
        action: CommandAction::Committed(super::history::typed::later),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "write-quit",
        aliases: &["wq"],
        doc: "Write changes to disk and close the current view. Accepts an optional path (`:wq some/path.txt`).",
        action: CommandAction::Committed(super::application::typed::write_quit),
        args: CommandArgs::new(&[], &[completers::filename]).flags(&[WRITE_NO_FORMAT_FLAG, WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "write-quit!",
        aliases: &["wq!"],
        doc: "Write changes to disk and close the current view forcefully. Accepts an optional path (`:wq! some/path.txt`).",
        action: CommandAction::Committed(super::application::typed::force_write_quit),
        args: CommandArgs::new(&[], &[completers::filename]).flags(&[WRITE_NO_FORMAT_FLAG, WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "write-all",
        aliases: &["wa"],
        doc: "Write changes from all buffers to disk.",
        action: CommandAction::Committed(super::files::typed::write_all::<false>),
        args: CommandArgs::new(&[], &[]).flags(&[WRITE_NO_FORMAT_FLAG, WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "write-all!",
        aliases: &["wa!"],
        doc: "Forcefully write changes from all buffers to disk creating necessary subdirectories.",
        action: CommandAction::Committed(super::files::typed::write_all::<true>),
        args: CommandArgs::new(&[], &[]).flags(&[WRITE_NO_FORMAT_FLAG, WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "write-quit-all",
        aliases: &["wqa", "xa"],
        doc: "Write changes from all buffers to disk and close all views.",
        action: CommandAction::Committed(super::application::typed::write_all_quit::<false>),
        args: CommandArgs::new(&[], &[]).flags(&[WRITE_NO_FORMAT_FLAG, WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "write-quit-all!",
        aliases: &["wqa!", "xa!"],
        doc: "Forcefully write changes from all buffers to disk, creating necessary subdirectories, and close all views after successful saves.",
        action: CommandAction::Committed(super::application::typed::write_all_quit::<true>),
        args: CommandArgs::new(&[], &[]).flags(&[WRITE_NO_FORMAT_FLAG, WRITE_NO_CODE_ACTIONS_FLAG]),
    },
    TypableCommand {
        name: "quit-all",
        aliases: &["qa"],
        doc: "Close all views.",
        action: CommandAction::Committed(super::application::typed::quit_all::<false>),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "quit-all!",
        aliases: &["qa!"],
        doc: "Force close all views ignoring unsaved changes.",
        action: CommandAction::Committed(super::application::typed::quit_all::<true>),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "cquit",
        aliases: &["cq"],
        doc: "Quit with exit code (default 1). Accepts an optional integer exit code (`:cq 2`).",
        action: CommandAction::Committed(super::application::typed::cquit::<false>),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "cquit!",
        aliases: &["cq!"],
        doc: "Force quit with exit code (default 1) ignoring unsaved changes. Accepts an optional integer exit code (`:cq! 2`).",
        action: CommandAction::Committed(super::application::typed::cquit::<true>),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "theme",
        aliases: &[],
        doc: "Change the editor theme (show current theme if no name specified).",
        action: CommandAction::Preview(super::config::theme),
        args: CommandArgs::new(&[], &[completers::theme]),
    },
    TypableCommand {
        name: "yank-join",
        aliases: &[],
        doc: "Yank joined selections. A separator can be provided as first argument. Default value is newline.",
        action: CommandAction::Committed(super::registers::typed::yank_joined),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "clipboard-yank",
        aliases: &[],
        doc: "Yank main selection into system clipboard.",
        action: CommandAction::Committed(super::registers::typed::yank_main_selection_to_clipboard),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "clipboard-yank-join",
        aliases: &[],
        doc: "Yank joined selections into system clipboard. A separator can be provided as first argument. Default value is newline.", // FIXME: current UI can't display long doc.
        action: CommandAction::Committed(super::registers::typed::yank_joined_to_clipboard),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "primary-clipboard-yank",
        aliases: &[],
        doc: "Yank main selection into system primary clipboard.",
        action: CommandAction::Committed(super::registers::typed::yank_main_selection_to_primary_clipboard),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "primary-clipboard-yank-join",
        aliases: &[],
        doc: "Yank joined selections into system primary clipboard. A separator can be provided as first argument. Default value is newline.", // FIXME: current UI can't display long doc.
        action: CommandAction::Committed(super::registers::typed::yank_joined_to_primary_clipboard),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "clipboard-paste-after",
        aliases: &[],
        doc: "Paste system clipboard after selections.",
        action: CommandAction::Committed(super::registers::typed::paste_clipboard_after),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "clipboard-paste-before",
        aliases: &[],
        doc: "Paste system clipboard before selections.",
        action: CommandAction::Committed(super::registers::typed::paste_clipboard_before),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "clipboard-paste-replace",
        aliases: &[],
        doc: "Replace selections with content of system clipboard.",
        action: CommandAction::Committed(super::registers::typed::replace_selections_with_clipboard),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "primary-clipboard-paste-after",
        aliases: &[],
        doc: "Paste primary clipboard after selections.",
        action: CommandAction::Committed(super::registers::typed::paste_primary_clipboard_after),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "primary-clipboard-paste-before",
        aliases: &[],
        doc: "Paste primary clipboard before selections.",
        action: CommandAction::Committed(super::registers::typed::paste_primary_clipboard_before),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "primary-clipboard-paste-replace",
        aliases: &[],
        doc: "Replace selections with content of system primary clipboard.",
        action: CommandAction::Committed(super::registers::typed::replace_selections_with_primary_clipboard),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "show-clipboard-provider",
        aliases: &[],
        doc: "Show clipboard provider name in status bar.",
        action: CommandAction::Committed(super::registers::typed::show_clipboard_provider),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "change-current-working-directory",
        aliases: &["cd"],
        doc: "Change the current working directory.",
        action: CommandAction::Committed(super::workspace::change_current_directory),
        args: CommandArgs::new(&[completers::directory], &[]),
    },
    TypableCommand {
        name: "show-directory-stack",
        aliases: &[],
        doc: "Show the directory stack as a space-delimited string.",
        action: CommandAction::Committed(super::workspace::show_directory_stack),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "push-directory",
        aliases: &["pushd"],
        doc: "Save and then change the current directory.",
        action: CommandAction::Committed(super::workspace::push_directory),
        args: CommandArgs::new(&[completers::directory], &[]),
    },
    TypableCommand {
        name: "pop-directory",
        aliases: &["popd"],
        doc: "Remove the top entry from the directory stack, and cd to the new top directory..",
        action: CommandAction::Committed(super::workspace::pop_directory),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "show-current-working-directory",
        aliases: &["pwd"],
        doc: "Show the current working directory.",
        action: CommandAction::Committed(super::workspace::show_current_directory),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "encoding",
        aliases: &[],
        doc: "Set encoding. Based on `https://encoding.spec.whatwg.org`.",
        action: CommandAction::Committed(super::files::typed::set_encoding),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "character-info",
        aliases: &["char"],
        doc: "Get info about the character under the primary cursor.",
        action: CommandAction::Committed(super::files::typed::get_character_info),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "reload!",
        aliases: &["rl!"],
        doc: "Discard changes and reload from the source file.",
        action: CommandAction::Committed(super::files::typed::force_reload),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "reload-all!",
        aliases: &["rla!"],
        doc: "Discard changes and reload all documents from the source files.",
        action: CommandAction::Committed(super::files::typed::force_reload_all),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "reload",
        aliases: &["rl"],
        doc: "Reload from the source file if the buffer has no unsaved changes.",
        action: CommandAction::Committed(super::files::typed::reload),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "reload-all",
        aliases: &["rla"],
        doc: "Reload saved buffers, preserving documents with unsaved changes.",
        action: CommandAction::Committed(super::files::typed::reload_all),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "update",
        aliases: &["u"],
        doc: "Write changes only if the file has been modified.",
        action: CommandAction::Committed(super::files::typed::update),
        args: CommandArgs::new(&[], &[]).flags(&[WRITE_NO_FORMAT_FLAG]),
    },
    TypableCommand {
        name: "color-presentation",
        aliases: &[],
        doc: "Choose an alternate representation of the color under the cursor.",
        action: CommandAction::CommittedWithCallback(super::lsp::typed::color_presentation),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "lsp-workspace-command",
        aliases: &[],
        doc: "Open workspace command picker",
        action: CommandAction::Committed(super::lsp::typed::lsp_workspace_command),
        args: CommandArgs::new(&[], &[completers::lsp_workspace_command]).rest(completers::none).raw_after(1),
    },
    TypableCommand {
        name: "lsp-restart",
        aliases: &[],
        doc: "Restarts the given language servers, or all language servers that are used by the current file if no arguments are supplied",
        action: CommandAction::Committed(super::lsp::typed::lsp_restart),
        args: CommandArgs::new(&[], &[]).rest(completers::configured_language_servers),
    },
    TypableCommand {
        name: "lsp-stop",
        aliases: &[],
        doc: "Stops the given language servers, or all language servers that are used by the current file if no arguments are supplied",
        action: CommandAction::Committed(super::lsp::typed::lsp_stop),
        args: CommandArgs::new(&[], &[]).rest(completers::active_language_servers),
    },
    TypableCommand {
        name: "tree-sitter-scopes",
        aliases: &[],
        doc: "Display tree sitter scopes, primarily for theming and development.",
        action: CommandAction::Committed(super::syntax::typed::tree_sitter_scopes),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "highlight-inspect",
        aliases: &[],
        doc: "Inspect syntax captures, semantic classification, matching theme selectors and styles under the cursor.",
        action: CommandAction::Committed(super::syntax::typed::highlight_inspect),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "tree-sitter-layers",
        aliases: &[],
        doc: "Display language names of tree-sitter injection layers under the cursor.",
        action: CommandAction::Committed(super::syntax::typed::tree_sitter_layers),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "debug-start",
        aliases: &["dbg"],
        doc: "Start a debug session from a given template with given parameters.",
        action: CommandAction::Committed(super::dap::typed::debug_start),
        args: CommandArgs::new(&[], &[]).rest(completers::none),
    },
    TypableCommand {
        name: "debug-remote",
        aliases: &["dbg-tcp"],
        doc: "Connect to a debug adapter by TCP address and start a debugging session from a given template with given parameters.",
        action: CommandAction::Committed(super::dap::typed::debug_remote),
        args: CommandArgs::new(&[], &[]).rest(completers::none),
    },
    TypableCommand {
        name: "debug-evaluate",
        aliases: &[],
        doc: "Evaluate expression in current debug context.",
        action: CommandAction::Committed(super::dap::typed::debug_eval),
        args: CommandArgs::new(&[completers::none], &[]),
    },
    TypableCommand {
        name: "split-right",
        aliases: &["vs", "split-vertical"],
        doc: "Split right, optionally opening a file.",
        action: CommandAction::Deferred(super::windows::typed::vsplit),
        args: CommandArgs::new(&[], &[]).rest(completers::filename),
    },
    TypableCommand {
        name: "split-right-new",
        aliases: &["vnew", "split-vertical-new"],
        doc: "Open a scratch buffer to the right.",
        action: CommandAction::Committed(super::windows::typed::vsplit_new),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "split-down",
        aliases: &["hs", "sp", "split-horizontal"],
        doc: "Split down, optionally opening a file.",
        action: CommandAction::Deferred(super::windows::typed::hsplit),
        args: CommandArgs::new(&[], &[]).rest(completers::filename),
    },
    TypableCommand {
        name: "split-down-new",
        aliases: &["hnew", "split-horizontal-new"],
        doc: "Open a scratch buffer below.",
        action: CommandAction::Committed(super::windows::typed::hsplit_new),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "split-left",
        aliases: &[],
        doc: "Split left, optionally opening a file.",
        action: CommandAction::Deferred(super::windows::typed::split_left),
        args: CommandArgs::new(&[], &[]).rest(completers::filename),
    },
    TypableCommand {
        name: "split-left-new",
        aliases: &[],
        doc: "Open a scratch buffer to the left.",
        action: CommandAction::Committed(super::windows::typed::split_left_new),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "split-up",
        aliases: &[],
        doc: "Split up, optionally opening a file.",
        action: CommandAction::Deferred(super::windows::typed::split_up),
        args: CommandArgs::new(&[], &[]).rest(completers::filename),
    },
    TypableCommand {
        name: "split-up-new",
        aliases: &[],
        doc: "Open a scratch buffer above.",
        action: CommandAction::Committed(super::windows::typed::split_up_new),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "tutor",
        aliases: &[],
        doc: "Open the tutorial.",
        action: CommandAction::Committed(super::files::typed::tutor),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "goto",
        aliases: &["g"],
        doc: "Go to line number.",
        action: CommandAction::Committed(super::navigation::typed::goto_line_number),
        args: CommandArgs::new(&[completers::none], &[]),
    },
    TypableCommand {
        name: "set-language",
        aliases: &["lang"],
        doc: "Set the language of current buffer (show current language if no value specified).",
        action: CommandAction::Committed(super::files::typed::language),
        args: CommandArgs::new(&[], &[completers::language]),
    },
    TypableCommand {
        name: "set-spelling-language",
        aliases: &["spelling"],
        doc: "Set the spell-checking languages for the current buffer (e.g. `en_US`); a word is flagged only when every language rejects it. Pass `off` to disable, or no value to show the current languages.",
        action: CommandAction::Committed(super::spelling::typed::spelling_language),
        args: CommandArgs::new(&[], &[]).rest(completers::spelling_language),
    },
    TypableCommand {
        name: "set-option",
        aliases: &["set"],
        doc: "Set a config option at runtime.\nFor example to disable smart case search, use `:set search.smart-case false`.",
        action: CommandAction::Committed(super::config::set_option),
        // TODO: Add support for completion of the options value(s), when appropriate.
        args: CommandArgs::new(&[completers::setting, completers::none], &[]).raw_after(1),
    },
    TypableCommand {
        name: "toggle-option",
        aliases: &["toggle"],
        doc: "Toggle a config option at runtime.\nFor example to toggle smart case search, use `:toggle search.smart-case`.",
        action: CommandAction::Committed(super::config::toggle_option),
        args: CommandArgs::new(&[completers::setting], &[]).rest(completers::none).raw_after(1),
    },
    TypableCommand {
        name: "get-option",
        aliases: &["get"],
        doc: "Get the current value of a config option.",
        action: CommandAction::Committed(super::config::get_option),
        args: CommandArgs::new(&[completers::setting], &[]),
    },
    TypableCommand {
        name: "clear-search-highlights",
        aliases: &[],
        doc: "Clear search highlights in the focused split.",
        action: CommandAction::Committed(super::search::clear_search_highlights),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "sort",
        aliases: &[],
        doc: "Stably sort selected contents. Supports --numeric (-n), --natural (-N), --length (-l), --key (-k) REGEX and --ignore-leading-blanks (-b), plus --insensitive (-i) and --reverse (-r).",
        action: CommandAction::Committed(super::editing::typed::sort),
        args: CommandArgs::new(&[], &[]).flags(&[
                Flag {
                    name: "insensitive",
                    alias: Some('i'),
                    doc: "sort the ranges case-insensitively",
                    ..Flag::DEFAULT
                },
                Flag {
                    name: "reverse",
                    alias: Some('r'),
                    doc: "sort ranges in reverse order",
                    ..Flag::DEFAULT
                },
                Flag {
                    name: "numeric",
                    alias: Some('n'),
                    doc: "compare exact leading decimal numbers; missing numbers count as zero",
                    ..Flag::DEFAULT
                },
                Flag {
                    name: "natural",
                    alias: Some('N'),
                    doc: "compare digit runs numerically, such as item2 before item10",
                    ..Flag::DEFAULT
                },
                Flag {
                    name: "length",
                    alias: Some('l'),
                    doc: "compare Unicode character counts",
                    ..Flag::DEFAULT
                },
                Flag {
                    name: "ignore-leading-blanks",
                    alias: Some('b'),
                    doc: "ignore leading spaces and tabs in sort keys",
                    ..Flag::DEFAULT
                },
                Flag {
                    name: "key",
                    alias: Some('k'),
                    doc: "use the first regex match as the key; leave nonmatching selections in place",
                    completions: Some(&[]),
                },
            ]),
    },
    TypableCommand {
        name: "reflow",
        aliases: &[],
        doc: "Hard-wrap the current selection of lines to a given width.",
        action: CommandAction::Committed(super::editing::typed::reflow),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "tree-sitter-subtree",
        aliases: &["ts-subtree"],
        doc: "Display the smallest tree-sitter subtree that spans the primary selection, primarily for debugging queries.",
        action: CommandAction::Committed(super::syntax::typed::tree_sitter_subtree),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "snippet-insert", aliases: &[], doc: "Insert a named user-defined snippet at the selections.",
        action: CommandAction::Committed(super::snippets::typed::insert), args: CommandArgs::new(&[completers::none], &[]),
    },
    TypableCommand {
        name: "snippet-reload", aliases: &[], doc: "Reload global and trusted workspace snippet definitions.",
        action: CommandAction::Committed(super::snippets::typed::reload), args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "snippet-open", aliases: &[], doc: "Open the user snippet configuration or a named .toml file in snippets/.",
        action: CommandAction::Committed(super::snippets::typed::open), args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "snippet-open-workspace", aliases: &[], doc: "Open the workspace snippet configuration or a named .toml file in .mitos/snippets/.",
        action: CommandAction::Committed(super::snippets::typed::open_workspace), args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "plugins",
        aliases: &[],
        doc: "Browse installed plugins, inspect commands and loading errors, or reload a plugin.",
        action: CommandAction::Committed(super::plugins::browse),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "plugin-reload",
        aliases: &[],
        doc: "Reload all installed plugins or one named plugin.",
        action: CommandAction::Committed(super::plugins::reload),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "plugin-dev",
        aliases: &[],
        doc: "Build and load a Rust plugin from a directory for this session. Optionally supply a plugin name.",
        action: CommandAction::Committed(super::plugins::develop),
        args: CommandArgs::new(&[completers::directory], &[completers::none]),
    },
    TypableCommand {
        name: "config-reload",
        aliases: &[],
        doc: "Refresh user config.",
        action: CommandAction::Committed(super::config::refresh_config),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "config-open",
        aliases: &[],
        doc: "Open the user config.toml file.",
        action: CommandAction::Committed(super::config::open_config),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "config-migrate",
        aliases: &[],
        doc: "Migrate legacy user settings after confirmation, creating a backup.",
        action: CommandAction::Committed(super::config::migrate_config),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "config-migrate-workspace",
        aliases: &[],
        doc: "Migrate legacy trusted workspace settings after confirmation, creating a backup.",
        action: CommandAction::Committed(super::config::migrate_workspace_config),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "config-open-workspace",
        aliases: &[],
        doc: "Open the workspace config.toml file.",
        action: CommandAction::Committed(super::config::open_workspace_config),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "log-open",
        aliases: &[],
        doc: "Open the mitos log file.",
        action: CommandAction::Committed(super::application::typed::open_log),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "insert-output",
        aliases: &[],
        doc: "Run shell command, inserting output before each selection.",
        action: CommandAction::Committed(super::shell::typed::insert_output),
        args: SHELL_ARGS,
    },
    TypableCommand {
        name: "append-output",
        aliases: &[],
        doc: "Run shell command, appending output after each selection.",
        action: CommandAction::Committed(super::shell::typed::append_output),
        args: SHELL_ARGS,
    },
    TypableCommand {
        name: "pipe",
        aliases: &["|"],
        doc: "Pipe each selection to the shell command.",
        action: CommandAction::Committed(super::shell::typed::pipe),
        args: SHELL_ARGS,
    },
    TypableCommand {
        name: "pipe-to",
        aliases: &[],
        doc: "Pipe each selection to the shell command, ignoring output.",
        action: CommandAction::Committed(super::shell::typed::pipe_to),
        args: SHELL_ARGS,
    },
    TypableCommand {
        name: "run-shell-command",
        aliases: &["sh", "!"],
        doc: "Run a shell command",
        action: CommandAction::Committed(super::shell::typed::run_shell_command),
        args: SHELL_ARGS,
    },
    TypableCommand {
        name: "vcs-conflict-next",
        aliases: &[],
        doc: "Move to the next conflict; pass previous to move backwards.",
        action: CommandAction::CommittedWithCallback(super::conflicts::navigate),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "vcs-conflict-resolve",
        aliases: &[],
        doc: "Resolve the conflict at the cursor by keeping its current side, incoming side, base, both sides, or the section under the cursor.",
        action: CommandAction::Committed(super::conflicts::resolve),
        args: CommandArgs::new(&[completers::none], &[]),
    },
    TypableCommand {
        name: "vcs-conflict-source",
        aliases: &[],
        doc: "Open the base, current, or incoming version of a conflicted file in a read-only split.",
        action: CommandAction::Committed(super::conflicts::source),
        args: CommandArgs::new(&[completers::none], &[]),
    },
    TypableCommand {
        name: "vcs-blame",
        aliases: &[],
        doc: "Show commit details for the current line, browse changed files, or copy the commit ID or message.",
        action: CommandAction::Committed(super::vcs::typed::blame),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-branches",
        aliases: &[],
        doc: "Browse local branches. Press Enter to switch to the selected branch.",
        action: CommandAction::Committed(super::vcs::typed::branches),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-branch-create",
        aliases: &[],
        doc: "Create a local branch at the current commit without switching to it.",
        action: CommandAction::Committed(super::vcs::typed::branch_create),
        args: CommandArgs::new(&[completers::none], &[]),
    },
    TypableCommand {
        name: "vcs-branch-switch",
        aliases: &[],
        doc: "Switch to an existing local branch. Save edited files first; Git refuses to overwrite changes.",
        action: CommandAction::Committed(super::vcs::typed::branch_switch),
        args: CommandArgs::new(&[completers::none], &[]),
    },
    TypableCommand {
        name: "vcs-worktrees",
        aliases: &[],
        doc: "Browse worktrees. Enter opens the selected worktree's file picker.",
        action: CommandAction::Committed(super::vcs::typed::worktrees),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-worktree-create",
        aliases: &[],
        doc: "Create a worktree in a new folder. Give an existing branch name, or omit it to use the current commit without a branch.",
        action: CommandAction::Committed(super::vcs::typed::worktree_create),
        args: CommandArgs::new(&[completers::directory], &[completers::none]),
    },
    TypableCommand {
        name: "vcs-worktree-open",
        aliases: &[],
        doc: "Change directory to a worktree and open its file picker, keeping your open files.",
        action: CommandAction::Committed(super::vcs::typed::worktree_open),
        args: CommandArgs::new(&[completers::none], &[]),
    },
    TypableCommand {
        name: "vcs-worktree-remove",
        aliases: &[],
        doc: "Confirm removal of a clean worktree, keeping its branch.",
        action: CommandAction::Committed(super::vcs::typed::worktree_remove),
        args: CommandArgs::new(&[completers::none], &[]),
    },
    TypableCommand {
        name: "vcs-fetch",
        aliases: &[],
        doc: "Download remote commits without changing your files. Give a remote name when several are configured.",
        action: CommandAction::Committed(super::vcs::typed::fetch),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "vcs-pull",
        aliases: &[],
        doc: "Download changes and move the current branch forward without creating a merge commit. Optionally give a remote name.",
        action: CommandAction::Committed(super::vcs::typed::pull),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "vcs-push",
        aliases: &[],
        doc: "Upload commits from the current branch. Optionally give a remote name.",
        action: CommandAction::Committed(super::vcs::typed::push),
        args: CommandArgs::new(&[], &[completers::none]),
    },
    TypableCommand {
        name: "vcs-show-change",
        aliases: &[],
        doc: "Inspect the current change against HEAD, including deleted lines and unsaved edits.",
        action: CommandAction::Committed(super::vcs::typed::show_change),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-diff",
        aliases: &[],
        doc: "Review the current file. Choose head (all changes), staged (next commit), unstaged (saved changes), or buffer (unstaged and unsaved changes).",
        action: CommandAction::Committed(super::vcs::typed::diff),
        args: CommandArgs::new(&[], &[completers::diff_comparison]),
    },
    TypableCommand {
        name: "vcs-history",
        aliases: &[],
        doc: "Browse repository commits and their files.",
        action: CommandAction::Committed(super::vcs::typed::git_history),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-file-history",
        aliases: &[],
        doc: "Browse commits that changed the current file.",
        action: CommandAction::Committed(super::vcs::typed::file_history),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-diff-context",
        aliases: &[],
        doc: "Adjust the number of lines around each change (5, +1 or -1, for example). Use up, down or expand to see more nearby lines, toggle for one gap or full for the whole file.",
        action: CommandAction::Committed(super::vcs::typed::diff_context),
        args: CommandArgs::new(&[completers::diff_context], &[]).raw_after(0),
    },
    TypableCommand {
        name: "vcs-diff-refresh",
        aliases: &[],
        doc: "Reload the current diff. Reviews of past commits keep the versions originally chosen.",
        action: CommandAction::Committed(super::vcs::typed::diff_refresh),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-diff-open-source",
        aliases: &[],
        doc: "Open the source at the selected diff line.",
        action: CommandAction::Committed(super::vcs::typed::diff_open_source),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-diff-open-file",
        aliases: &[],
        doc: "Open the current file from a diff review.",
        action: CommandAction::Committed(super::vcs::typed::diff_open_file),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-restore-change",
        aliases: &[],
        doc: "Restore selected hunks from HEAD in the buffer. Use u to undo; saved files and staged changes stay unchanged.",
        action: CommandAction::Committed(super::vcs::typed::restore_change),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-changes",
        aliases: &[],
        doc: "Browse changed files in the workspace.",
        action: CommandAction::Committed(super::vcs::typed::changed_files),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-repository-changes",
        aliases: &[],
        doc: "Browse changed files throughout the current repository.",
        action: CommandAction::Committed(super::vcs::typed::repository_changes),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-stashes",
        aliases: &[],
        doc: "Browse Git stashes in the current repository.",
        action: CommandAction::Committed(super::vcs::typed::stashes),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "vcs-toggle-inline-blame",
        aliases: &[],
        doc: "Show or hide inline Git blame.",
        action: CommandAction::Committed(super::vcs::typed::toggle_blame),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "clear-register",
        aliases: &[],
        doc: "Clear given register. If no argument is provided, clear all registers.",
        action: CommandAction::Committed(super::registers::typed::clear_register),
        args: CommandArgs::new(&[], &[completers::register]),
    },
    TypableCommand {
        name: "set-register",
        aliases: &[],
        doc: "Set contents of the given register.",
        action: CommandAction::Committed(super::registers::typed::set_register),
        args: CommandArgs::new(&[completers::register, completers::none], &[]).raw_after(1),
    },
    TypableCommand {
        name: "redraw",
        aliases: &[],
        doc: "Clear and re-render the whole UI",
        action: CommandAction::Committed(super::application::typed::redraw),
        args: CommandArgs::new(&[], &[]),
    },
    TypableCommand {
        name: "move",
        aliases: &["mv"],
        doc: "Move the current buffer and its corresponding file to a different path",
        action: CommandAction::Committed(super::files::typed::move_buffer::<false>),
        args: CommandArgs::new(&[completers::filename], &[]),
    },
    TypableCommand {
        name: "move!",
        aliases: &["mv!"],
        doc: "Move the current buffer and its corresponding file to a different path creating necessary subdirectories",
        action: CommandAction::Committed(super::files::typed::move_buffer::<true>),
        args: CommandArgs::new(&[completers::filename], &[]),
    },
    TypableCommand {
        name: "yank-diagnostic",
        aliases: &[],
        doc: "Yank diagnostic(s) under primary cursor to register, or clipboard by default",
        action: CommandAction::Committed(super::diagnostics::typed::yank_diagnostic),
        args: CommandArgs::new(&[], &[completers::register]),
    },
    TypableCommand {
        name: "read",
        aliases: &["r"],
        doc: "Load a file into buffer",
        action: CommandAction::Committed(super::files::typed::read),
        args: CommandArgs::new(&[completers::filename], &[]),
    },
    TypableCommand {
        name: "echo",
        aliases: &[],
        doc: "Prints the given arguments to the statusline.",
        action: CommandAction::Committed(super::application::typed::echo),
        args: CommandArgs::new(&[completers::none], &[]).rest(completers::none),
    },
    TypableCommand {
        name: "noop",
        aliases: &[],
        doc: "Does nothing.",
        action: CommandAction::Committed(super::application::typed::noop),
        args: CommandArgs::new(&[], &[]).rest(completers::none),
    },
    TypableCommand {
        name: "workspace-trust",
        aliases: &[],
        doc: "Allow language servers and local config for the current workspace.",
        action: CommandAction::Committed(super::workspace::trust_workspace),
        args: CommandArgs::new(&[], &[]).rest(completers::none),
    },
    TypableCommand {
        name: "workspace-untrust",
        aliases: &[],
        doc: "Revoke the current workspace's trust grant or exclusion.",
        action: CommandAction::Committed(super::workspace::untrust_workspace),
        args: CommandArgs::new(&[], &[]).rest(completers::none),
    },
    TypableCommand {
        name: "workspace-exclude",
        aliases: &[],
        doc: "Mark the current workspace as never-prompt. Never prompts for trust again.",
        action: CommandAction::Committed(super::workspace::exclude_workspace),
        args: CommandArgs::new(&[], &[]).rest(completers::none),
    }
];

pub static TYPABLE_COMMAND_MAP: LazyLock<HashMap<&'static str, &'static TypableCommand>> =
    LazyLock::new(|| {
        TYPABLE_COMMAND_LIST
            .iter()
            .flat_map(|cmd| {
                std::iter::once((cmd.name, cmd))
                    .chain(cmd.aliases.iter().map(move |&alias| (alias, cmd)))
            })
            .collect()
    });
