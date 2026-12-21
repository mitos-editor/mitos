use super::*;
use crate::keymap::component::ComponentKeymaps;
use crate::keymap::{self, merge_keys, KeyTrie, KeyTrieExt as _, KeyTrieNodeExt as _};
use ui_core::terminal::KittyKeyboardProtocolConfig;
use view::document::Mode;

impl Config {
    fn load_test(config: &str) -> Config {
        Config::load(Ok(&config.to_owned()), Err(ConfigLoadError::default())).unwrap()
    }

    fn load_test_result(config: &str) -> Result<Config, ConfigLoadError> {
        Config::load(Ok(&config.to_owned()), Err(ConfigLoadError::default()))
    }
}

#[test]
fn plugin_settings_only_include_the_user_config_subtable() {
    let user = r#"
[plugins.flash]
source = "author/flash.ms"
version = "v1.2.3"
config.labels = "asdf"

[plugins.go.config]
args = ["-race"]
version = "1.25"
[plugins.go.config.test]
enabled = true
"#
    .to_owned();
    let local = "[plugins.flash.config]\nlabels = 'project'".to_owned();
    let config = Config::load(Ok(&user), Ok(local.clone())).unwrap();
    let settings = &config.editor.plugin_settings;
    assert_eq!(&*settings["flash"], r#"{"labels":"asdf"}"#);
    let go: serde_json::Value = serde_json::from_str(&settings["go"]).unwrap();
    assert_eq!(
        go,
        serde_json::json!({"args":["-race"], "version":"1.25", "test":{"enabled":true}})
    );
    let sources = Config::plugin_sources(&user).unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources["flash"].repository, "author/flash.ms");
    assert_eq!(sources["flash"].version.as_deref(), Some("v1.2.3"));
    let config = Config::load(Err(ConfigLoadError::default()), Ok(local)).unwrap();
    assert!(config.editor.plugin_settings.is_empty());
}

#[test]
fn plugin_declarations_reject_unknown_fields_and_invalid_settings() {
    let source = "[plugins.flash]\nsource = 'author/flash.ms'";
    let config = Config::load_test(source);
    assert_eq!(&*config.editor.plugin_settings["flash"], "{}");
    for key in ["verison", "labels"] {
        let error = Config::plugin_sources(&format!("{source}\n{key} = 'value'")).unwrap_err();
        assert!(error
            .to_string()
            .contains(&format!("unknown field `{key}`")));
    }
    assert!(Config::load_test_result("[plugins.flash]\nconfig = 'asdf'").is_err());
    assert!(Config::load_test_result("[plugins.Bad.config]\nlabels = 'asdf'").is_err());
    let oversized = format!("[plugins.flash.config]\nlabels = '{}'", "a".repeat(65536));
    assert!(Config::load_test_result(&oversized).is_err());
}

#[test]
fn plugin_version_requires_a_source_and_a_string_tag() {
    let error = Config::plugin_sources("[plugins.flash]\nversion = 'v1'").unwrap_err();
    assert!(error
        .to_string()
        .contains("plugins.flash: version requires a source"));
    assert!(
        Config::plugin_sources("[plugins.flash]\nsource = 'owner/flash.ms'\nversion = 1").is_err()
    );
}

#[test]
fn parsing_keymaps_config_file() {
    use crate::keymap;
    use editor_core::hashmap;
    use view::document::Mode;

    let sample_keymaps = r#"
            [keys.insert]
            y = "move_line_down"
            S-C-a = "delete_selection"

            [keys.normal]
            A-F12 = "move_next_word_end"
        "#;

    let mut keys = keymap::default();
    merge_keys(
        &mut keys,
        hashmap! {
            Mode::Insert => keymap!({ "Insert mode"
                "y" => move_line_down,
                "S-C-a" => delete_selection,
            }),
            Mode::Normal => keymap!({ "Normal mode"
                "A-F12" => move_next_word_end,
            }),
        },
    );

    assert_eq!(
        Config::load_test(sample_keymaps),
        Config {
            keys,
            ..Default::default()
        }
    );
}

