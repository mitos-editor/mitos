use std::{path::Path, time::Duration};

use anyhow::Context as _;
use serde_json::json;
use term::application::TestApplication;
use view::{current_ref, editor::Action};

use super::helpers::{
    keys,
    lsp::{self, Gate, ServerConfig},
    run_event_loop_until_idle, screen, test_config, AppBuilder,
};

async fn launch(
    dir: &Path,
    text: &str,
    line: usize,
    options: &[&str],
) -> anyhow::Result<(TestApplication, dap::DebugAdapterId)> {
    let gate = Gate::new(dir.join("ready"));
    let mut server = ServerConfig::feature("inline", "--inline-values", dir);
    for option in options {
        server = server.arg(option);
    }
    let server = server.initialize_gate(&gate).toml();
    let loader = lsp::syntax_loader("inline-test", "inline-test", &["inline"], &server);
    let mut config = test_config();
    config.editor.lsp.enable = true;
    config.editor.completion.preview_insert = true;
    config.editor.completion.auto_trigger = false;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_lang_loader(loader)
        .build()?;
    let path = dir.join("document.inline-test");
    std::fs::write(&path, text)?;
    app.editor.open(&path, Action::Replace)?;
    gate.release()?;
    lsp::initialize(&mut app, 1).await?;
    let id = app.editor.connect_debugger(
        None,
        language_config::DebugAdapterConfig {
            name: "inline values".into(),
            transport: language_config::DebugAdapterTransport::Stdio,
            command: env!("CARGO_BIN_EXE_mitos-test-dap").into(),
            args: vec![],
            port_arg: None,
            templates: vec![],
            quirks: Default::default(),
        },
        Some(view::debugger::DebuggerLaunch {
            request: dap::ConnectionType::Launch,
            arguments: json!({"inspectVariables":true, "sourcePath":path, "sourceLine":line}),
        }),
    );
    Ok((app, id))
}

async fn wait_for_values(app: &mut TestApplication, expected: &str) -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            app.editor.reset_idle_timer();
            run_event_loop_until_idle(app).await;
            if app.editor.tree.views().all(|(view, _)| {
                app.editor
                    .debugger_inline_values(view.id)
                    .first()
                    .is_some_and(|value| value.text == expected)
            }) {
                break;
            }
        }
    })
    .await
    .context("inline values did not arrive")
}

#[tokio::test(flavor = "multi_thread")]
async fn inline_debug_values_combine_lsp_ranges_with_dap_values_and_support_server_refresh(
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut app, id) = launch(dir.path(), "😀 answer\n", 1, &[]).await?;
    let server = current_ref!(app.editor)
        .1
        .language_servers()
        .next()
        .context("missing server")?
        .id();
    let expected = "runtime · answer = 42 · ANSWER = 42 · answer + 1 = 43";
    wait_for_values(&mut app, expected).await?;
    let screen = screen(&app);
    assert!(screen.contains(expected), "{screen}");
    let requests = lsp::read_log(&lsp::log_path(dir.path(), "inline"))?;
    let request = requests
        .iter()
        .find(|message| message["method"] == "textDocument/inlineValue")
        .unwrap();
    assert_eq!(request["params"]["context"]["frameId"], 1);
    assert_eq!(
        request["params"]["context"]["stoppedLocation"]["start"]["line"],
        0
    );
    let capabilities = &requests
        .iter()
        .find(|message| message["method"] == "initialize")
        .unwrap()["params"]["capabilities"];
    assert_eq!(
        capabilities["textDocument"]["inlineValue"]["dynamicRegistration"],
        false
    );
    assert_eq!(
        capabilities["workspace"]["inlineValue"]["refreshSupport"],
        true
    );
    app.handle_language_server_message(lsp_client::Call::MethodCall(serde_json::from_value(json!({
        "jsonrpc":"2.0", "id":"inline-refresh", "method":"workspace/inlineValue/refresh", "params":null
    }))?), server).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            app.editor.reset_idle_timer();
            run_event_loop_until_idle(&mut app).await;
            let messages = lsp::read_log(&lsp::log_path(dir.path(), "inline")).unwrap();
            if messages
                .iter()
                .filter(|message| message["method"] == "textDocument/inlineValue")
                .count()
                == 2
                && !app
                    .editor
                    .debugger_inline_values(current_ref!(app.editor).0.id)
                    .is_empty()
            {
                break;
            }
        }
    })
    .await
    .context("server refresh did not complete")?;
    app.editor
        .handle_debugger_message(
            id,
            serde_json::from_value(json!({
                "type":"event", "seq":0, "event":"capabilities",
                "body":{"capabilities":{"supportsEvaluateForHovers":false}}
            }))?,
        )
        .await;
    // Direct editor calls bypass the application's normal debugger-event redraw.
    app.editor.redraw().request();
    let without_expression = "runtime · answer = 42 · ANSWER = 42";
    wait_for_values(&mut app, without_expression).await?;
    super::helpers::finish_debugger(&mut app, id).await?;
    Ok(())
}

