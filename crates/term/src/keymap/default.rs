use std::collections::HashMap;

use super::macros::keymap;
use super::{KeyTrie, Mode};
use editor_core::hashmap;

pub fn default() -> HashMap<Mode, KeyTrie> {
    // Both Window prefixes share the C-w command order in help output.
    let window = keymap!({ "Window"
        "b" => toggle_sidebar,
        "e" => focus_sidebar,
        "C-w" | "w" => rotate_view,
        "W" => rotate_view_reverse,
        "C-s" | "s" => split_horizontal,
        "C-v" | "v" => split_vertical,
        "C-t" | "t" => transpose_view,
        "r" => resize_mode,
        "=" => equalize_views,
        "f" => goto_file_in_horizontal_split,
        "F" => goto_file_in_vertical_split,
        "C-q" | "q" => close_view,
        "C-o" | "o" => close_other_views,
        "C-h" | "h" | "left" => jump_view_left,
        "C-j" | "j" | "down" => jump_view_down,
        "C-k" | "k" | "up" => jump_view_up,
        "C-l" | "l" | "right" => jump_view_right,
        "L" | "S-right" => swap_view_right,
        "K" | "S-up" => swap_view_up,
        "H" | "S-left" => swap_view_left,
        "J" | "S-down" => swap_view_down,
        "n" => { "New split scratch buffer"
            "C-s" | "s" => split_horizontal_new,
            "C-v" | "v" => split_vertical_new,
        },
    });
    let debug = keymap!({ "Debug"
        "l" => debug_launch_picker,
        "r" => debug_restart,
        "b" => debug_toggle_breakpoints,
        "c" => debug_continue,
        "h" => debug_pause,
        "i" => debug_step_in,
        "o" => debug_step_out,
        "n" => debug_step_over,
        "v" => debug_variables,
        "t" => debug_terminate,
        "B" => { "Breakpoint settings"
            "c" => debug_edit_breakpoint_condition,
            "l" => debug_edit_breakpoint_log_message,
        },
        "s" => { "Switch"
            "s" => debug_session_picker,
            "t" => debug_thread_picker,
            "f" => debug_stack_frame_picker,
            // sl, sb
        },
        "e" => debug_enable_exception_breakpoints,
        "E" => debug_disable_exception_breakpoints,
    });
    let mut sticky_debug = debug.clone();
    if let KeyTrie::Node(node) = &mut sticky_debug {
        node.is_sticky = true;
    }
    let view = keymap!({ "View"
        "c" => fold_close,
        "o" => fold_open,
        "a" => fold_toggle,
        "f" => fold_selection,
        "C" => fold_all,
        "O" => unfold_all,
        "A" => fold_toggle_all,
        "z" => center_view_vertically,
        "t" => align_view_top,
        "b" => align_view_bottom,
        "m" => center_view_horizontally,
        "k" | "up" => scroll_up,
        "j" | "down" => scroll_down,
        "C-b" | "pageup" => page_up,
        "C-f" | "pagedown" => page_down,
        "C-u" | "backspace" => page_cursor_half_up,
        "C-d" | "space" => page_cursor_half_down,

        "/" => search_forward,
        "?" => search_backward,
        "n" => search_next,
        "N" => search_previous,
    });
    let mut sticky_view = view.clone();
    if let KeyTrie::Node(node) = &mut sticky_view {
        node.is_sticky = true;
    }
    let normal = keymap!({ "Normal mode"
        "h" | "left" => move_char_left,
        "j" | "down" => move_visual_line_down,
        "k" | "up" => move_visual_line_up,
        "l" | "right" => move_char_right,

        "t" => find_till_next_char,
        "f" => find_next_char,
        "T" => find_till_previous_char,
        "F" => find_previous_char,
        "r" => replace_char,
        "A-r" => replace,
        "R" => replace_with_yanked,
        "A-." =>  repeat_last_motion,

        "~" => switch_case,
        "`" => { "Case"
            "a" => switch_case,
            "l" => switch_to_lowercase,
            "u" => switch_to_uppercase,
            "c" => switch_to_lower_camel_case,
            "p" => switch_to_upper_camel_case,
            "s" => switch_to_snake_case,
            "S" => switch_to_shouty_snake_case,
            "k" => switch_to_kebab_case,
            "K" => switch_to_shouty_kebab_case,
            "t" => switch_to_title_case,
            "T" => switch_to_train_case,
        },
        "A-`" => switch_to_uppercase,

        "home" => goto_line_start,
        "end" => goto_line_end,

        "w" => move_next_word_start,
        "b" => move_previous_word_start,
        "e" => move_next_word_end,

        "W" => move_next_long_word_start,
        "B" => move_previous_long_word_start,
        "E" => move_next_long_word_end,

        "v" => select_mode,
        "G" => goto_line,
        "g" => { "Goto"
            "g" => goto_file_start,
            "|" => goto_column,
            "e" => goto_last_line,
            "f" => goto_file,
            "h" => goto_line_start,
            "l" => goto_line_end,
            "s" => goto_first_nonwhitespace,
            "d" => goto_definition,
            "D" => goto_declaration,
            "y" => goto_type_definition,
            "r" => goto_reference,
            "i" => goto_implementation,
            "t" => goto_window_top,
            "c" => goto_window_center,
            "b" => goto_window_bottom,
            "a" => goto_last_accessed_file,
            "m" => goto_last_modified_file,
            "n" => goto_next_buffer,
            "p" => goto_previous_buffer,
            "k" => move_line_up,
            "j" => move_line_down,
            "." => goto_last_modification,
            "-" => earlier,
            "+" => later,
            "w" => goto_word,
            ";" => extend_flash_forward,
            ":" => extend_flash_backward,
            "'" => extend_flash_forward_till,
            "\"" => extend_flash_backward_till,
        },
        ":" => command_mode,
        "A-q" => add_to_quicklist,

        "i" => insert_mode,
        "I" => insert_at_line_start,
        "a" => append_mode,
        "A" => insert_at_line_end,
        "o" => open_below,
        "O" => open_above,

        "d" => delete_selection,
        "A-d" => delete_selection_noyank,
        "ret" => vcs_diff_open_source,
        "c" => change_selection,
        "A-c" => change_selection_noyank,

        "C" => copy_selection_on_next_line,
        "A-C" => copy_selection_on_previous_line,


        "s" => select_regex,
        "A-s" => split_selection_on_newline,
        "A-minus" => merge_selections,
        "A-_" => merge_consecutive_selections,
        "S" => split_selection,
        ";" => collapse_selection,
        "A-;" => flip_selections,
        "A-o" | "A-up" => expand_selection,
        "A-i" | "A-down" => shrink_selection,
        "A-I" | "A-S-down" => select_all_children,
        "A-p" | "A-left" => select_previous_sibling,
        "A-n" | "A-right" => select_next_sibling,
        "A-e" => move_parent_node_end,
        "A-b" => move_parent_node_start,
        "A-a" => select_all_siblings,

        "%" => select_all,
        "x" => extend_line_below,
        "X" => extend_to_line_bounds,
        "A-x" => shrink_to_line_bounds,

        "m" => { "Match"
            "m" => match_brackets,
            "s" => surround_add,
            "r" => surround_replace,
            "d" => surround_delete,
            "a" => select_textobject_around,
            "i" => select_textobject_inner,
            "A" => select_all_textobjects_around,
            "I" => select_all_textobjects_inner,
        },
        "[" => { "Left bracket"
            "d" => goto_previous_diagnostic,
            "s" => goto_previous_spelling,
            "q" => goto_previous_quicklist,
            "D" => goto_first_diagnostic,
            "g" => vcs_goto_previous_change,
            "m" => vcs_goto_previous_conflict,
            "G" => vcs_goto_first_change,
            "l" => goto_previous_file_quicklist,
            "f" => goto_previous_function,
            "t" => goto_previous_class,
            "a" => goto_previous_parameter,
            "c" => goto_previous_comment,
            "e" => goto_previous_entry,
            "T" => goto_previous_test,
            "p" => goto_previous_paragraph,
            "x" => goto_previous_xml_element,
            "space" => add_newline_above,
        },
        "]" => { "Right bracket"
            "d" => goto_next_diagnostic,
            "s" => goto_next_spelling,
            "q" => goto_next_quicklist,
            "D" => goto_last_diagnostic,
            "g" => vcs_goto_next_change,
            "m" => vcs_goto_next_conflict,
            "G" => vcs_goto_last_change,
            "l" => goto_next_file_quicklist,
            "f" => goto_next_function,
            "t" => goto_next_class,
            "a" => goto_next_parameter,
            "c" => goto_next_comment,
            "e" => goto_next_entry,
            "T" => goto_next_test,
            "p" => goto_next_paragraph,
            "x" => goto_next_xml_element,
            "space" => add_newline_below,
        },

        "/" => search_forward,
        "?" => search_backward,
        "n" => search_next,
        "N" => search_previous,
        "*" => search_selection_detect_word_boundaries,
        "A-*" => search_selection,

        "u" => undo,
        "U" => redo,
        "A-u" => undo_selection,
        "A-U" => redo_selection,

        "y" => yank,
        // yank_all
        "p" => paste_after,
        // paste_all
        "P" => paste_before,

        "Q" => record_macro,
        "q" => replay_macro,

        ">" => indent,
        "<" => unindent,
        "=" => format_selections,
        "J" => join_lines,
        "A-J" => join_lines_and_select_spaces,
        "K" => keep_selections,
        "A-K" => remove_selections,

        "," => keep_primary_selection,
        "A-," => remove_primary_selection,

        // "q" => record_macro,
        // "Q" => replay_macro,

        "&" => align_selections,
        "_" => trim_selections,

        "(" => cycle_primary_selection_backward,
        ")" => cycle_primary_selection_forward,
        "A-(" => rotate_selection_contents_backward,
        "A-)" => rotate_selection_contents_forward,

        "A-:" => ensure_selections_forward,

        "esc" => normal_mode,
        "C-b" | "pageup" => page_up,
        "C-e" => switch_sidebar_focus,
        "C-f" | "pagedown" => page_down,
        "C-u" => page_cursor_half_up,
        "C-d" => page_cursor_half_down,
        "C-k" => move_lines_up,
        "C-j" => move_lines_down,

        "C-w" => (window.clone()),

        // move under <space>c
        "C-c" => toggle_comments,

        // z family for save/restore/combine from/to sels from register

        "C-i" | "tab" => jump_forward, // tab == <C-i>
        "C-o" => jump_backward,
        "C-s" => save_selection,

        "space" => { "Space"
            "f" => file_picker,
            "F" => file_picker_in_current_buffer_directory,
            "e" => file_explorer,
            "E" => file_explorer_in_current_buffer_directory,
            "b" => buffer_picker,
            "j" => jumplist_picker,
            "q" => quicklist_picker,
            "s" => lsp_or_syntax_symbol_picker,
            "S" => lsp_or_syntax_workspace_symbol_picker,
            "d" => diagnostics_picker,
            "D" => workspace_diagnostics_picker,
            "g" => { "Version control"
                "s" => vcs_changed_file_picker,
                "d" => vcs_diff,
                "f" => vcs_file_history_picker,
                "l" => vcs_history_picker,
                "b" => vcs_blame_line,
                "i" => vcs_show_change,
                "t" => vcs_toggle_inline_blame,
                "S" => vcs_stash_picker,
            },
            "a" => code_action,
            "l" => show_code_lenses_under_cursor,
            "'" => last_picker,
            "x" => (debug),
            "X" => (sticky_debug),
            "w" => (window),
            "y" => yank_to_clipboard,
            "Y" => yank_primary_selection_to_clipboard,
            "p" => paste_clipboard_after,
            "P" => paste_clipboard_before,
            "R" => replace_selections_with_clipboard,
            "/" => search_picker_in_current_working_directory,
            "k" => hover,
            "K" => goto_hover,
            "r" => rename_symbol,
            "h" => select_references_to_symbol_under_cursor,
            "c" => toggle_comments,
            "C" => toggle_block_comments,
            "A-c" => toggle_line_comments,
            "?" => command_palette,
        },
        "z" => (view),
        "Z" => (sticky_view),

        "\"" => select_register,
        "|" => shell_pipe,
        "A-|" => shell_pipe_to,
        "!" => shell_insert_output,
        "A-!" => shell_append_output,
        "$" => shell_keep_pipe,
        "C-z" => suspend,

        "C-a" => increment,
        "C-x" => decrement,
    });
    let mut select = normal.clone();
    select.merge_nodes(keymap!({ "Select mode"
        "h" | "left" => extend_char_left,
        "j" | "down" => extend_visual_line_down,
        "k" | "up" => extend_visual_line_up,
        "l" | "right" => extend_char_right,

        "w" => extend_next_word_start,
        "b" => extend_previous_word_start,
        "e" => extend_next_word_end,
        "W" => extend_next_long_word_start,
        "B" => extend_previous_long_word_start,
        "E" => extend_next_long_word_end,

        "A-e" => extend_parent_node_end,
        "A-b" => extend_parent_node_start,

        "n" => extend_search_next,
        "N" => extend_search_previous,

        "t" => extend_till_next_char,
        "f" => extend_next_char,
        "T" => extend_till_previous_char,
        "F" => extend_previous_char,

        "home" => extend_to_line_start,
        "end" => extend_to_line_end,
        "esc" => exit_select_mode,

        "v" => normal_mode,
        "g" => { "Goto"
            "g" => extend_to_file_start,
            "|" => extend_to_column,
            "e" => extend_to_last_line,
            "k" => extend_line_up,
            "j" => extend_line_down,
            "w" => extend_to_word,
        },
    }));
    let insert = keymap!({ "Insert mode"
        "esc" => normal_mode,

        "C-s" => commit_undo_checkpoint,
        "C-x" => completion,
        "C-r" => insert_register,

        "C-w" | "A-backspace" => delete_word_backward,
        "A-d" | "A-del" => delete_word_forward,
        "C-u" => kill_to_line_start,
        "C-k" => kill_to_line_end,
        "C-h" | "backspace" | "S-backspace" => delete_char_backward,
        "C-d" | "del" => delete_char_forward,
        "C-j" | "ret" => insert_newline,
        "tab" => smart_tab,
        "S-tab" => insert_tab,

        "up" => move_visual_line_up,
        "down" => move_visual_line_down,
        "left" => move_char_left,
        "right" => move_char_right,
        "pageup" => page_up,
        "pagedown" => page_down,
        "home" => goto_line_start,
        "end" => goto_line_end_newline,
    });
    hashmap!(
        Mode::Normal => normal,
        Mode::Select => select,
        Mode::Insert => insert,
    )
}