#[test]
fn labeled_editor_bindings_preserve_commands_and_descriptions() {
    use crate::keymap::MappableCommand;
    use ui_core::input::KeyEvent;

    let config = Config::load_test(
        r#"
            [keys.normal.space.f]
            label = "File"
            s = { label = "Save", command = ":w" }
            c = { command = ":open ~/.config/mitos/config.toml", label = "Edit Config" }
            m = { label = "Delete word", command = "@wd" }
            h = { label = "Split left", command = ["split_vertical", "normal_mode", "swap_view_left"] }
            j = ["split_horizontal", "normal_mode", "swap_view_down"]
            k = { command = "move_char_left" }
            n = { label = "One command", command = ["move_char_left"] }
            e = { label = "Empty", command = [] }
            [keys.normal.space.f.x]
            label = "Extra"
            r = { label = "Reload", command = ":reload" }
            [keys.insert]
            C-s = { label = "Save", command = ":write" }
            [keys.select]
            C-s = { label = "Save", command = ":write" }
        "#,
    );
    let path: Vec<KeyEvent> = ["space", "f"].map(|key| key.parse().unwrap()).into();
    let menu = config.keys[&Mode::Normal]
        .search(&path)
        .unwrap()
        .node()
        .unwrap();
    let binding = |key: &str| &menu[&key.parse::<KeyEvent>().unwrap()];
    let KeyTrie::Action(save) = binding("s") else {
        panic!("expected typable command");
    };
    assert_eq!(save.name(), "w");
    assert_eq!(save.doc(), "Save");
    let KeyTrie::Action(MappableCommand::Typable { name, args, doc }) = binding("c") else {
        panic!("expected open command");
    };
    assert_eq!(name, "open");
    assert_eq!(args, "~/.config/mitos/config.toml");
    assert_eq!(doc, "Edit Config");
    let KeyTrie::Action(mac) = binding("m") else {
        panic!("expected macro");
    };
    assert_eq!(mac.name(), "@wd");
    assert_eq!(mac.to_string(), "@wd");
    assert_eq!(mac.doc(), "Delete word");
    let MappableCommand::Macro { keys, .. } = mac else {
        panic!("expected macro keys");
    };
    assert_eq!(*keys, ui_core::input::parse_macro("wd").unwrap());
    assert_eq!(
        binding("k"),
        &KeyTrie::Action(MappableCommand::move_char_left)
    );
    assert_eq!(
        binding("n"),
        &KeyTrie::Sequence("One command".into(), vec![MappableCommand::move_char_left])
    );
    assert_eq!(binding("e"), &KeyTrie::Sequence("Empty".into(), vec![]));
    let info = menu.infobox();
    assert_eq!(info.title, "File");
    for description in [
        "Save",
        "Edit Config",
        "Delete word",
        "Split left",
        KeyTrie::DEFAULT_SEQUENCE_LABEL,
        "Extra",
    ] {
        assert!(info.text.contains(description), "{}", info.text);
    }
    assert_eq!(binding("x").node().unwrap().infobox().title, "Extra");
    assert!(binding("x")
        .node()
        .unwrap()
        .infobox()
        .text
        .contains("Reload"));
    assert_eq!(
        config.keys[&Mode::Normal].reverse_map()["write"],
        vec![vec![
            "space".parse().unwrap(),
            "f".parse().unwrap(),
            "s".parse().unwrap()
        ]]
    );
    for mode in [Mode::Insert, Mode::Select] {
        let KeyTrie::Action(cmd) = config.keys[&mode]
            .search(&["C-s".parse().unwrap()])
            .unwrap()
        else {
            panic!("expected a labeled binding in {mode:?}");
        };
        assert_eq!(cmd.doc(), "Save");
    }
}

#[test]
fn menu_labels_merge_defaults_global_and_workspace_recursively() {
    use ui_core::input::KeyEvent;

    let global = r#"
            [keys.normal]
            label = "Custom normal"
            [keys.normal.g]
            label = "Navigate"
            x = { label = "Global", command = ":echo global" }
            [keys.normal.g.z]
            label = "Nested"
            e = ":echo nested"
        "#
    .to_owned();
    for (label, expected) in [
        ("", "Navigate"),
        ("label = ''", "Navigate"),
        ("label = 'Project navigation'", "Project navigation"),
    ] {
        let local = format!("[keys.normal.g]\n{label}\nx = {{ label = 'Local', command = ':echo local' }}\n[keys.normal.g.z]\nr = ':reload'");
        let config = Config::load(Ok(&global), Ok(local)).unwrap();
        let root = config.keys[&Mode::Normal].node().unwrap();
        assert_eq!(root.infobox().title, "Custom normal");
        let goto = root[&"g".parse::<KeyEvent>().unwrap()].node().unwrap();
        assert_eq!(goto.infobox().title, expected);
        assert_eq!(
            goto[&"g".parse::<KeyEvent>().unwrap()],
            KeyTrie::Action(crate::commands::MappableCommand::goto_file_start)
        );
        assert!(goto.infobox().text.contains("Local"));
        let nested = goto[&"z".parse::<KeyEvent>().unwrap()].node().unwrap();
        assert_eq!(nested.infobox().title, "Nested");
        assert!(nested.contains_key(&"e".parse::<KeyEvent>().unwrap()));
        assert!(nested.contains_key(&"r".parse::<KeyEvent>().unwrap()));
    }
}

#[test]
fn empty_binding_labels_keep_default_descriptions() {
    use ui_core::input::KeyEvent;

    let config = Config::load_test(
        r#"
            [keys.normal]
            a = { label = "", command = ":buffer-close" }
            b = ":buffer-close"
            c = { label = "", command = "@wd" }
            d = "@wd"
            e = { label = "", command = ["select_all"] }
            f = ["select_all"]
            h = { label = "", command = "move_char_left" }
        "#,
    );
    let root = config.keys[&Mode::Normal].node().unwrap();
    for (left, right) in [("a", "b"), ("c", "d"), ("e", "f")] {
        let description = |key: &str| match &root[&key.parse::<KeyEvent>().unwrap()] {
            KeyTrie::Action(cmd) => cmd.doc(),
            KeyTrie::Sequence(label, _) => label,
            KeyTrie::Node(_) | KeyTrie::Unbound => panic!("expected a command or sequence"),
        };
        assert_eq!(description(left), description(right));
    }
}

