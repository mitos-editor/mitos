use super::*;
use stdx::rope::RopeExt as _;
use term::application::StartupPlugins;

use ::diagnostics::Severity;
use editor_config::{CustomCommand, CustomCommands};

fn install_text_tools(root: &std::path::Path, id: &str) -> anyhow::Result<()> {
    install_plugin(
        root,
        id,
        include_bytes!("../../../plugins/tests/fixtures/text-tools.wasm"),
    )
}

fn install_plugin(root: &std::path::Path, id: &str, component: &[u8]) -> anyhow::Result<()> {
    let staging = tempfile::tempdir()?;
    let package = staging.path().join(id);
    std::fs::create_dir(&package)?;
    std::fs::write(package.join("plugin.toml"), "manifest-version = 1")?;
    std::fs::write(package.join("plugin.wasm"), component)?;
    let archive = staging.path().join("plugin.tar.gz");
    plugins::build_archive(&package, &archive)?;
    plugins::install_archive(&archive, root)?;
    Ok(())
}

async fn load_plugins(
    app: &mut term::application::TestApplication,
    root: &std::path::Path,
) -> anyhow::Result<()> {
    let discovered = plugins::discover(root)?;
    assert!(discovered.errors.is_empty());
    app.editor.load_startup_plugins(discovered.components)?;
    run_event_loop_until_idle(app).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_revoking_trust_cancels_only_affected_invocations() -> anyhow::Result<()> {
    use view::features::workspace_trust::{apply_decision, TrustDecision};

    let Some(root) = isolation::workspace(
        "test::command_line::wasm_revoking_trust_cancels_only_affected_invocations",
    )?
    else {
        return Ok(());
    };
    let other = root.join("other");
    std::fs::create_dir(&other)?;
    let packages = root.join("packages");
    install_text_tools(&packages, "demo")?;
    let mut app = AppBuilder::new().with_input_text("#[a|]#bc\n").build()?;
    app.editor
        .workspace_trust
        .set_config(workspace::trust::Config::default());
    load_plugins(&mut app, &packages).await?;
    let (_, doc) = view::current_ref!(app.editor);
    let workspace = doc.workspace_root().to_path_buf();
    apply_decision(&mut app.editor, &workspace, TrustDecision::Trust)?;
    apply_decision(&mut app.editor, &other, TrustDecision::Trust)?;

    let task = app
        .editor
        .prepare_plugin_command("demo.wrap".into(), vec![])?;
    apply_decision(&mut app.editor, &other, TrustDecision::Exclude)?;
    assert!(app
        .editor
        .finish_plugin_command(task.run().await)?
        .is_some());

    let task = app
        .editor
        .prepare_plugin_command("demo.wrap".into(), vec![])?;
    let completed = task.run().await;
    apply_decision(&mut app.editor, &workspace, TrustDecision::Exclude)?;
    assert!(app.editor.finish_plugin_command(completed)?.is_none());
    let (_, doc) = view::current_ref!(app.editor);
    assert_eq!(doc.text(), "[a]bc\n");
    Ok(())
}

async fn wait_for_plugin_text(
    app: &mut term::application::TestApplication,
    text: &str,
) -> anyhow::Result<()> {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            run_event_loop_until_idle(app).await;
            if screen(app).contains(text) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|_| anyhow::anyhow!("expected {text}: {}", screen(app)))?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_applications_ignore_installed_plugins_by_default() -> anyhow::Result<()> {
    let Some(_) = isolation::workspace(
        "test::command_line::test_applications_ignore_installed_plugins_by_default",
    )?
    else {
        return Ok(());
    };
    install_text_tools(&loader::config_dir().join("plugins"), "demo")?;
    let mut app = AppBuilder::new().build()?;
    run_event_loop_until_idle(&mut app).await;
    assert!(!app.editor.plugin_commands().contains_key("demo.wrap"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn installed_plugin_picker_handles_empty_and_asset_only_installs() -> anyhow::Result<()> {
    let Some(_) = isolation::workspace(
        "test::command_line::installed_plugin_picker_handles_empty_and_asset_only_installs",
    )?
    else {
        return Ok(());
    };
    let mut app = AppBuilder::new().build()?;
    keys(&mut app, ":plugins<ret>").await?;
    assert_eq!(
        app.editor.get_status().unwrap().0.as_ref(),
        "No plugins installed"
    );

    let colors = loader::config_dir().join("plugins/colors");
    std::fs::create_dir_all(colors.join("themes"))?;
    std::fs::write(
        colors.join("plugin.toml"),
        "manifest-version = 1\n[contributes]\nthemes = true",
    )?;
    keys(&mut app, ":plugins<ret>").await?;
    assert!(screen(&app).contains("Assets only"));
    keys(&mut app, "<esc>").await?;

    std::fs::write(colors.join("plugin.toml"), "manifest-version = 99")?;
    keys(&mut app, ":plugins<ret>").await?;
    assert!(screen(&app).contains("unsupported plugin manifest"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn installed_plugin_picker_inspects_and_reloads_one_package() -> anyhow::Result<()> {
    use std::fs;

    let Some(root) = isolation::workspace(
        "test::command_line::installed_plugin_picker_inspects_and_reloads_one_package",
    )?
    else {
        return Ok(());
    };
    let directory = loader::config_dir().join("plugins");
    let source = root.join("demo");
    fs::create_dir(&source)?;
    fs::write(source.join("plugin.toml"), "manifest-version = 1")?;
    let component = include_bytes!("../../../plugins/tests/fixtures/text-tools.wasm");
    fs::write(source.join("plugin.wasm"), component)?;
    let archive = root.join("demo.tar.gz");
    plugins::build_archive(&source, &archive)?;
    plugins::install_release(
        fs::File::open(archive)?,
        &directory,
        "demo",
        plugins::Release {
            repository: "owner/demo.ms".into(),
            tag: "v1.2.3".into(),
        },
        plugins::InstallMode::Missing,
    )?;
    install_plugin(
        &directory,
        "lang",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let broken = directory.join("broken");
    fs::create_dir(&broken)?;
    fs::write(broken.join("plugin.toml"), "manifest-version = 1")?;
    fs::write(broken.join("plugin.wasm"), "bad component")?;

    let mut app = AppBuilder::new()
        .with_startup_plugins(StartupPlugins::discover())
        .build()?;
    run_event_loop_until_idle(&mut app).await;
    keys(&mut app, ":plugins<ret>").await?;
    keys(&mut app, "lang").await?;
    assert!(screen(&app).contains("Hover (markdown)"));
    keys(&mut app, "<esc>:plugins<ret>").await?;
    keys(&mut app, "broken").await?;
    assert!(screen(&app).contains("Load error"));
    keys(&mut app, "<esc>:plugins<ret>").await?;
    keys(&mut app, "demo").await?;
    let preview = screen(&app);
    for text in [
        "owner/demo.ms",
        "v1.2.3",
        ":demo.wrap",
        "Hook demo.check-json",
    ] {
        assert!(preview.contains(text), "missing {text}");
    }

    // Keep the live commands if the replacement fails, then clear the error on retry.
    let path = directory.join("demo/plugin.wasm");
    fs::write(&path, "bad replacement")?;
    keys(&mut app, "<ret>").await?;
    assert!(app.editor.plugin_commands().contains_key("demo.wrap"));
    keys(&mut app, ":plugins<ret>").await?;
    keys(&mut app, "demo").await?;
    assert!(screen(&app).contains("Load error"));
    fs::write(path, component)?;
    keys(&mut app, "<ret>").await?;
    assert!(app.editor.plugin_details("demo").load_error.is_none());
    assert!(app.editor.plugin_details("broken").load_error.is_some());
    assert!(app.editor.plugin_commands().contains_key("demo.wrap"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_picker_searches_and_accepts_a_provider_result() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_text_tools(root.path(), "demo")?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;

    keys(&mut app, ":demo.browse flag<ret>").await?;
    wait_for_plugin_text(&mut app, "Initial row").await?;
    assert!(screen(&app).contains("Plugin picker"));
    keys(&mut app, "very-specific-query").await?;
    wait_for_plugin_text(&mut app, "Remote match").await?;
    assert!(screen(&app).contains("flag"));
    assert!(!screen(&app).contains("Initial row"));
    keys(&mut app, "<ret>").await?;
    wait_for_plugin_text(&mut app, "Picked very-specific-query:row").await?;
    assert!(!screen(&app).contains("Plugin picker"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_arguments_use_command_help_completion_and_keybinding_context() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_text_tools(root.path(), "demo")?;
    let source = "[keys.normal]\nF2 = ':demo.options file --verbose'\n".to_owned();
    let mut config = test_config();
    config.keys = Config::load(Ok(&source), Err(term::config::ConfigLoadError::default()))
        .unwrap()
        .keys;
    let mut app = AppBuilder::new().with_config(config).build()?;
    load_plugins(&mut app, root.path()).await?;
    keys(&mut app, ":demo.options --ver<tab>").await?;
    let prompt = screen(&app);
    assert!(prompt.contains(":demo.options --verbose"), "{prompt}");
    assert!(prompt.contains("<file> [--verbose]"), "{prompt}");
    keys(&mut app, " 'a b'<ret>").await?;
    assert_eq!(
        app.editor.get_status().unwrap().0.as_ref(),
        "a b true None None"
    );
    keys(&mut app, ":demo.options -- --verbose<ret>").await?;
    assert_eq!(
        app.editor.get_status().unwrap().0.as_ref(),
        "--verbose false None None"
    );
    keys(&mut app, ":demo.options file --verbose --verbose<ret>").await?;
    assert!(app
        .editor
        .get_status()
        .unwrap()
        .0
        .contains("specified more than once"));
    keys(&mut app, ":demo.options<ret>").await?;
    assert!(app
        .editor
        .get_status()
        .unwrap()
        .0
        .contains("expected exactly 1 argument"));
    keys(&mut app, "\"a3<F2>").await?;
    assert_eq!(
        app.editor.get_status().unwrap().0.as_ref(),
        "file true Some(3) Some('a')"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_runnable_requires_a_matching_tag_at_the_cursor() -> anyhow::Result<()> {
    use std::fs;

    let root = tempfile::tempdir()?;
    install_text_tools(root.path(), "tools")?;
    let file = root.path().join("sample_test.go");
    fs::write(&file, "package sample\n\nfunc TestOne() {\n    work()\n}\n")?;
    let mut app = AppBuilder::new()
        .with_file(file, Some(editor_core::Position::new(3, 5)))
        .build()?;
    load_plugins(&mut app, root.path()).await?;

    let task = app
        .editor
        .prepare_plugin_command("tools.run".into(), vec!["inspect".into()])?;
    app.editor.finish_plugin_command(task.run().await)?;
    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "TestOne");
    keys(&mut app, ":tools.nodes<ret>").await?;
    let path = app.editor.get_status().unwrap().0.as_ref();
    assert!(
        path.starts_with("identifier/") && path.contains("function_declaration"),
        "{path}"
    );
    keys(&mut app, "gg").await?;
    let task = app
        .editor
        .prepare_plugin_command("tools.run".into(), vec!["inspect".into()])?;
    let error = app
        .editor
        .finish_plugin_command(task.run().await)
        .err()
        .expect("cursor outside a runnable should fail");
    assert!(error.to_string().contains("no matching runnable"));

    keys(&mut app, ":lang text<ret>").await?;
    keys(&mut app, ":tools.nodes<ret>").await?;
    assert_eq!(
        app.editor.get_status().unwrap().0.as_ref(),
        "No syntax tree"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn deferred_commands_resume_named_and_bound_sequences_only_on_success() -> anyhow::Result<()>
{
    let root = tempfile::tempdir()?;
    install_text_tools(root.path(), "demo")?;
    let source = r#"
[commands]
":wrap-right" = [":demo.wrap", "move_char_right", ":echo finished"]
[keys.normal]
F2 = [":demo.wrap", "move_char_right", ":echo finished"]
F3 = ":wrap-right"
F4 = [":demo.invalid", "move_char_right", ":echo finished"]
"#
    .to_owned();
    for key in ["<F2>", "<F3>", "<F4>"] {
        let loaded =
            Config::load(Ok(&source), Err(term::config::ConfigLoadError::default())).unwrap();
        let mut config = test_config();
        config.keys = loaded.keys;
        config.editor.commands = loaded.editor.commands;
        let mut app = AppBuilder::new()
            .with_config(config)
            .with_input_text("#[a|]#bc\n")
            .build()?;
        load_plugins(&mut app, root.path()).await?;
        app.editor.commit_changes();
        keys(&mut app, key).await?;
        let (view, doc) = view::current_ref!(app.editor);
        let status = app.editor.get_status().unwrap().0.as_ref();
        if key == "<F4>" {
            assert_eq!(doc.text(), "abc\n");
            assert_eq!(doc.selection(view.id).primary().from(), 0);
            assert!(status.contains("invalid command"), "{status}");
        } else {
            assert_eq!(doc.text(), "[a]bc\n", "{key}");
            assert_eq!(status, "finished", "{key}");
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_commands_complete_map_edit_undo_and_reload() -> anyhow::Result<()> {
    use std::fs;

    let Some(root) = isolation::workspace(
        "test::command_line::wasm_commands_complete_map_edit_undo_and_reload",
    )?
    else {
        return Ok(());
    };
    let plugin_dir = loader::config_dir().join("plugins");
    install_text_tools(&plugin_dir, "text-tools")?;
    let package = plugin_dir.join("text-tools");
    let manifest = fs::read_to_string(package.join("plugin.toml"))?;
    install_text_tools(&root.join("workspace/.mitos/plugins"), "workspace-only")?;

    let source = r#"[keys.normal."+"]
        w = ":text-tools.wrap 'x y'"
    "#
    .to_owned();
    let mut config = test_config();
    config.keys = Config::load(Ok(&source), Err(term::config::ConfigLoadError::default()))
        .unwrap()
        .keys;
    let mut app = AppBuilder::new()
        .with_startup_plugins(StartupPlugins::discover())
        .with_config(config)
        .with_input_text("#[界|]# #(|a)#\n")
        .build()?;
    app.editor.commit_changes();
    assert!(!app.editor.plugin_commands().contains_key("text-tools.wrap"));
    assert!(app.editor.plugin_work_pending());
    run_event_loop_until_idle(&mut app).await;
    assert!(app.editor.plugin_commands().contains_key("text-tools.wrap"));
    assert!(!app
        .editor
        .plugin_commands()
        .contains_key("workspace-only.wrap"));

    let document = |app: &term::application::TestApplication| {
        view::current_ref!(app.editor).1.text().to_string()
    };
    test_key_sequences(
        &mut app,
        vec![
            (
                Some(":text-tools.w<tab>"),
                Some(&|app| {
                    assert!(screen(app).contains("Wrap each selection in delimiters."));
                }),
            ),
            (
                Some("<ret>"),
                Some(&|app| {
                    assert_eq!(document(app), "[界] [a]\n");
                    assert_eq!(
                        app.editor.get_status().unwrap().0.as_ref(),
                        "Wrapped 2 selections"
                    );
                }),
            ),
            (Some("u"), Some(&|app| assert_eq!(document(app), "界 a\n"))),
            (
                Some("+w"),
                Some(&|app| assert_eq!(document(app), "x y界] x ya]\n")),
            ),
            (
                Some(":text-tools.invalid<ret>"),
                Some(&|app| {
                    assert_eq!(document(app), "x y界] x ya]\n");
                    assert!(app
                        .editor
                        .get_status()
                        .unwrap()
                        .0
                        .contains("invalid command"));
                    fs::write(package.join("plugin.toml"), "invalid").unwrap();
                }),
            ),
            (
                Some(":plugin-reload<ret>"),
                Some(&|app| {
                    assert_eq!(*app.editor.get_status().unwrap().1, Severity::Error);
                    fs::write(package.join("plugin.toml"), &manifest).unwrap();
                }),
            ),
            (
                Some("u<space>?text-tools.wrap<ret>"),
                Some(&|app| {
                    assert_eq!(document(app), "[界] [a]\n");
                    assert_eq!(
                        app.editor.get_status().unwrap().0.as_ref(),
                        "Wrapped 2 selections"
                    );
                }),
            ),
            (
                Some("u:plugin-reload<ret>:text-tools.wrap<ret>"),
                Some(&|app| {
                    assert_eq!(document(app), "[界] [a]\n");
                    assert_eq!(
                        app.editor.get_status().unwrap().0.as_ref(),
                        "Wrapped 2 selections"
                    );
                    // Remove the plugin just before the next reload. The queued command
                    // must resolve against the new registrations.
                    fs::rename(&package, root.join("removed")).unwrap();
                }),
            ),
            (
                Some("u:plugin-reload<ret>:text-tools.wrap<ret>"),
                Some(&|app| {
                    assert_eq!(document(app), "界 a\n");
                    assert!(!app.editor.plugin_commands().contains_key("text-tools.wrap"));
                    assert!(app
                        .editor
                        .get_status()
                        .unwrap()
                        .0
                        .contains("no such command"));
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn labeled_keybindings_execute_typable_commands_macros_and_sequences() -> anyhow::Result<()> {
    let source = r#"
        [keys.normal."+"]
        label = "Tools"
        e = { label = "Show message", command = ":echo typable" }
        m = { label = "Insert Unicode", command = "@i界<esc>" }
        s = { label = "Replace selection", command = ["select_all", ":echo sequence", "delete_selection"] }
    "#.to_owned();
    let mut config = test_config();
    config.keys = Config::load(Ok(&source), Err(term::config::ConfigLoadError::default()))
        .unwrap()
        .keys;
    let mut app = AppBuilder::new().with_config(config).build()?;
    test_key_sequences(
        &mut app,
        vec![
            (
                Some("+e"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "typable");
                }),
            ),
            (
                Some("+m"),
                Some(&|app| {
                    let (_, doc) = view::current_ref!(app.editor);
                    assert_eq!(
                        doc.text().to_string(),
                        format!("界{}", editor_core::NATIVE_LINE_ENDING.as_str())
                    );
                    assert_eq!(app.editor.mode(), view::document::Mode::Normal);
                }),
            ),
            (
                Some("+s"),
                Some(&|app| {
                    let (_, doc) = view::current_ref!(app.editor);
                    assert_eq!(doc.text().to_string(), "");
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "sequence");
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_options_remain_available_through_commands() -> anyhow::Result<()> {
    let mut config = test_config();
    config.terminal.true_color = true;
    config.editor.commands = CustomCommands::new(vec![CustomCommand {
        commands: vec![":echo retained".into()],
        ..CustomCommand::default()
    }
    .named(":check-custom".into())]);
    let mut app = AppBuilder::new().with_config(config).build()?;

    for name in [
        "terminal.true-color",
        "terminal.undercurl",
        "terminal.keyboard.kitty-protocol",
    ] {
        assert!(
            completions(term::ui::completers::setting(&app.editor, name))
                .iter()
                .any(|(_, span)| span.content == name)
        );
    }

    // An editor-only update must preserve frontend state and custom commands.
    let mut editor_config = (*app.editor.config()).clone();
    editor_config.scroll.padding = 11;
    app.apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(
        editor_config,
    )));

    test_key_sequences(
        &mut app,
        vec![
            (
                Some(":get true-color<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "true");
                    assert_eq!(app.editor.config().scroll.padding, 11);
                }),
            ),
            (Some(":set true-color false<ret>"), None),
            (
                Some(":get true-color<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "false");
                }),
            ),
            (Some(":toggle undercurl<ret>"), None),
            (
                Some(":get undercurl<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "true");
                }),
            ),
            (Some(":set kitty-keyboard-protocol disabled<ret>"), None),
            (
                Some(":get kitty-keyboard-protocol<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "\"disabled\"");
                }),
            ),
            (
                Some(":toggle kitty-keyboard-protocol disabled enabled<ret>"),
                None,
            ),
            (
                Some(":get kitty-keyboard-protocol<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "\"enabled\"");
                }),
            ),
            (Some(":set scrolloff 9<ret>"), None),
            (
                Some(":get scrolloff<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "9");
                }),
            ),
            (
                Some(":check-custom<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "retained");
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn history_completion() -> anyhow::Result<()> {
    let mut config = test_config();
    config.terminal.true_color = true;
    test_key_sequence(
        &mut AppBuilder::new().with_config(config).build()?,
        Some(":asdf<ret>:theme d<C-n><tab>"),
        Some(&|app| {
            assert!(!app.editor.is_err(), "{:?}", app.editor.get_status());
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn prompt_reset_anchor() -> anyhow::Result<()> {
    test_key_sequence(
        &mut AppBuilder::new().build()?,
        Some(":string wider than the terminal window causing the anchor location to be non zero which would panic when the line is deleted<C-u>"),
        Some(&|app| {
            assert!(!app.editor.is_err());
        }),
        false,
    )
    .await?;

    Ok(())
}

async fn test_statusline(
    line: &str,
    expected_status: &str,
    expected_severity: Severity,
) -> anyhow::Result<()> {
    test_key_sequence(
        &mut AppBuilder::new().build()?,
        Some(&format!("{line}<ret>")),
        Some(&|app| {
            let (status, &severity) = app.editor.get_status().unwrap();
            assert_eq!(
                severity, expected_severity,
                "'{line}' printed {severity:?}: {status}"
            );
            assert_eq!(status.as_ref(), expected_status);
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn variable_expansion() -> anyhow::Result<()> {
    test_statusline(r#":echo %{cursor_line}"#, "1", Severity::Info).await?;
    // Double quotes can be used with expansions:
    test_statusline(
        r#":echo "line%{cursor_line}line""#,
        "line1line",
        Severity::Info,
    )
    .await?;
    // Within double quotes you can escape the percent token for an expansion by doubling it.
    test_statusline(
        r#":echo "%%{cursor_line}""#,
        "%{cursor_line}",
        Severity::Info,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn unicode_expansion() -> anyhow::Result<()> {
    test_statusline(r#":echo %u{20}"#, " ", Severity::Info).await?;
    test_statusline(r#":echo %u{0020}"#, " ", Severity::Info).await?;
    test_statusline(r#":echo %u{25CF}"#, "●", Severity::Info).await?;
    // Not a valid Unicode codepoint:
    test_statusline(
        r#":echo %u{deadbeef}"#,
        "'echo': could not interpret 'deadbeef' as a Unicode character code",
        Severity::Error,
    )
    .await?;

    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn shell_expansion() -> anyhow::Result<()> {
    test_statusline(
        r#":echo %sh{echo "hello world"}"#,
        "hello world",
        Severity::Info,
    )
    .await?;

    // Shell expansion is recursive.
    test_statusline(":echo %sh{echo '%{cursor_line}'}", "1", Severity::Info).await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn register_expansion() -> anyhow::Result<()> {
    test_statusline(
        r#":set-register a hello world<ret>:echo %reg{a}"#,
        "hello world",
        Severity::Info,
    )
    .await?;
    test_statusline(r#":echo %reg{a}"#, "", Severity::Info).await?;
    test_statusline(
        r#":echo %reg{abc}"#,
        "'echo': Invalid register `abc`: should only be a single character",
        Severity::Error,
    )
    .await?;

    // Register expansion evaluation is *not* recursive.
    test_statusline(
        r#":set-register a b<ret>:set-register b hello<ret>:echo %reg{%reg{a}}"#,
        "'echo': Invalid register `%reg{a}`: should only be a single character",
        Severity::Error,
    )
    .await?;
    test_statusline(
        r#":set-register a hello<ret>:set-register b %%reg{a}<ret>:echo %reg{b}"#,
        "%reg{a}",
        Severity::Info,
    )
    .await?;

    // However, you can copy the contents of one register into another with this expansion if you
    // want to.
    test_statusline(
        r#":set-register a hello<ret>:set-register b %reg{a}<ret>:echo %reg{b}"#,
        "hello",
        Severity::Info,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn percent_escaping() -> anyhow::Result<()> {
    test_statusline(
        r#":sh echo hello 10%"#,
        "'run-shell-command': '%' was not properly escaped. Please use '%%'",
        Severity::Error,
    )
    .await?;
    Ok(())
}

fn config_with_custom_command(name: &str, commands: &[&str]) -> Config {
    let mut config = test_config();
    config.editor.commands = CustomCommands::new(vec![CustomCommand {
        name: name.to_owned(),
        commands: commands
            .iter()
            .map(|command| (*command).to_owned())
            .collect(),
        ..CustomCommand::default()
    }]);
    config
}

#[tokio::test(flavor = "multi_thread")]
async fn custom_command_expands_positional_arguments() -> anyhow::Result<()> {
    let config = config_with_custom_command("say", &[":echo %arg{1} %arg{0}"]);
    test_key_sequence(
        &mut AppBuilder::new().with_config(config).build()?,
        Some(":say first second<ret>"),
        Some(&|app| {
            let (status, severity) = app.editor.get_status().unwrap();
            assert_eq!(status.as_ref(), "second first");
            assert_eq!(*severity, Severity::Info);
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn escaped_custom_command_calls_the_builtin() -> anyhow::Result<()> {
    let config = config_with_custom_command("echo", &[":echo custom"]);
    let mut app = AppBuilder::new().with_config(config).build()?;

    test_key_sequences(
        &mut app,
        vec![
            (
                Some(":echo ignored<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "custom");
                }),
            ),
            (
                Some(":^echo builtin<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "builtin");
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn custom_macro_runs_after_the_prompt_closes() -> anyhow::Result<()> {
    let config = config_with_custom_command("insert-greeting", &["@ihello<esc>"]);
    test_key_sequence(
        &mut AppBuilder::new().with_config(config).build()?,
        Some(":insert-greeting<ret>"),
        Some(&|app| {
            assert_eq!(
                view::doc!(app.editor).text().to_string(),
                format!("hello{}", editor_core::NATIVE_LINE_ENDING.as_str())
            );
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn feature_commands_use_canonical_paths_and_accept_legacy_aliases() -> anyhow::Result<()> {
    let mut app = AppBuilder::new().build()?;
    let names = completions(term::ui::completers::setting(
        &app.editor,
        "lsp.inlay-hints",
    ));
    assert!(names
        .iter()
        .any(|(_, span)| span.content == "lsp.inlay-hints.enable"));
    assert!(!names
        .iter()
        .any(|(_, span)| span.content == "lsp.display-inlay-hints"));
    test_key_sequences(
        &mut app,
        vec![
            (Some(":set completion.trigger-delay 100<ret>"), None),
            (Some(":toggle lsp.display-inlay-hints<ret>"), None),
            (
                Some(":get lsp.inlay-hints.enable<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "true");
                    let config = app.editor.config();
                    assert!(config.lsp.inlay_hints.enable);
                    assert_eq!(config.completion.trigger_delay.as_millis(), 100);
                    assert!(config.lsp.messages.enable);
                }),
            ),
            (Some(":toggle lsp.inlay-hints.enable<ret>"), None),
            (
                Some(":get lsp.display-inlay-hints<ret>"),
                Some(&|app| assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "false")),
            ),
        ],
        false,
    )
    .await
}

fn goto_preview_app() -> anyhow::Result<term::application::TestApplication> {
    let mut app = AppBuilder::new()
        .with_input_text("o#[|n]#e\ntwo\nthree\nfour\n")
        .build()?;
    let (view, doc) = view::current!(app.editor);
    doc.set_selection(view.id, Selection::single(1, 2));
    doc.commit_changes();
    view.sync_changes(doc);
    Ok(app)
}

async fn goto_keys(
    app: &mut term::application::TestApplication,
    input: &str,
) -> anyhow::Result<()> {
    for key in ui_core::input::parse_macro(input)? {
        #[cfg(not(windows))]
        let event = termina::event::Event::Key(tui::backend::native::adapt(key));
        #[cfg(windows)]
        let event = crossterm::event::Event::Key(tui::backend::native::adapt(key));
        app.handle_terminal_events(event).await;
    }
    Ok(())
}

fn assert_goto_cursor(app: &term::application::TestApplication, position: usize) {
    let (view, doc) = view::current_ref!(app.editor);
    assert_eq!(
        doc.selection(view.id),
        &Selection::single(position, (position + 1).min(doc.text().len_chars())),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_preview_cancellation_restores_its_original_selection() -> anyhow::Result<()> {
    for keys in [
        ":goto 3<esc>",
        ":3<esc>",
        ":goto 3<backspace>4<esc>",
        ":goto 3x<esc>",
        ":3<C-u>echo changed<ret>",
    ] {
        let mut app = goto_preview_app()?;
        goto_keys(&mut app, keys).await?;
        assert_goto_cursor(&app, 1);
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_confirmation_records_the_selection_before_previewing() -> anyhow::Result<()> {
    let mut app = goto_preview_app()?;
    goto_keys(&mut app, ":goto 3<ret>").await?;
    let (_, doc) = view::current_ref!(app.editor);
    assert_goto_cursor(&app, doc.text().line_to_char_idx(2));
    goto_keys(&mut app, "<C-o>").await?;
    assert_goto_cursor(&app, 1);
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_keybinding_records_a_jump_without_a_prompt() -> anyhow::Result<()> {
    let mut config = test_config();
    let source = r#"[keys.normal]
        "+" = ":goto 3"
    "#
    .to_owned();
    config.keys = Config::load(Ok(&source), Err(term::config::ConfigLoadError::default()))
        .unwrap()
        .keys;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_input_text("o#[|n]#e\ntwo\nthree\nfour\n")
        .build()?;
    let (view, doc) = view::current!(app.editor);
    doc.set_selection(view.id, Selection::single(1, 2));
    doc.commit_changes();
    view.sync_changes(doc);
    goto_keys(&mut app, "+<C-o>").await?;
    assert_goto_cursor(&app, 1);
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_preview_cannot_follow_a_rebound_view() -> anyhow::Result<()> {
    for ending in [
        "4<esc>",
        "4<ret>",
        "4x<backspace><ret>",
        "4<C-u>goto 2<ret>",
        "<backspace>2<ret>",
    ] {
        let mut app = goto_preview_app()?;
        goto_keys(&mut app, ":goto 3").await?;
        app.editor.new_file(view::editor::Action::Replace);
        let (view, doc) = view::current!(app.editor);
        let transaction = editor_core::Transaction::change(
            doc.text(),
            std::iter::once((0, 0, Some("alpha\nbeta\ngamma\ndelta\n".into()))),
        );
        view::editing::apply(doc, &transaction, view.id).unwrap();
        doc.set_selection(view.id, Selection::single(1, 2));
        let jumps = view.jumps.iter().count();
        goto_keys(&mut app, ending).await?;
        assert_goto_cursor(&app, 1);
        assert_eq!(view::view!(app.editor).jumps.iter().count(), jumps);
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_preview_cannot_resume_after_switching_away_and_back() -> anyhow::Result<()> {
    for ending in ["4<esc>", "4<ret>"] {
        let mut app = goto_preview_app()?;
        let original = view::view!(app.editor).document_id();
        goto_keys(&mut app, ":goto 3").await?;
        app.editor.new_file(view::editor::Action::Replace);
        app.editor.switch(original, view::editor::Action::Replace);
        let (view, doc) = view::current!(app.editor);
        doc.set_selection(view.id, Selection::single(2, 3));
        let jumps = view.jumps.iter().count();
        goto_keys(&mut app, ending).await?;
        assert_goto_cursor(&app, 2);
        assert_eq!(view::view!(app.editor).jumps.iter().count(), jumps);
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_preview_cancellation_restores_only_its_original_split() -> anyhow::Result<()> {
    for ending in [
        "<esc>",
        "4<esc>",
        "4<ret>",
        "<backspace>2<ret>",
        "<C-u>goto 2<ret>",
    ] {
        let mut app = goto_preview_app()?;
        app.editor.switch(
            view::view!(app.editor).document_id(),
            view::editor::Action::HorizontalSplit,
        );
        let (view, doc) = view::current!(app.editor);
        doc.set_selection(view.id, Selection::single(1, 2));
        let original_view = view.id;
        let other_view = app
            .editor
            .tree
            .views()
            .find(|(view, _)| view.id != original_view)
            .unwrap()
            .0
            .id;
        goto_keys(&mut app, ":goto 3").await?;
        app.editor.focus(other_view);
        let (view, doc) = view::current!(app.editor);
        doc.set_selection(view.id, Selection::single(2, 3));
        goto_keys(&mut app, ending).await?;
        assert_goto_cursor(&app, 2);
        let doc = app
            .editor
            .document(view::view!(app.editor).document_id())
            .unwrap();
        assert_eq!(doc.selection(original_view), &Selection::single(1, 2));
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_preview_ignores_a_closed_origin_split() -> anyhow::Result<()> {
    let mut app = goto_preview_app()?;
    app.editor.switch(
        view::view!(app.editor).document_id(),
        view::editor::Action::HorizontalSplit,
    );
    goto_keys(&mut app, ":goto 3").await?;
    app.editor.close(app.editor.tree.focus());
    let (view, doc) = view::current!(app.editor);
    doc.set_selection(view.id, Selection::single(2, 3));
    goto_keys(&mut app, "4<ret>").await?;
    assert_goto_cursor(&app, 2);
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_preview_rejects_a_selection_snapshot_after_text_changes() -> anyhow::Result<()> {
    for ending in ["<esc>", "4<ret>"] {
        let mut app = goto_preview_app()?;
        goto_keys(&mut app, ":goto 3").await?;
        let (view, doc) = view::current!(app.editor);
        let transaction = editor_core::Transaction::change(
            doc.text(),
            std::iter::once((0, doc.text().len_chars(), None)),
        );
        view::editing::apply(doc, &transaction, view.id).unwrap();
        goto_keys(&mut app, ending).await?;
        assert_goto_cursor(&app, 0);
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_preview_rolls_back_when_the_argument_becomes_invalid() -> anyhow::Result<()> {
    let mut app = goto_preview_app()?;
    goto_keys(&mut app, ":goto 3x").await?;
    assert_goto_cursor(&app, 1);
    goto_keys(&mut app, "<esc>").await?;
    assert!(app.close().await.is_empty());
    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn custom_commands_resume_in_order_after_shell_expansion() -> anyhow::Result<()> {
    let config = config_with_custom_command(
        "capture",
        &[":set-register a %sh{printf first}", ":echo %reg{a}"],
    );
    test_key_sequence(
        &mut AppBuilder::new().with_config(config).build()?,
        Some(":capture<ret>"),
        Some(&|app| {
            assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "first");
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn file_open_resumes_custom_commands_before_deferred_input() -> anyhow::Result<()> {
    let file = helpers::temp_file_with_contents("first\nsecond\n")?;
    let config = config_with_custom_command("open-line", &[":open %arg{0}", ":goto 2", "@iX<esc>"]);
    let mut app = AppBuilder::new().with_config(config).build()?;
    // Escape would cancel an open that is still pending.
    let input = format!(":open-line \"{}\"<ret>iY", file.path().display());
    test_key_sequence(
        &mut app,
        Some(&input),
        Some(&|app| {
            let (_, doc) = view::current_ref!(app.editor);
            assert_eq!(doc.text().to_string(), "first\nXYsecond\n");
        }),
        false,
    )
    .await
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn shell_expansions_allow_cancellation_and_new_submissions() -> anyhow::Result<()> {
    let mut app = AppBuilder::new().build()?;
    test_key_sequences(
        &mut app,
        vec![
            (
                Some(":echo %sh{sleep 30; echo late}<ret><C-c>"),
                Some(&|app| {
                    assert_eq!(
                        app.editor.get_status().unwrap().0.as_ref(),
                        "Command cancelled"
                    );
                }),
            ),
            (
                Some(":echo %sh{sleep 30; echo late}<ret>:echo current<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "current");
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn interactive_shell_expansions_require_a_real_terminal() -> anyhow::Result<()> {
    test_statusline(
        ":echo %sh_interactive{echo hello}",
        "'echo': interactive shell expansion requires a real terminal",
        Severity::Error,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn popup_border_commands_set_get_and_restore_inheritance() -> anyhow::Result<()> {
    use editor_config::BorderStyle;
    use term::ui::PopupBorder;

    let mut app = AppBuilder::new().build()?;
    for name in [
        "lsp.hover",
        "completion",
        "lsp.signature-help",
        "lsp.code-actions",
        "lsp.code-lenses",
        "info",
        "inline-blame",
        "command-line",
        "shell-output",
        "search",
    ] {
        let path = format!("{name}.border-style");
        assert!(
            completions(term::ui::completers::setting(&app.editor, name))
                .iter()
                .any(|(_, span)| span.content == path)
        );
    }
    test_key_sequences(
        &mut app,
        vec![
            (Some(":set lsp.hover.border-style none<ret>"), None),
            (
                Some(":get lsp.hover.border-style<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "\"none\"");
                    assert_eq!(
                        PopupBorder::Hover.resolve(&app.editor.config()),
                        BorderStyle::None
                    );
                    assert_eq!(
                        PopupBorder::Completion.resolve(&app.editor.config()),
                        BorderStyle::Rounded
                    );
                }),
            ),
            (Some(":set border-style double<ret>"), None),
            (Some(":set lsp.hover.border-style inherit<ret>"), None),
            (
                Some(":get lsp.hover.border-style<ret>"),
                Some(&|app| {
                    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "\"inherit\"");
                    assert_eq!(
                        PopupBorder::Hover.resolve(&app.editor.config()),
                        BorderStyle::Double
                    );
                }),
            ),
            (Some(":set completion.border-style plain<ret>"), None),
            (
                Some(":toggle completion.border-style plain none<ret>"),
                Some(&|app| {
                    assert_eq!(
                        PopupBorder::Completion.resolve(&app.editor.config()),
                        BorderStyle::None
                    );
                }),
            ),
            (
                Some(":set completion.border-style invalid<ret>"),
                Some(&|app| {
                    assert_eq!(
                        PopupBorder::Completion.resolve(&app.editor.config()),
                        BorderStyle::None
                    );
                    assert!(app
                        .editor
                        .get_status()
                        .unwrap()
                        .0
                        .contains("Could not parse field"));
                }),
            ),
        ],
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn right_arrow_fills_history() -> anyhow::Result<()> {
    test_statusline(":echo 1<ret>:<right> 2", "1 2", Severity::Info).await
}

#[tokio::test(flavor = "multi_thread")]
async fn history_navigation_filters_and_restores_draft() -> anyhow::Result<()> {
    test_statusline(
        ":echo one<ret>:echo other<ret>:echo on<up><down>e",
        "one",
        Severity::Info,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn prompt_history_keeps_most_recent_unique_entries() -> anyhow::Result<()> {
    test_key_sequence(
        &mut AppBuilder::new().build()?,
        Some(":echo one<ret>:echo two<ret>:echo one<ret>"),
        Some(&|app| {
            let values: Vec<_> = app
                .editor
                .read_register(':')
                .unwrap()
                .map(|value| value.into_owned())
                .collect();
            assert_eq!(values, ["echo one", "echo two"]);
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn custom_command_keybindings_execute_commands_arguments_and_macros() -> anyhow::Result<()> {
    let source = r#"
[commands]
":message" = [":set-register a %arg{0}", ":echo %reg{a}"]
":echo" = ":echo shadowed"
":w" = ":echo alias"
"hidden" = ":echo hidden"
":insert-text" = "@i界<esc>"
[keys.normal]
G = ":message 'hello world'"
E = ":echo original"
B = ":^echo builtin"
H = ":hidden"
M = ":insert-text"
W = ":w"
[keys.insert]
C-g = ":message insert"
[keys.select]
G = ":message select"
[keys.normal.space]
m = { label = "Message", command = ":message labeled" }
s = [":message sequence", "select_all"]
"#
    .to_owned();
    let loaded = Config::load(Ok(&source), Err(term::config::ConfigLoadError::default())).unwrap();
    let mut config = test_config();
    config.keys = loaded.keys;
    config.editor.commands = loaded.editor.commands;
    for (keys, expected) in [
        ("G", "hello world"),
        ("E", "shadowed"),
        ("B", "builtin"),
        ("H", "hidden"),
        ("W", "alias"),
        ("i<C-g>", "insert"),
        ("vG", "select"),
        (" m", "labeled"),
        (" s", "sequence"),
    ] {
        test_key_sequence(
            &mut AppBuilder::new().with_config(config.clone()).build()?,
            Some(keys),
            Some(&|app| {
                assert_eq!(
                    app.editor.get_status().map(|status| status.0.as_ref()),
                    Some(expected),
                    "keys: {keys}"
                );
            }),
            false,
        )
        .await?;
    }
    test_key_sequence(
        &mut AppBuilder::new().with_config(config).build()?,
        Some("M"),
        Some(&|app| {
            let (_, doc) = view::current_ref!(app.editor);
            assert!(doc.text().to_string().starts_with('界'));
        }),
        false,
    )
    .await
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn custom_command_keybindings_resume_after_shell_expansion() -> anyhow::Result<()> {
    let source = r#"
[commands]
":capture" = [":set-register a %sh{printf first}", ":echo %reg{a}"]
[keys.normal]
G = ":capture"
"#
    .to_owned();
    let loaded = Config::load(Ok(&source), Err(term::config::ConfigLoadError::default())).unwrap();
    let mut config = test_config();
    config.keys = loaded.keys;
    config.editor.commands = loaded.editor.commands;
    test_key_sequence(
        &mut AppBuilder::new().with_config(config).build()?,
        Some("G"),
        Some(&|app| assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "first")),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn cycle_completion_after_quoted_completion() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("a b"), "")?;
    std::fs::write(dir.path().join("c"), "")?;
    let expected = stdx::path::canonicalize(dir.path().join("c"));
    test_key_sequence(
        &mut AppBuilder::new().build()?,
        Some(&format!(
            ":o {}<tab><tab><ret>",
            dir.path().join("").display()
        )),
        Some(&|app| {
            assert!(!app.editor.is_err(), "{:?}", app.editor.get_status());
            assert_eq!(Some(expected.as_path()), view::doc!(app.editor).path());
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn buffer_directory_opens_a_neighbor_with_spaces() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let parent = dir.path().join("source's %u{41} directory");
    std::fs::create_dir(&parent)?;
    let file = parent.join("renderer.txt");
    let neighbor = parent.join("shader file.glsl");
    std::fs::write(&file, "renderer")?;
    std::fs::write(&neighbor, "shader")?;
    let expected = stdx::path::canonicalize(&neighbor);
    test_key_sequence(
        &mut AppBuilder::new().with_file(file, None).build()?,
        Some(r#":open "%{buffer_directory}/shader file.glsl"<ret>"#),
        Some(&|app| {
            helpers::assert_status_not_error(&app.editor);
            assert_eq!(view::doc!(app.editor).path(), Some(expected.as_path()));
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn buffer_directory_expansion_uses_working_directory_for_scratch() -> anyhow::Result<()> {
    test_statusline(
        ":echo %{buffer_directory}",
        &stdx::env::current_working_dir().to_string_lossy(),
        Severity::Info,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn workspace_path_expansion_preserves_paths_outside_the_workspace() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("outside.rs");
    std::fs::write(&file, "outside")?;
    let file = stdx::path::canonicalize(file);
    let mut app = AppBuilder::new().with_file(&file, None).build()?;
    test_key_sequence(
        &mut app,
        Some(":echo %{workspace_path}<ret>"),
        Some(&|app| {
            assert_eq!(
                app.editor.get_status().unwrap().0.as_ref(),
                file.to_string_lossy()
            );
        }),
        false,
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn asset_plugin_adds_theme_language_queries_and_lsp() -> anyhow::Result<()> {
    use std::fs;

    let Some(root) = isolation::workspace(
        "test::command_line::asset_plugin_adds_theme_language_queries_and_lsp",
    )?
    else {
        return Ok(());
    };
    let package = loader::config_dir().join("plugins/demo");
    fs::create_dir_all(package.join("themes"))?;
    fs::create_dir_all(package.join("queries/contributed-json"))?;
    fs::write(
        package.join("plugin.toml"),
        r#"
manifest-version = 1
[contributes]
themes = true
languages = true
"#,
    )?;
    fs::write(
        package.join("themes/contributed-theme.toml"),
        "inherits = 'default'",
    )?;
    fs::write(
        package.join("queries/contributed-json/highlights.scm"),
        "; inherits: json\n",
    )?;
    fs::write(
        package.join("languages.toml"),
        r#"
[[language]]
name = "contributed-json"
language-id = "json"
scope = "source.contributed-json"
file-types = ["contribjson"]
grammar = "json"
language-servers = ["contributed-server"]

[language-server.contributed-server]
command = "mitos-example-lsp"
args = ["--stdio"]
config.settings = "package"
"#,
    )?;
    fs::write(
        loader::config_dir().join("languages.toml"),
        r#"
[language-server.contributed-server]
config.settings = "user"
"#,
    )?;
    let startup = StartupPlugins::discover();
    let resources = startup.language_resources();
    assert_eq!(
        resources.query_file("contributed-json", "highlights.scm")?,
        "; inherits: json\n"
    );
    let workspace = workspace::ResolvedWorkspace::current();
    let trust = workspace::WorkspaceTrust::fully_trusted(root.join("trust"));
    let syntax = language::loader::user_lang_loader(
        &loader::config::ConfigSources::new(&workspace, &trust),
        resources,
    )?;
    let file = root.join("workspace/demo.contribjson");
    fs::write(&file, "{}\n")?;
    let mut config = test_config();
    config.editor.lsp.enable = false;
    let app = AppBuilder::new()
        .with_startup_plugins(startup)
        .with_config(config)
        .with_lang_loader(syntax)
        .with_file(file, None)
        .build()?;
    let (_, doc) = view::current_ref!(app.editor);
    assert_eq!(doc.language_name(), Some("contributed-json"));
    let servers = doc.syntax_loader().language_server_configs();
    assert_eq!(servers["contributed-server"].command, "mitos-example-lsp");
    assert_eq!(
        servers["contributed-server"].config.as_ref().unwrap()["settings"],
        "user"
    );
    let theme = app.editor.theme_loader.load("contributed-theme")?;
    assert_eq!(theme.name(), "contributed-theme");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_document_hooks_run_on_open_and_save() -> anyhow::Result<()> {
    let Some(root) =
        isolation::workspace("test::command_line::wasm_document_hooks_run_on_open_and_save")?
    else {
        return Ok(());
    };
    install_text_tools(&loader::config_dir().join("plugins"), "demo")?;
    let plugin_dir = loader::config_dir().join("plugins");
    // Upgrades can leave a stale registration file next to the installed component.
    std::fs::write(plugin_dir.join("demo/registrations.toml"), "stale")?;
    let broken = plugin_dir.join("broken");
    std::fs::create_dir(&broken)?;
    std::fs::write(broken.join("plugin.toml"), "manifest-version = 1")?;
    std::fs::write(broken.join("plugin.wasm"), "invalid component")?;
    let file = root.join("workspace/startup.json");
    std::fs::write(&file, "{}\n")?;
    let mut app = AppBuilder::new()
        .with_startup_plugins(StartupPlugins::discover())
        .with_file(&file, None)
        .build()?;
    assert_eq!(view::doc!(app.editor).language_name(), Some("json"));
    assert!(!app.editor.plugin_commands().contains_key("demo.check-json"));
    assert!(app.editor.plugin_work_pending());
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        run_event_loop_until_idle(&mut app),
    )
    .await?;
    assert!(app.editor.plugin_commands().contains_key("demo.wrap"));
    assert!(!app.editor.plugin_commands().contains_key("broken.wrap"));
    let messages = |app: &term::application::TestApplication| {
        view::doc!(app.editor)
            .diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.source.as_deref() == Some("demo.check-json"))
            .map(|diagnostic| diagnostic.message.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(messages(&app), ["Opened JSON object"]);

    keys(&mut app, ":config-reload<ret>").await?;
    assert_eq!(messages(&app), ["Opened JSON object"]);

    keys(&mut app, "A <esc>:write<ret>").await?;
    assert_eq!(messages(&app), ["Saved JSON object"]);

    keys(&mut app, "gg0r[lr]:write<ret>").await?;
    assert!(messages(&app).is_empty());

    let plain = root.join("workspace/plain.txt");
    std::fs::write(&plain, "{}\n")?;
    app.editor.open(&plain, view::editor::Action::Replace)?;
    assert!(
        !app.editor.plugin_work_pending(),
        "unrelated opens should never queue the JSON hook"
    );
    assert!(messages(&app).is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_fixed_picker_filters_locally_and_opens_a_workspace_location() -> anyhow::Result<()> {
    let Some(root) = isolation::workspace(
        "test::command_line::wasm_fixed_picker_filters_locally_and_opens_a_workspace_location",
    )?
    else {
        return Ok(());
    };
    install_text_tools(&loader::config_dir().join("plugins"), "demo")?;
    let mut app = AppBuilder::new()
        .with_startup_plugins(StartupPlugins::discover())
        .build()?;
    run_event_loop_until_idle(&mut app).await;
    std::fs::write(root.join("workspace/target.txt"), "one\ntwo\n")?;
    keys(&mut app, ":demo.choose tar<tab>").await?;
    keys(&mut app, "<ret>").await?;
    keys(&mut app, "Second").await?;
    let results = screen(&app);
    assert!(
        results.contains("Second choice") && !results.contains("First choice"),
        "{results}"
    );
    keys(&mut app, "<ret>").await?;
    // Picker acceptance resolves the file on a worker after the prompt closes.
    wait_for_plugin_text(&mut app, "target.txt").await?;
    let (view, doc) = view::current_ref!(app.editor);
    assert!(doc.path().unwrap().ends_with("target.txt"));
    assert_eq!(doc.selection(view.id).primary().from(), 4);
    keys(&mut app, ":demo.choose target.txt<ret>").await?;
    keys(&mut app, "First").await?;
    keys(&mut app, "<ret>").await?;
    wait_for_plugin_text(&mut app, "First picked").await?;
    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "First picked");

    keys(&mut app, ":demo.choose ../outside<ret>").await?;
    assert!(app
        .editor
        .get_status()
        .unwrap()
        .0
        .contains("workspace-relative"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_callbacks_receive_only_their_own_settings() -> anyhow::Result<()> {
    let Some(root) =
        isolation::workspace("test::command_line::wasm_callbacks_receive_only_their_own_settings")?
    else {
        return Ok(());
    };
    let packages = root.join("test-plugins");
    for id in ["flash", "other"] {
        install_plugin(
            &packages,
            id,
            include_bytes!("../../../plugins/tests/fixtures/workspace-tools.wasm"),
        )?;
    }
    let source = r#"
[plugins.flash]
source = "author/flash.ms"
version = "v1.2.3"

[plugins.flash.config]
labels = "asdfghjkl"
"#
    .to_owned();
    let mut config = test_config();
    config.editor.plugin_settings = Config::load(Ok(&source), Ok(String::new()))
        .unwrap()
        .editor
        .plugin_settings;
    let mut app = AppBuilder::new().with_config(config).build()?;
    app.editor
        .workspace_trust
        .set_config(workspace::trust::Config::default());
    load_plugins(&mut app, &packages).await?;
    keys(&mut app, ":flash.labels<ret>").await?;
    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "asdfghjkl");
    keys(&mut app, ":other.labels<ret>").await?;
    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "default");
    assert!(!root.join("workspace/started").exists());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_workspace_hook_starts_a_process_after_trust() -> anyhow::Result<()> {
    use view::features::workspace_trust::{apply_decision, TrustDecision};

    let Some(root) = isolation::workspace(
        "test::command_line::wasm_workspace_hook_starts_a_process_after_trust",
    )?
    else {
        return Ok(());
    };
    let workspace = root.join("plugin-autostart");
    std::fs::create_dir(&workspace)?;
    stdx::env::set_current_working_dir(&workspace)?;
    install_plugin(
        &loader::config_dir().join("plugins"),
        "demo",
        include_bytes!("../../../plugins/tests/fixtures/workspace-tools.wasm"),
    )?;

    let mut app = AppBuilder::new()
        .with_startup_plugins(StartupPlugins::discover())
        .build()?;
    app.editor
        .workspace_trust
        .set_config(workspace::trust::Config::default());
    let marker = workspace.join("started/.git/HEAD");
    run_event_loop_until_idle(&mut app).await;
    assert!(!marker.exists());

    apply_decision(&mut app.editor, &workspace, TrustDecision::Trust)?;
    run_event_loop_until_idle(&mut app).await;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !marker.is_file() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_code_action_uses_native_prompts_and_resumes_once() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "demo",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;
    keys(&mut app, "<space>a").await?;
    assert!(screen(&app).contains("Greet someone"), "{}", screen(&app));
    keys(&mut app, "<ret>").await?;
    assert!(screen(&app).contains("Name:"), "{}", screen(&app));
    keys(&mut app, "Ada Lovelace<ret>").await?;
    assert_eq!(
        app.editor.get_status().unwrap().0.as_ref(),
        "Hello Ada Lovelace"
    );
    keys(&mut app, ":demo.hello Lin<ret>").await?;
    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "Hello Lin");
    keys(&mut app, ":demo.approve<ret>").await?;
    keys(&mut app, "n<ret>").await?;
    assert!(!screen(&app).contains("Approved"));
    keys(&mut app, ":demo.approve<ret>").await?;
    keys(&mut app, "yes<ret>").await?;
    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "Approved");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_document_change_reads_the_latest_snapshot() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "events",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;
    keys(&mut app, "ihello<esc>").await?;
    keys(&mut app, ":events.last<ret>").await?;
    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "Last: hello");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_sidebar_filters_and_stays_open_after_selection() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "demo",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;

    keys(&mut app, "<C-w>e<C-e>:demo.tasks<ret>").await?;
    wait_for_plugin_text(&mut app, "Publish").await?;
    assert!(app.editor.sidebar_open);
    keys(&mut app, "/Pub<ret><ret>").await?;
    wait_for_plugin_text(&mut app, "Task Publish").await?;
    assert!(screen(&app).contains("Tasks"));
    keys(&mut app, "ihello<esc>").await?;
    assert!(view::current_ref!(&app.editor)
        .1
        .text()
        .to_string()
        .starts_with("hello"));
    keys(&mut app, "<C-e><A-a>").await?;
    wait_for_plugin_text(&mut app, "Reply").await?;
    keys(&mut app, "<ret>").await?;
    wait_for_plugin_text(&mut app, "Reply to Publish").await?;
    assert!(app.editor.sidebar_open);
    // Choosing a menu action returns focus to the list.
    keys(&mut app, "q").await?;
    assert!(!app.editor.sidebar_open);
    keys(&mut app, "<C-w>e").await?;
    assert!(screen(&app).contains("File Explorer"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_sidebar_switches_between_named_views_and_the_explorer() -> anyhow::Result<()> {
    let Some(root) = isolation::workspace(
        "test::command_line::wasm_sidebar_switches_between_named_views_and_the_explorer",
    )?
    else {
        return Ok(());
    };
    std::fs::write(root.join("workspace/marker.txt"), "marker")?;
    std::fs::write(root.join("workspace/other.txt"), "other")?;
    let packages = root.join("packages");
    install_plugin(
        &packages,
        "demo",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, &packages).await?;

    keys(&mut app, "<C-w>e").await?;
    wait_for_plugin_text(&mut app, "other.txt").await?;
    keys(&mut app, "/marker<ret><C-e>:demo.tasks<ret>").await?;
    wait_for_plugin_text(&mut app, "Publish").await?;
    keys(&mut app, "/Pub<ret><C-e>:demo.watch<ret>").await?;
    wait_for_plugin_text(&mut app, "Issue 1").await?;
    keys(&mut app, "/a<ret>").await?;
    wait_for_plugin_text(&mut app, "aIssue 1").await?;
    keys(&mut app, "j<C-w>e").await?;
    wait_for_plugin_text(&mut app, "marker.txt").await?;
    assert!(!screen(&app).contains("other.txt"));

    keys(&mut app, "<C-w>p").await?;
    wait_for_plugin_text(&mut app, "demo.watch").await?;
    assert!(screen(&app).contains("demo.tasks"));
    keys(&mut app, "demo.tasks<ret>").await?;
    wait_for_plugin_text(&mut app, "Publish").await?;
    assert!(!screen(&app).contains("Review"));
    keys(&mut app, "<ret>").await?;
    wait_for_plugin_text(&mut app, "Task Publish").await?;

    keys(&mut app, "<C-w>pWatch<ret>").await?;
    wait_for_plugin_text(&mut app, "aIssue 1").await?;
    keys(&mut app, "<C-w>b").await?;
    assert!(!app.editor.sidebar_open);
    keys(&mut app, "<C-w>b<ret>").await?;
    wait_for_plugin_text(&mut app, "Issue 1 selected").await?;

    keys(&mut app, "<C-e>q<C-w>p").await?;
    wait_for_plugin_text(&mut app, "demo.tasks").await?;
    assert!(!screen(&app).contains("demo.watch"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_sidebar_refresh_and_reload_are_scoped_to_the_owner() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let component = include_bytes!("../../../plugins/tests/fixtures/interactions.wasm");
    install_plugin(root.path(), "one", component)?;
    install_plugin(root.path(), "two", component)?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;

    keys(&mut app, ":one.tasks<ret>").await?;
    wait_for_plugin_text(&mut app, "Publish").await?;
    keys(&mut app, "/Pub<ret><C-e>:two.tasks<ret>").await?;
    wait_for_plugin_text(&mut app, "Review").await?;
    keys(&mut app, "<C-e>:one.tasks<ret>").await?;
    wait_for_plugin_text(&mut app, "Review").await?;
    keys(&mut app, "<C-w>p").await?;
    wait_for_plugin_text(&mut app, "one.tasks").await?;
    assert_eq!(screen(&app).matches("one.tasks").count(), 1);
    assert!(screen(&app).contains("two.tasks"));
    keys(&mut app, "two.tasks<ret>").await?;
    wait_for_plugin_text(&mut app, "Publish").await?;

    let package = app
        .editor
        .plugin_package_loader()?
        .installed(root.path(), "one")?;
    app.editor.set_plugin_package(package);
    assert!(app.editor.sidebar_open);
    keys(&mut app, "<C-w>p").await?;
    wait_for_plugin_text(&mut app, "two.tasks").await?;
    assert!(!screen(&app).contains("one.tasks"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_sidebar_search_survives_an_overlay_and_expires_on_reload() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "demo",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;
    keys(&mut app, ":demo.watch<ret>").await?;
    wait_for_plugin_text(&mut app, "Issue 1").await?;
    keys(&mut app, "/a<ret>").await?;
    wait_for_plugin_text(&mut app, "aIssue 1").await?;
    keys(&mut app, "<C-e>:demo.issues<ret>").await?;
    wait_for_plugin_text(&mut app, "Body 0").await?;
    keys(&mut app, "b").await?;
    wait_for_plugin_text(&mut app, "bIssue 0").await?;
    keys(&mut app, "<esc>").await?;
    wait_for_plugin_text(&mut app, "aIssue 1").await?;
    keys(&mut app, "<C-e>gg<ret>").await?;
    wait_for_plugin_text(&mut app, "Issue 0 selected").await?;
    assert!(app.editor.sidebar_open);

    let package = app
        .editor
        .plugin_package_loader()?
        .installed(root.path(), "demo")?;
    app.editor.set_plugin_package(package);
    assert!(!app.editor.sidebar_open);
    run_event_loop_until_idle(&mut app).await;
    assert!(!screen(&app).contains("Watch"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_picker_callbacks_receive_the_selected_id() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "demo",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;
    keys(&mut app, ":demo.actions<ret>").await?;
    wait_for_plugin_text(&mut app, "Answer").await?;
    keys(&mut app, "<ret>").await?;
    wait_for_plugin_text(&mut app, "Selected 42").await?;
    keys(&mut app, ":demo.actions<ret>").await?;
    wait_for_plugin_text(&mut app, "Answer").await?;
    keys(&mut app, "<A-a>").await?;
    wait_for_plugin_text(&mut app, "Reply").await?;
    keys(&mut app, "<ret>").await?;
    wait_for_plugin_text(&mut app, "Reply to 42").await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_picker_columns_pages_and_actions() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "issues",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;
    keys(&mut app, ":issues.issues<ret>").await?;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !screen(&app).contains("Issue 1") {
            run_event_loop_until_idle(&mut app).await;
        }
    })
    .await?;
    assert!(screen(&app).contains("alice"), "{}", screen(&app));
    keys(&mut app, "<A-a>").await?;
    assert!(screen(&app).contains("Copy title"), "{}", screen(&app));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_decorations_clear_after_editing() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "notes",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;
    keys(&mut app, "ione<esc>").await?;
    keys(&mut app, ":notes.decorate<ret>").await?;
    assert!(screen(&app).contains("review"), "{}", screen(&app));
    assert!(screen(&app).contains("TODO"), "{}", screen(&app));
    keys(&mut app, ":notes.clear-marks<ret>").await?;
    assert!(!screen(&app).contains("TODO"));
    assert!(screen(&app).contains("review"), "{}", screen(&app));
    assert_eq!(
        view::current_ref!(&app.editor).1.text().to_string(),
        format!("one{}", editor_core::NATIVE_LINE_ENDING.as_str())
    );
    keys(&mut app, "itwo<esc>").await?;
    assert!(!screen(&app).contains("review"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_providers_survive_language_settings_reload() -> anyhow::Result<()> {
    let Some(root) = isolation::workspace(
        "test::command_line::wasm_providers_survive_language_settings_reload",
    )?
    else {
        return Ok(());
    };
    let packages = root.join("plugins");
    install_plugin(
        &packages,
        "lang",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let path = root.join("workspace/guide.md");
    std::fs::write(&path, "(abc)\n")?;
    let mut app = AppBuilder::new().with_file(&path, None).build()?;
    load_plugins(&mut app, &packages).await?;
    let has_object = |app: &term::application::TestApplication| {
        view::current_ref!(&app.editor)
            .1
            .plugin_text_object('q', 2, true, 1)
            .is_some()
    };
    assert!(has_object(&app));
    keys(&mut app, ":config-reload<ret>").await?;
    assert!(has_object(&app));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_completions_use_the_native_menu_preview_and_acceptance() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "lang",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().with_input_text("p#[|l]#\n").build()?;
    load_plugins(&mut app, root.path()).await?;
    let text = |app: &term::application::TestApplication| {
        view::current_ref!(&app.editor).1.text().to_string()
    };
    keys(&mut app, ":lang markdown<ret>a<C-x>").await?;
    wait_for_plugin_text(&mut app, "planet").await?;
    keys(&mut app, "<C-n>").await?;
    wait_for_plugin_text(&mut app, "planet Earth").await?;
    assert_eq!(text(&app).trim_end(), "pl");
    keys(&mut app, "<ret><esc>").await?;
    assert_eq!(text(&app).trim_end(), "planet Earth");
    keys(&mut app, "u").await?;
    assert_eq!(text(&app).trim_end(), "pl");

    keys(&mut app, "ghla<C-x>").await?;
    wait_for_plugin_text(&mut app, "planet").await?;
    keys(&mut app, "<C-n>").await?;
    let package = app
        .editor
        .plugin_package_loader()?
        .installed(root.path(), "lang")?;
    app.editor.set_plugin_package(package);
    keys(&mut app, "<ret><esc>").await?;
    assert_eq!(text(&app).trim_end(), "pl");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_code_actions_only_appear_in_matching_ranges() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("guide.md");
    std::fs::write(&path, "# Hi\n")?;
    let packages = root.path().join("plugins");
    install_plugin(
        &packages,
        "demo",
        include_bytes!("../../../plugins/tests/fixtures/providers.wasm"),
    )?;
    let mut app = AppBuilder::new().with_file(&path, None).build()?;
    load_plugins(&mut app, &packages).await?;
    keys(&mut app, "<space>a").await?;
    wait_for_plugin_text(&mut app, "Explain this heading").await?;
    keys(&mut app, "<ret>").await?;
    wait_for_plugin_text(&mut app, "Explained").await?;
    keys(&mut app, "l<space>a").await?;
    assert!(!screen(&app).contains("Explain this heading"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_highlights_follow_the_document_revision() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("guide.md");
    std::fs::write(&path, "# Hi\n")?;
    let packages = root.path().join("plugins");
    install_plugin(
        &packages,
        "demo",
        include_bytes!("../../../plugins/tests/fixtures/providers.wasm"),
    )?;
    let mut app = AppBuilder::new().with_file(&path, None).build()?;
    load_plugins(&mut app, &packages).await?;
    let highlighted = |editor: &view::Editor| {
        let mut layers = Vec::new();
        view::current_ref!(editor)
            .1
            .plugin_highlights(&editor.theme, &mut layers);
        !layers.is_empty()
    };
    assert!(highlighted(&app.editor));
    keys(&mut app, "cother<esc>").await?;
    assert!(!view::current_ref!(app.editor)
        .1
        .text()
        .to_string()
        .starts_with("# "));
    run_event_loop_until_idle(&mut app).await;
    assert!(!highlighted(&app.editor));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_symbols_join_the_document_picker_and_select_their_range() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("guide.md");
    std::fs::write(&path, "# Héllo\n")?;
    let packages = root.path().join("plugins");
    install_plugin(
        &packages,
        "demo",
        include_bytes!("../../../plugins/tests/fixtures/providers.wasm"),
    )?;
    let mut app = AppBuilder::new().with_file(&path, None).build()?;
    load_plugins(&mut app, &packages).await?;
    keys(&mut app, "<space>s").await?;
    wait_for_plugin_text(&mut app, "Plugin entry").await?;
    keys(&mut app, "Plugin<ret>").await?;
    let (view, doc) = view::current_ref!(app.editor);
    assert_eq!(doc.selection(view.id).primary().to(), 7);
    keys(&mut app, "cother<esc>").await?;
    run_event_loop_until_idle(&mut app).await;
    assert!(view::current_ref!(app.editor)
        .1
        .plugin_symbols()
        .next()
        .is_none());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_providers_use_native_links_hover_and_text_objects() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "lang",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;
    keys(&mut app, "i(abc)<esc>").await?;
    keys(&mut app, ":lang markdown<ret>").await?;
    let has_object = |app: &term::application::TestApplication| {
        view::current_ref!(&app.editor)
            .1
            .plugin_text_object('q', 2, true, 1)
            .is_some()
    };
    assert!(has_object(&app));
    let lens_command = |app: &term::application::TestApplication| {
        view::current_ref!(&app.editor)
            .1
            .plugin_code_lenses()
            .next()
            .map(|lens| lens.command.clone())
    };
    assert_eq!(lens_command(&app).as_deref(), Some("lang.ask"));
    keys(&mut app, "<space>l").await?;
    wait_for_plugin_text(&mut app, "lang.ask").await?;
    keys(&mut app, "<ret>").await?;
    wait_for_plugin_text(&mut app, "Project:").await?;
    keys(&mut app, "<esc>").await?;
    keys(&mut app, ":lang json<ret>").await?;
    assert_eq!(lens_command(&app), None);
    assert!(!has_object(&app));
    keys(&mut app, ":lang markdown<ret>").await?;
    let package = app
        .editor
        .plugin_package_loader()?
        .installed(root.path(), "lang")?;
    app.editor.set_plugin_package(package);
    run_event_loop_until_idle(&mut app).await;
    assert!(has_object(&app));
    let (view, doc) = view::current_ref!(&app.editor);
    let offset = doc
        .selection(view.id)
        .primary()
        .cursor(doc.text().slice(..));
    let expected = format!("example {offset}");
    keys(&mut app, "<space>k").await?;
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !screen(&app).contains(&expected) {
            keys(&mut app, "").await?;
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        anyhow::Ok(())
    })
    .await
    .map_err(|_| anyhow::anyhow!("expected {expected}: {}", screen(&app)))??;
    keys(&mut app, "<esc>").await?;
    keys(&mut app, "hh").await?;
    use view::features::document_links::{prepare_navigation, FileNavigation, NavigationTarget};
    let FileNavigation::Ready(update) = prepare_navigation(&mut app.editor) else {
        anyhow::bail!("expected a cached plugin link");
    };
    assert!(matches!(update.into_targets(&app.editor).as_deref(),
        Some([NavigationTarget::Url(url)]) if url.as_str() == "https://mitos.dev"));
    keys(&mut app, "miq").await?;
    let (view, doc) = view::current_ref!(&app.editor);
    let r = doc.selection(view.id).primary();
    assert_eq!((r.from(), r.to()), (1, 4));
    keys(&mut app, "d").await?;
    assert!(!has_object(&app));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_formatter_runs_through_format_and_undo() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "fmt",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;
    keys(&mut app, ":lang markdown<ret>").await?;
    keys(&mut app, "ihello<esc>").await?;
    keys(&mut app, ":format<ret>").await?;
    assert_eq!(
        view::current_ref!(&app.editor).1.text().to_string(),
        format!("HELLO{}", editor_core::NATIVE_LINE_ENDING.as_str())
    );
    keys(&mut app, "u").await?;
    assert_eq!(
        view::current_ref!(&app.editor).1.text().to_string(),
        format!("hello{}", editor_core::NATIVE_LINE_ENDING.as_str())
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_dynamic_command_completion_and_value_flags() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "names",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;
    keys(&mut app, ":names.owner dev").await?;
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !screen(&app).contains("dev-team") {
            run_event_loop_until_idle(&mut app).await;
        }
    })
    .await?;
    keys(&mut app, "<tab> --limit=3<ret>").await?;
    assert_eq!(
        app.editor.get_status().unwrap().0.as_ref(),
        "Owner dev-team 3"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn wasm_dynamic_prompts_release_the_worker_and_cancel_cleanly() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    install_plugin(
        root.path(),
        "ask",
        include_bytes!("../../../plugins/tests/fixtures/interactions.wasm"),
    )?;
    let mut app = AppBuilder::new().build()?;
    load_plugins(&mut app, root.path()).await?;
    assert!(!app.editor.plugin_commands().contains_key("ask.review"));
    assert!(!app.editor.plugin_commands().contains_key("ask.use"));
    keys(&mut app, ":ask.ask<ret>").await?;
    assert!(screen(&app).contains("Project:"));
    keys(&mut app, "my project<ret>").await?;
    assert!(screen(&app).contains("Use my project?"), "{}", screen(&app));
    keys(&mut app, "<esc>").await?;
    assert!(!screen(&app).contains("Using my project"));
    keys(&mut app, ":ask.ask<ret>").await?;
    keys(&mut app, "my project<ret>").await?;
    keys(&mut app, "y<ret>").await?;
    assert_eq!(
        app.editor.get_status().unwrap().0.as_ref(),
        "Using my project"
    );
    Ok(())
}