async fn preview(app: &mut TestApplication) -> anyhow::Result<()> {
    keys(app, "<C-x>").await?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !view::features::completion::is_active(&app.editor) {
            run_event_loop_until_idle(app).await;
        }
    })
    .await
    .context("completion did not arrive")?;
    keys(app, "<C-n>").await
}

#[tokio::test(flavor = "multi_thread")]
async fn completion_removing_the_paused_line_hides_live_annotations() -> anyhow::Result<()> {
    check_preview(false).await
}

#[tokio::test(flavor = "multi_thread")]
async fn completion_preserving_line_numbers_hides_live_annotations_in_both_splits(
) -> anyhow::Result<()> {
    check_preview(true).await
}

async fn check_preview(keep_lines: bool) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let original = "one\ntwo\n😀 answer\n";
    let mut options = vec!["--preview-values"];
    if keep_lines {
        options.push("--keep-lines");
    }
    let (mut app, id) = launch(dir.path(), original, 3, &options).await?;
    wait_for_values(&mut app, "runtime").await?;
    if keep_lines {
        let doc = current_ref!(app.editor).1.id();
        app.editor.switch(doc, Action::HorizontalSplit);
        app.editor.redraw().request();
        wait_for_values(&mut app, "runtime").await?;
    }
    let views = if keep_lines { 2 } else { 1 };
    assert_eq!(app.editor.tree.views().count(), views);
    assert_eq!(screen(&app).matches("runtime").count(), views);
    assert!(screen(&app).contains('▶'));
    let view = current_ref!(app.editor).0.id;
    let offset = "one\ntwo\n😀 ".chars().count();
    view::current!(app.editor)
        .1
        .set_selection(view, editor_core::Selection::point(offset));
    keys(&mut app, "i").await?;
    preview(&mut app).await?;
    let doc = current_ref!(app.editor).1;
    let shown = app.editor.completion_presentation(doc);
    let prefix = if keep_lines { "\n\n" } else { "" };
    let expected = format!("{prefix}😀 adjustanswer\n");
    assert!(shown.live_source().is_none());
    assert!(shown.debugger_frame(&app.editor).is_none());
    assert_eq!(shown.text().to_string(), expected);
    assert_eq!(doc.text(), original);
    assert_eq!(app.editor.debugger_inline_values(view)[0].line, 2);
    assert!(!screen(&app).contains("runtime"));
    assert!(!screen(&app).contains('▶'));

    keys(&mut app, "<C-c>").await?;
    assert_eq!(current_ref!(app.editor).1.text(), original);
    assert_eq!(screen(&app).matches("runtime").count(), views);
    assert!(screen(&app).contains('▶'));

    preview(&mut app).await?;
    keys(&mut app, "<ret>").await?;
    let doc = current_ref!(app.editor).1;
    assert!(app.editor.completion_presentation(doc).is_live());
    assert_eq!(doc.text().to_string(), expected);
    assert!(app.editor.debugger_inline_values(view).is_empty());
    super::helpers::finish_debugger(&mut app, id).await?;
    Ok(())
}