#[test]
fn labeled_bindings_reject_invalid_commands_and_shapes() {
    for binding in [
        "{ label = 'Static', command = 'move_char_left' }",
        "{ label = 'Unknown', command = ':missing-command' }",
        "{ label = 'Unknown', command = 'missing_command' }",
        "{ label = 'Mixed', command = ':write', x = 'no_op' }",
        "{ label = 'Macro sequence', command = ['@wd', ':write'] }",
        "{ command = ['@wd'] }",
        "{ command = 1 }",
        "{ command = [':write', 1] }",
        "{ command = { command = ':write' } }",
        "{ label = 1, command = ':write' }",
        "{ lable = 'Misspelled', command = ':write' }",
        "{ label = 'Duplicates', C-S-a = ':write', S-C-a = ':write' }",
        "['@wd', ':write']",
    ] {
        assert!(
            Config::load_test_result(&format!("[keys.normal]\nx = {binding}")).is_err(),
            "{binding}"
        );
    }
    // Mode roots must remain keymaps, even with the command table syntax.
    assert!(Config::load_test_result("[keys.normal]\nlabel = 'Save'\ncommand = ':write'").is_err());
}

#[test]
fn keys_resolve_to_correct_defaults() {
    // From serde default
    let default_keys = Config::load_test("").keys;
    assert_eq!(default_keys, keymap::default());

    // From the Default trait
    let default_keys = Config::default().keys;
    assert_eq!(default_keys, keymap::default());
}

#[test]
fn component_keys_merge_defaults_global_and_workspace_recursively() {
    use crate::keymap::component::PickerAction;
    use ui_core::keymap::{KeymapState, Lookup};

    let global =
        "[keys.picker]\nC-j = 'move_down'\n[ keys.picker.g ]\nj = 'move_down'\nk = 'move_up'"
            .to_owned();
    let local = "[keys.picker]\nC-j = 'move_up'\nC-n = 'unbound'\n[ keys.picker.g ]\nj = ['move_start', 'move_down']".to_owned();
    let config = Config::load(Ok(&global), Ok(local)).unwrap();
    let mut state = KeymapState::default();
    let keys = &config.component_keys.picker;
    let mut lookup = |key: &str| state.lookup(keys, key.parse().unwrap());
    assert_eq!(lookup("C-j"), Lookup::Actions(&[PickerAction::MoveUp]));
    assert_eq!(lookup("C-n"), Lookup::Unbound);
    assert_eq!(lookup("tab"), Lookup::Actions(&[PickerAction::MoveDown]));
    assert_eq!(lookup("g"), Lookup::Pending);
    assert_eq!(
        lookup("j"),
        Lookup::Actions(&[PickerAction::MoveStart, PickerAction::MoveDown])
    );
    assert_eq!(lookup("g"), Lookup::Pending);
    assert_eq!(lookup("k"), Lookup::Actions(&[PickerAction::MoveUp]));
    assert_eq!(config.keys, keymap::default());
    assert_eq!(
        Config::load_test("").component_keys,
        ComponentKeymaps::default()
    );
}

#[test]
fn workspace_keymap_replacements_do_not_restore_removed_defaults() {
    use crate::keymap::component::PickerAction;
    use ui_core::keymap::{KeymapState, Lookup};

    let global =
        "[keys.normal]\ng = 'no_op'\n[keys.picker]\ntab = { j = 'move_down', k = 'move_up' }"
            .to_owned();
    let local =
        "[keys.normal]\ng = { x = 'move_char_left' }\n[keys.picker]\ntab = 'no_op'".to_owned();
    let config = Config::load(Ok(&global), Ok(local)).unwrap();
    // Replacing a prefix, then restoring it, must not resurrect its defaults.
    let keymap::KeyTrie::Node(prefix) = &config.keys[&Mode::Normal].node().unwrap()
        [&"g".parse::<ui_core::input::KeyEvent>().unwrap()]
    else {
        panic!("expected the workspace prefix");
    };
    assert_eq!(prefix.len(), 1);
    assert!(prefix.contains_key(&"x".parse::<ui_core::input::KeyEvent>().unwrap()));
    let mut state = KeymapState::default();
    assert_eq!(
        state.lookup(&config.component_keys.picker, "tab".parse().unwrap()),
        Lookup::Actions(&[])
    );
    assert_eq!(
        state.lookup(&config.component_keys.picker, "j".parse().unwrap()),
        Lookup::Unbound
    );
    assert_eq!(
        state.lookup(
            &config.component_keys.buffer_picker,
            "down".parse().unwrap()
        ),
        Lookup::Actions(&[PickerAction::MoveDown])
    );
}

#[test]
fn component_keys_reject_invalid_actions_shapes_and_contexts() {
    for config in [
        "[keys.unknown]\nj = 'move_down'",
        "[keys.picker]\nj = 'scroll_down'",
        "[keys.picker]\nC-x = 'close_buffer'",
        "[keys.picker]\nA-s = 'stage'",
        "[keys.buffer-picker]\nA-s = 'stage'",
        "[keys.git-picker]\nA-s = 'apply_stash'",
        "[keys.stash-picker]\nA-s = 'stage'",
        "[keys.menu]\nC-x = 'close_buffer'",
        "[keys.buffer-picker]\nC-x = 'scroll_down'",
        "[keys.picker]\nC-x = 'remove_entry'",
        "[keys.buffer-picker]\nC-x = 'remove_entry'",
        "[keys.quicklist-picker]\nC-x = 'close_buffer'",
        "[keys.prompt]\nj = 'move_down'",
        "[keys.menu]\nj = ':write'",
        "[keys.popup]\nj = '@abc'",
        "[keys.hover]\nj = 'missing_action'",
        "[keys.signature-help]\nj = 1",
        "[keys.picker]\nj = ['move_down', 'unbound']",
        "[keys.picker]\nnot-a-key = 'move_down'",
        "[keys]\nnormal = 'no_op'",
        // Both notations normalize to the same key event.
        "[keys.picker]\nC-S-a = 'move_down'\nS-C-a = 'move_up'",
    ] {
        assert!(Config::load_test_result(config).is_err(), "{config}");
    }
}

#[test]
fn picker_keys_inherit_shared_bindings_with_context_specific_overrides() {
    use crate::keymap::component::{PickerAction as P, PickerItemAction as I};
    use ui_core::keymap::{Keymap, KeymapState, Lookup};
    type Map = fn(&ComponentKeymaps) -> &Keymap<P>;
    let contexts: [(&str, Map, I); 7] = [
        ("buffer-picker", |maps| &maps.buffer_picker, I::CloseBuffer),
        (
            "quicklist-picker",
            |maps| &maps.quicklist_picker,
            I::RemoveQuicklistEntry,
        ),
        ("git-picker", |maps| &maps.git_picker, I::Stage),
        (
            "stash-picker",
            |maps| &maps.stash_picker,
            I::ApplyStashWithIndex,
        ),
        ("history-picker", |maps| &maps.history_picker, I::Actions),
        ("branch-picker", |maps| &maps.branch_picker, I::CreateBranch),
        (
            "worktree-picker",
            |maps| &maps.worktree_picker,
            I::CreateWorktree,
        ),
    ];
    for (context, map, action) in contexts {
        let action_name = serde_json::to_value(P::Item(action)).unwrap();
        let global = format!("[keys.picker]\nC-j = 'move_down'\ng = {{ j = 'move_up' }}\n[keys.{context}]\nC-j = 'move_up'\nC-x = ['move_down', {action_name}]\nA-z = 'unbound'\ng = {{ x = {action_name} }}");
        let local = format!("[keys.picker]\nC-j = 'move_start'\nC-k = 'move_down'\ng = {{ j = 'move_end' }}\n[keys.{context}]\nC-n = 'unbound'\nC-p = 'no_op'");
        let config = Config::load(Ok(&global), Ok(local)).unwrap();
        let mut state = KeymapState::default();
        let keys = map(&config.component_keys);
        let mut lookup = |key: &str| state.lookup(keys, key.parse().unwrap());
        assert_eq!(lookup("C-j"), Lookup::Actions(&[P::MoveUp]), "{context}");
        assert_eq!(lookup("C-k"), Lookup::Actions(&[P::MoveDown]));
        assert_eq!(
            lookup("C-x"),
            Lookup::Actions(&[P::MoveDown, P::Item(action)])
        );
        assert_eq!(lookup("A-z"), Lookup::Unbound);
        assert_eq!(lookup("C-n"), Lookup::Unbound);
        assert_eq!(lookup("C-p"), Lookup::Actions(&[]));
        assert_eq!(lookup("tab"), Lookup::Actions(&[P::MoveDown]));
        assert_eq!(lookup("g"), Lookup::Pending);
        assert_eq!(lookup("j"), Lookup::Actions(&[P::MoveEnd]));
        assert_eq!(lookup("g"), Lookup::Pending);
        assert_eq!(lookup("x"), Lookup::Actions(&[P::Item(action)]));
        assert_eq!(
            state.lookup(&config.component_keys.picker, "C-j".parse().unwrap()),
            Lookup::Actions(&[P::MoveStart])
        );
        assert_eq!(
            state.lookup(&config.component_keys.picker, "C-x".parse().unwrap()),
            Lookup::Unbound
        );
    }
    let defaults = Config::default().component_keys;
    assert_eq!(defaults.buffer_picker, defaults.picker);
    assert_eq!(
        KeymapState::default().lookup(&defaults.quicklist_picker, "C-x".parse().unwrap()),
        Lookup::Actions(&[P::Item(I::RemoveQuicklistEntry)])
    );
    assert_eq!(serde_json::to_value(P::Item(I::Stage)).unwrap(), "stage");
    assert!(Config::load_test_result("[keys.history-picker]\nC-j = 'stage'").is_err());
    let quicklist = Config::load_test("[keys.quicklist-picker]\nC-x = 'unbound'");
    assert_eq!(
        KeymapState::default().lookup(
            &quicklist.component_keys.quicklist_picker,
            "C-x".parse().unwrap()
        ),
        Lookup::Unbound
    );
}

#[test]
fn open_all_inherits_the_shared_picker_binding_and_preserves_git_actions() {
    use crate::keymap::component::PickerAction;
    use ui_core::keymap::{KeymapState, Lookup};

    let config = Config::load(
        Ok(&"[keys.picker]\nA-a = 'unbound'\nF2 = 'open_all'".to_owned()),
        Ok(String::new()),
    )
    .unwrap();
    let defaults = Config::default().component_keys;
    let keys = config.component_keys;
    let mut state = KeymapState::default();
    let alt_a = "A-a".parse().unwrap();
    for map in [&defaults.picker, &defaults.file_explorer] {
        assert_eq!(
            state.lookup(map, alt_a),
            Lookup::Actions(&[PickerAction::OpenAll])
        );
    }
    for map in [&keys.picker, &keys.file_explorer] {
        assert_eq!(state.lookup(map, alt_a), Lookup::Unbound);
        assert_eq!(
            state.lookup(map, "F2".parse().unwrap()),
            Lookup::Actions(&[PickerAction::OpenAll])
        );
    }
    assert_eq!(
        state.lookup(&keys.git_picker, "A-A".parse().unwrap()),
        Lookup::Actions(&[PickerAction::OpenAll])
    );
    assert_eq!(
        state.lookup(&keys.git_picker, alt_a),
        Lookup::Actions(&[PickerAction::Item(
            crate::keymap::component::PickerItemAction::Actions
        )])
    );
}

#[test]
fn file_explorer_keys_default_to_alt_actions_and_can_be_remapped() {
    use crate::keymap::component::{PickerAction as P, PickerItemAction as I};
    use ui_core::keymap::{KeymapState, Lookup};

    let mut state = KeymapState::default();
    let defaults = Config::default().component_keys;
    for (key, action) in [
        ("A-n", I::CreatePath),
        ("A-m", I::MovePath),
        ("A-c", I::CopyPath),
        ("A-d", I::DeletePath),
        ("A-y", I::YankPath),
    ] {
        assert_eq!(
            state.lookup(&defaults.file_explorer, key.parse().unwrap()),
            Lookup::Actions(&[P::Item(action)])
        );
    }
    // Other pickers keep their bindings for the same keys.
    assert_eq!(
        state.lookup(&defaults.picker, "A-c".parse().unwrap()),
        Lookup::Actions(&[P::ToggleCaseSensitive])
    );

    let global = r#"
        [keys.picker]
        C-j = 'move_down'
        [keys.file-explorer]
        A-d = 'unbound'
        F2 = 'move_path'
        S-del = 'delete_path'
    "#
    .to_owned();
    let config = Config::load(Ok(&global), Ok(String::new())).unwrap();
    let keys = &config.component_keys.file_explorer;
    assert_eq!(state.lookup(keys, "A-d".parse().unwrap()), Lookup::Unbound);
    assert_eq!(
        state.lookup(keys, "F2".parse().unwrap()),
        Lookup::Actions(&[P::Item(I::MovePath)])
    );
    assert_eq!(
        state.lookup(keys, "S-del".parse().unwrap()),
        Lookup::Actions(&[P::Item(I::DeletePath)])
    );
    assert_eq!(
        state.lookup(keys, "C-j".parse().unwrap()),
        Lookup::Actions(&[P::MoveDown])
    );
    // Explorer actions are local to the explorer table.
    assert!(Config::load(
        Ok(&"[keys.picker]\nF2 = 'move_path'".to_owned()),
        Ok(String::new())
    )
    .is_err());
}

#[test]
fn terminal_settings_keep_editor_table_and_merge_precedence() {
    assert_eq!(Config::load_test("").terminal, TerminalConfig::default());
    let global = "[editor]\ntrue-color = true\nundercurl = true\nkitty-keyboard-protocol = 'disabled'\nscrolloff = 7".to_owned();
    let local = "[editor]\ntrue-color = false\nkitty-keyboard-protocol = 'enabled'\n[editor.auto-save.after-delay]\nenable = true\ntimeout = 2500".to_owned();
    let config = Config::load(Ok(&global), Ok(local)).unwrap();

    assert_eq!(
        config.terminal,
        TerminalConfig {
            true_color: false,
            undercurl: true,
            keyboard: KeyboardConfig {
                kitty_protocol: KittyKeyboardProtocolConfig::Enabled
            },
            ..TerminalConfig::default()
        }
    );
    assert_eq!(config.editor.scroll.padding, 7);
    assert!(config.editor.files.auto_save.after_delay.enable);
    assert_eq!(config.editor.files.auto_save.after_delay.timeout, 2500);

    // The shared editor schema no longer contains terminal capabilities.
    let shared = serde_json::to_value(&config.editor).unwrap();
    assert!(shared.get("true-color").is_none());
    assert!(shared.get("undercurl").is_none());
    assert!(shared.get("kitty-keyboard-protocol").is_none());
}

#[test]
fn composed_settings_retain_strict_validation() {
    for settings in [
        "kitty-keyboard-protocol = 'sometimes'",
        "undercurls = true",
        "auto-save = { after-delay = { unknown = true } }",
    ] {
        assert!(
            Config::load_test_result(&format!("[editor]\n{settings}")).is_err(),
            "{settings}"
        );
    }
}

#[test]
fn composed_settings_round_trip_for_runtime_options() {
    let config = Config::load_test("[editor]\ntrue-color = true\nundercurl = true\nkitty-keyboard-protocol = 'disabled'\nidle-timeout = 123\n[editor.cursor-shape]\ninsert = 'bar'");
    let settings = config.editor_settings();
    let value = serde_json::to_value(&settings).unwrap();
    assert_eq!(value["terminal"]["true-color"], true);
    assert_eq!(value["idle-timeout"], 123);
    assert_eq!(value["cursor"]["shape"]["insert"], "bar");
    assert_eq!(
        serde_json::from_value::<EditorSettings>(value).unwrap(),
        settings
    );
}

#[test]
fn rejects_unrecognized_global_popup_border_key() {
    let config = "[editor]\npopup-border = \"none\"".to_owned();
    let error = Config::load(Ok(&config), Err(ConfigLoadError::default())).unwrap_err();
    assert!(error.to_string().contains("unknown field `popup-border`"));
}

#[test]
fn deserializes_custom_commands() {
    let config = Config::load_test(
        r#"
[commands]
":wq" = [":write", ":quit"]
":w" = ":write!"
"0" = ":goto 1"

[commands.":wcd!"]
commands = [":write! %arg{0}", ":cd %sh{ %arg{0} | path dirname }"]
desc = "Force save, then change directory"
accepts = "<path>"
completer = ":write"
"#,
    );

    assert!(config.editor.commands.get("wq").is_some());
    assert!(config.editor.commands.get("0").unwrap().hidden);
    assert_eq!(
        config
            .editor
            .commands
            .get("wcd!")
            .unwrap()
            .completer
            .as_deref(),
        Some("write")
    );
}

#[test]
fn local_custom_commands_override_global_commands() {
    let global = "[commands]\n':save' = ':write'".to_owned();
    let local = "[commands]\n':save' = ':write!'\n':quit' = ':quit'".to_owned();
    let config = Config::load(Ok(&global), Ok(local)).unwrap();

    assert_eq!(
        config.editor.commands.get("save").unwrap().commands,
        [":write!"]
    );
    assert!(config.editor.commands.get("quit").is_some());
}

#[test]
fn rejects_macros_in_command_sequences() {
    let error =
        Config::load_test_result("[commands]\n':fail' = { commands = ['@100xd', ':write'] }")
            .unwrap_err();
    assert!(error
        .to_string()
        .contains("macro keybindings may not be used in command sequences"));
}

#[test]
fn clipboard_settings_roundtrip_and_local_override_preserve_schema() {
    use ::clipboard::ClipboardProvider;
    let global = "[editor]\nclipboard-provider = 'termcode'".to_owned();
    let local = "[editor]\nclipboard-provider = 'none'".to_owned();
    let config = Config::load(Ok(&global), Ok(local)).unwrap();
    assert_eq!(config.editor.clipboard.provider, ClipboardProvider::None);
    let custom = Config::load_test(
        r#"
            [editor.clipboard-provider.custom]
            yank = { command = "read-clipboard", args = ["--text"] }
            paste = { command = "write-clipboard" }
            paste-primary = { command = "write-primary" }
        "#,
    );
    let settings = custom.editor_settings();
    let serialized = serde_json::to_value(&settings).unwrap();
    assert_eq!(
        serialized["clipboard"]["provider"]["custom"]["yank"]["command"],
        "read-clipboard"
    );
    assert_eq!(
        serialized["clipboard"]["provider"]["custom"]["paste"]["args"],
        serde_json::json!([])
    );
    assert_eq!(
        serde_json::from_value::<EditorSettings>(serialized).unwrap(),
        settings
    );
    assert!(Config::load_test_result("[editor]\nclipboard-provider = 'unknown'").is_err());
}

#[test]
fn canonical_features_preserve_legacy_behavior_and_runtime_shape() {
    let old = Config::load_test(
        r#"
            [editor]
            mouse = false
            middle-click-paste = false
            bufferline = "always"
            color-modes = true
            cursorline = true
            auto-pairs = { '(' = ')' }
            auto-save = true
            auto-format = false
            rainbow-brackets = true
            completion-trigger-len = 1
            trim-final-newlines = true
            [editor.lsp]
            display-progress-messages = true
            display-inlay-hints = true
            inlay-hints-length-limit = 30
            [editor.cursor-shape]
            insert = "bar"
        "#,
    );
    let canonical = Config::load_test(
        r#"
            [editor.mouse]
            enable = false
            middle-click-paste = false
            [editor.bufferline]
            show = "always"
            [editor.statusline.mode]
            color = true
            [editor.cursor]
            highlight-line = true
            [editor.cursor.shape]
            insert = "bar"
            [editor.auto-pairs]
            pairs = { '(' = ')' }
            [editor.files.auto-save]
            focus-lost = true
            [editor.format]
            on-save = false
            [editor.rainbow-brackets]
            enable = true
            [editor.completion]
            trigger-length = 1
            [editor.files.save]
            trim-final-newlines = true
            [editor.lsp.progress]
            enable = true
            [editor.lsp.inlay-hints]
            enable = true
            length-limit = 30
        "#,
    );
    assert_eq!(old, canonical);
    let value = serde_json::to_value(canonical.editor_settings()).unwrap();
    assert_eq!(value["lsp"]["progress"]["enable"], true);
    assert_eq!(value["completion"]["trigger-length"], 1);
    assert!(value["lsp"].get("display-progress-messages").is_none());
    assert!(value.get("completion-trigger-len").is_none());
}

#[test]
fn mixed_spellings_respect_precedence_deep_inheritance_and_array_replacement() {
    for (global, local) in [
        (
            "[editor.lsp]\ndisplay-messages = false",
            "[editor.lsp.messages]\nenable = true",
        ),
        (
            "[editor.lsp.messages]\nenable = false",
            "[editor.lsp]\ndisplay-messages = true",
        ),
    ] {
        let config = Config::load(Ok(&global.to_owned()), Ok(local.to_owned())).unwrap();
        assert!(config.editor.lsp.messages.enable);
    }
    let global = r#"
            [editor]
            rulers = [80, 120]
            [editor.files.auto-save.after-delay]
            enable = true
            timeout = 1700
            [editor.files.reload.poll]
            enable = false
            interval = 2000
            [terminal]
            true-color = true
            [terminal.launcher]
            command = "tmux"
            args = ["split-window"]
        "#
    .to_owned();
    let local = r#"
            [editor]
            rulers = []
            [editor.auto-save.after-delay]
            timeout = 900
            [editor.files.reload.poll]
            interval = 4000
        "#
    .to_owned();
    let config = Config::load(Ok(&global), Ok(local)).unwrap();
    assert!(config.editor.files.auto_save.after_delay.enable);
    assert_eq!(config.editor.files.auto_save.after_delay.timeout, 900);
    assert!(!config.editor.files.reload.poll.enable);
    assert_eq!(config.editor.files.reload.poll.interval, 4000);
    assert!(config.editor.rulers.columns.is_empty());
    assert!(config.terminal.true_color);
    assert_eq!(config.terminal.launcher.unwrap().command, "tmux");
}

#[test]
fn duplicate_aliases_and_unknown_nested_settings_are_rejected() {
    for source in [
        "[editor.lsp]\ndisplay-messages = true\nmessages.enable = false",
        "[editor]\nauto-format = true\nformat.on-save = false",
        "[editor]\ntrue-color = true\n[terminal]\ntrue-color = false",
        "[editor.lsp.messages]\nenabled = true",
        "[editor.files.reload.poll]\nintervall = 1000",
        "[editor.completion.path]\nunknown = false",
        "[editor.auto-pairs]\nenabel = false",
        "[terminal.keyboard]\nkitty-protcol = 'auto'",
    ] {
        assert!(Config::load_test_result(source).is_err(), "{source}");
    }
    // Disjoint leaves in legacy and canonical containers can coexist.
    let config = Config::load_test(
        "[editor.word-completion]\nenable = false\n[editor.completion.word]\ntrigger-length = 3",
    );
    assert!(!config.editor.completion.word.enable);
    assert_eq!(config.editor.completion.word.trigger_length.get(), 3);
    let config = Config::load_test(
        "[editor]\nword-completion = {}\n[editor.completion.word]\nenable = false",
    );
    assert!(!config.editor.completion.word.enable);
}

#[test]
fn rulers_normalize_legacy_arrays_before_layering() {
    for (user, project, expected) in [
        (
            "[editor]\nrulers = [80, 120]",
            "[editor.rulers]\nstyle = 'glyph'\ncharacter = '|'",
            vec![80, 120],
        ),
        (
            "[editor.rulers]\ncolumns = [80, 120]\nstyle = 'glyph'\ncharacter = '|'",
            "[editor]\nrulers = []",
            vec![],
        ),
        (
            "[editor]\nrulers = [80]",
            "[editor.rulers]\ncolumns = [40]\nstyle = 'glyph'\ncharacter = '|'",
            vec![40],
        ),
    ] {
        let config = Config::load(Ok(&user.to_owned()), Ok(project.to_owned())).unwrap();
        assert_eq!(config.editor.rulers.columns, expected);
        assert_eq!(config.editor.rulers.character, '|');
        assert_eq!(config.editor.rulers.style, editor_config::RulerStyle::Glyph);
        let serialized = serde_json::to_value(config.editor_settings()).unwrap();
        assert_eq!(serialized["rulers"]["character"], "|");
        assert_eq!(serialized["rulers"]["style"], "glyph");
    }
    assert!(Config::load_test_result("[editor.rulers]\nchar = '|'").is_err());
    assert!(Config::load_test_result("[editor]\nrulers = [80]\nrulers.columns = [40]").is_err());
}

#[test]
fn popup_border_overrides_merge_by_feature_and_can_restore_inheritance() {
    use crate::ui::PopupBorder;
    use editor_config::{BorderStyle, BorderStyleOverride};

    let user = "[editor]\nborder-style = 'rounded'\n[editor.lsp.hover]\nborder-style = 'none'\n[editor.completion]\nborder-style = 'plain'".to_owned();
    let project = "[editor]\nborder-style = 'double'\n[editor.lsp.signature-help]\nshow-documentation = false".to_owned();
    let merged = Config::load(Ok(&user), Ok(project)).unwrap().editor;
    assert_eq!(PopupBorder::Hover.resolve(&merged), BorderStyle::None);
    assert_eq!(PopupBorder::Completion.resolve(&merged), BorderStyle::Plain);
    assert_eq!(
        PopupBorder::SignatureHelp.resolve(&merged),
        BorderStyle::Double
    );
    assert!(merged.lsp.signature_help.auto_trigger);
    assert!(!merged.lsp.signature_help.show_documentation);

    let project = "[editor]\nborder-style = 'double'\n[editor.lsp.hover]\nborder-style = 'inherit'"
        .to_owned();
    let merged = Config::load(Ok(&user), Ok(project)).unwrap().editor;
    assert_eq!(merged.lsp.hover.border_style, BorderStyleOverride::Inherit);
    assert_eq!(PopupBorder::Hover.resolve(&merged), BorderStyle::Double);
    assert_eq!(PopupBorder::Completion.resolve(&merged), BorderStyle::Plain);
}

#[test]
fn custom_command_keybindings_load_after_merging_layers() {
    let global = r#"
[commands]
":git-blame" = ":echo %sh{git blame -L %{cursor_line},+1 %{buffer_name}}"
[keys.normal]
G = ":git-blame"
[keys.insert]
C-g = { label = "Blame", command = ":git-blame" }
[keys.select.space]
g = [":git-blame", "normal_mode"]
"#
    .to_owned();
    let local = r#"
[commands]
":git-blame" = ":echo workspace"
[keys.normal]
B = ":git-blame"
"#
    .to_owned();
    let config = Config::load(Ok(&global), Ok(local)).unwrap();
    assert_eq!(
        config.editor.commands.get("git-blame").unwrap().commands,
        [":echo workspace"]
    );
}

#[test]
fn workspace_keybinding_can_use_a_global_custom_command() {
    let global = "[commands]\n':show-message' = ':echo global'".to_owned();
    let local = "[keys.normal]\nG = ':show-message'".to_owned();
    Config::load(Ok(&global), Ok(local)).unwrap();
}

#[test]
fn undefined_typable_keybindings_remain_configuration_errors() {
    for binding in [
        "':missing-command'",
        "[':missing-command']",
        "{ label = 'Missing', command = ':missing-command' }",
        "':^custom'",
        "':'",
    ] {
        let source =
            format!("[commands]\n':custom' = ':echo custom'\n[keys.normal.space]\nx = {binding}");
        assert!(Config::load_test_result(&source).is_err(), "{binding}");
    }
}

#[test]
fn sidebar_specific_bindings_override_inherited_workspace_bindings() {
    use crate::keymap::component::{PickerAction as P, PickerItemAction as I, SidebarAction as S};
    use ui_core::keymap::{KeymapState, Lookup};

    let global = r#"
        [keys.sidebar]
        F2 = "create_path"
        F5 = "resize"
        [keys.sidebar-filter]
        F3 = "focus_editor"
    "#
    .to_owned();
    let local = r#"
        [keys.file-explorer]
        F2 = "delete_path"
        F3 = "move_path"
        F4 = "yank_path"
    "#
    .to_owned();
    let config = Config::load(Ok(&global), Ok(local)).unwrap();
    let maps = config.component_keys;
    let mut state = KeymapState::default();
    assert_eq!(
        state.lookup(&maps.sidebar, "F2".parse().unwrap()),
        Lookup::Actions(&[S::Picker(P::Item(I::CreatePath))])
    );
    assert_eq!(
        state.lookup(&maps.sidebar, "F5".parse().unwrap()),
        Lookup::Actions(&[S::Resize])
    );
    assert_eq!(
        state.lookup(&maps.sidebar_filter, "F3".parse().unwrap()),
        Lookup::Actions(&[S::FocusEditor])
    );
    for keys in [&maps.sidebar, &maps.sidebar_filter] {
        assert_eq!(
            state.lookup(keys, "F4".parse().unwrap()),
            Lookup::Actions(&[S::Picker(P::Item(I::YankPath))])
        );
    }
    // The filter releases Ctrl-w to the prompt, while navigation starts a prefix.
    assert_eq!(
        state.lookup(&maps.sidebar_filter, "C-w".parse().unwrap()),
        Lookup::Unbound
    );
    assert_eq!(
        state.lookup(&maps.sidebar, "C-w".parse().unwrap()),
        Lookup::Pending
    );
    assert_eq!(
        state.lookup(&maps.sidebar, "r".parse().unwrap()),
        Lookup::Actions(&[S::Resize])
    );
}

#[test]
fn separators_are_runtime_strings() {
    let settings = serde_json::json!(Config::default().editor_settings());
    for (bar, separator) in [
        ("breadcrumb", " > "),
        ("bufferline", ""),
        ("statusline", "│"),
    ] {
        let key = format!("/{bar}/separator");
        assert_eq!(
            settings.pointer(&key).and_then(serde_json::Value::as_str),
            Some(separator)
        );
    }

    let config = Config::load_test(
        r#"
        [editor.breadcrumb]
        separator = ""
        [editor.bufferline]
        separator = " 界· "
        "#,
    );
    assert_eq!(config.editor.breadcrumb.separator, "");
    assert_eq!(config.editor.bufferline.separator, " 界· ");
}
#[test]
fn workspace_config_cannot_authorize_plaintext_recovery_drafts() {
    let user = "[editor.files]\nrecover-unsaved = false\n".to_owned();
    let project = "[editor.files]\nrecover-unsaved = true\n".to_owned();
    let config = Config::load(Ok(&user), Ok(project)).unwrap();
    assert_eq!(config.editor.files.recover_unsaved, Some(false));
}
