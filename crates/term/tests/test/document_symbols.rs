use editor_core::Transaction;
use view::{current, current_ref, editor::Action};

use super::helpers::{
    lsp::{self, Gate, ServerConfig},
    test_config, AppBuilder,
};

async fn syntax_picker_refreshes(keys: &str) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("file.rs");
    std::fs::write(&path, "fn sample_original() {}\n")?;
    let mut config = test_config();
    // Let the real dynamic-query debounce publish its callbacks before idle.
    config.editor.idle_timeout = editor_config::Config::default().idle_timeout;
    config.editor.lsp.enable = false;
    let mut app = AppBuilder::new().with_config(config).build()?;
    app.editor.open(&path, Action::Replace)?;
    super::helpers::keys(&mut app, keys).await?;
    let (view, doc) = current!(app.editor);
    let edit = Transaction::change(
        doc.text(),
        [(
            0,
            doc.text().len_chars(),
            Some("fn sample_updated() {}\n".into()),
        )]
        .into_iter(),
    );
    view::editing::apply(doc, &edit, view.id).unwrap();
    super::helpers::keys(&mut app, "").await?;
    let buffer = app.terminal_backend().buffer();
    let picker: String = buffer
        .content
        .chunks(buffer.area.width as usize)
        .flat_map(|row| row[..row.len() / 2].iter().map(|cell| cell.symbol()))
        .collect();
    assert!(picker.contains("sample_updated"), "{picker}");
    assert!(!picker.contains("sample_original"), "{picker}");
    super::helpers::keys(&mut app, "<esc>").await?;
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn syntax_document_symbol_picker_follows_edits() -> anyhow::Result<()> {
    syntax_picker_refreshes("<space>s").await
}

#[tokio::test(flavor = "multi_thread")]
async fn syntax_workspace_symbol_picker_follows_edits() -> anyhow::Result<()> {
    syntax_picker_refreshes("<space>Ssample").await
}

async fn wait_for_symbol(
    app: &mut term::application::TestApplication,
    name: &str,
) -> anyhow::Result<()> {
    // LSP results can arrive after the idle pump returns. Wait for the symbol to render.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        super::helpers::keys(app, "").await?;
        let screen: String = app
            .terminal_backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        if screen.contains(&format!("symbol:{name}")) {
            return Ok(());
        }
        assert!(tokio::time::Instant::now() < deadline, "{screen}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn breadcrumbs_update_when_a_startup_buffer_becomes_visible() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let gate = Gate::new(dir.path().join("initialize-ready"));
    let server = ServerConfig::feature("symbols", "--document-symbols", dir.path())
        .initialize_gate(&gate)
        .arg("--symbols-from-text")
        .toml();
    let mut config = test_config();
    config.editor.lsp.enable = true;
    config.editor.breadcrumb.enable = true;
    config.editor.breadcrumb.path = editor_config::BreadcrumbPathOptions::File;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_lang_loader(lsp::syntax_loader(
            "symbols-test",
            "symbols-test",
            &["symbols"],
            &server,
        ))
        .build()?;

    let hidden = dir.path().join("hidden.symbols-test");
    let active = dir.path().join("active.symbols-test");
    std::fs::write(&hidden, "abcd\n")?;
    std::fs::write(&active, "wxyz\n")?;
    // Session restore loads background buffers without displaying them.
    let hidden_id = app.editor.open(&hidden, Action::Load)?;
    app.editor.open(&active, Action::Replace)?;
    gate.release()?;
    lsp::initialize(&mut app, 1).await?;
    wait_for_symbol(&mut app, "wxyz").await?;

    super::helpers::keys(&mut app, ":bc<ret>").await?;
    assert_eq!(current_ref!(app.editor).1.id(), hidden_id);
    wait_for_symbol(&mut app, "abcd").await?;
    assert!(!super::helpers::screen(&app).contains("child"));
    super::helpers::keys(&mut app, "l").await?;
    assert!(super::helpers::screen(&app).contains("child"));
    super::helpers::keys(&mut app, ":set breadcrumb.symbols last<ret>").await?;
    let screen = super::helpers::screen(&app);
    assert!(screen.contains("hidden.symbols-test > child"), "{screen}");
    assert!(!screen.contains("symbol:abcd"));
    super::helpers::keys(&mut app, ":set icons true<ret>").await?;
    let icons = &*theme::icons::ICONS;
    let file = icons
        .fs()
        .file()
        .get_or_default(&hidden)
        .with_no_left_padding();
    let function = icons.kind().get("function").unwrap().with_no_left_padding();
    let screen = super::helpers::screen(&app);
    assert!(
        screen.contains(&format!("{file}hidden.symbols-test > {function}child")),
        "{screen}"
    );
    super::helpers::keys(&mut app, ":set breadcrumb.symbols none<ret>").await?;
    assert!(!super::helpers::screen(&app).contains("child"));
    assert!(current_ref!(app.editor).1.breadcrumb_enabled());
    super::helpers::keys(&mut app, ":set breadcrumb.path none<ret>").await?;
    assert!(!current_ref!(app.editor).1.breadcrumb_enabled());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn document_symbol_picker_refreshes_after_edits_and_when_reopened() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let gate = Gate::new(dir.path().join("initialize-ready"));
    let server = ServerConfig::feature("symbols", "--document-symbols", dir.path())
        .initialize_gate(&gate)
        .arg("--symbols-from-text")
        .toml();
    let mut config = test_config();
    config.editor.lsp.enable = true;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_lang_loader(lsp::syntax_loader(
            "symbols-test",
            "symbols-test",
            &["symbols"],
            &server,
        ))
        .build()?;
    let path = dir.path().join("document.symbols-test");
    std::fs::write(&path, "abcd\n")?;
    app.editor.open(&path, Action::Replace)?;
    gate.release()?;
    lsp::initialize(&mut app, 1).await?;
    super::helpers::keys(&mut app, "<space>s").await?;
    wait_for_symbol(&mut app, "abcd").await?;
    for (name, reopen) in [("updated", false), ("reopened", true)] {
        if reopen {
            super::helpers::keys(&mut app, "<esc>").await?;
        }
        let (view, doc) = current!(app.editor);
        let edit = Transaction::change(
            doc.text(),
            [(0, doc.text().len_chars(), Some(format!("{name}\n").into()))].into_iter(),
        );
        view::editing::apply(doc, &edit, view.id).unwrap();
        super::helpers::keys(&mut app, if reopen { "<space>'" } else { "" }).await?;
        super::helpers::keys(&mut app, "<home>").await?;
        wait_for_symbol(&mut app, name).await?;
    }
    super::helpers::keys(&mut app, "<esc>").await?;
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn symbol_picker_reports_disabled_or_missing_language_servers() -> anyhow::Result<()> {
    for (enabled, expected) in [
        (false, "Language servers are disabled"),
        (
            true,
            "No configured language server supports document symbols",
        ),
    ] {
        let mut config = test_config();
        config.editor.lsp.enable = enabled;
        config.keys = toml::from_str("[normal]\ns = 'symbol_picker'")?;
        let mut app = AppBuilder::new().with_config(config).build()?;
        super::helpers::keys(&mut app, "s").await?;
        assert_eq!(app.editor.get_status().unwrap().0.as_ref(), expected);
        assert!(!super::helpers::screen(&app).contains("Document Symbols"));
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_a_loading_symbol_picker_cancels_its_request_and_reopening_restarts_it(
) -> anyhow::Result<()> {
    use std::{path::Path, time::Duration};

    async fn message(log: &Path, method: &str, index: usize) -> anyhow::Result<serde_json::Value> {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(message) = lsp::read_log(log)?
                    .into_iter()
                    .filter(|message| message["method"] == method)
                    .nth(index)
                {
                    return anyhow::Ok(message);
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?
    }

    let dir = tempfile::tempdir()?;
    let gate = Gate::new(dir.path().join("initialize-ready"));
    let log = lsp::log_path(dir.path(), "symbols");
    let server = ServerConfig::feature("symbols", "--document-symbols", dir.path())
        .initialize_gate(&gate)
        .arg("--hold-symbols")
        .arg("--request-log")
        .arg(&log)
        .toml();
    let mut config = test_config();
    config.editor.lsp.enable = true;
    config.editor.breadcrumb.enable = true;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_lang_loader(lsp::syntax_loader(
            "symbols-test",
            "symbols-test",
            &["symbols"],
            &server,
        ))
        .build()?;
    let path = dir.path().join("document.symbols-test");
    std::fs::write(&path, "abcd\n")?;
    app.editor.open(&path, Action::Replace)?;
    gate.release()?;
    lsp::initialize(&mut app, 1).await?;

    let background = message(&log, "textDocument/documentSymbol", 0).await?;
    let mut previous = None;
    for (index, keys) in ["<space>s", "<space>'"].into_iter().enumerate() {
        super::helpers::keys(&mut app, keys).await?;
        let rendered = super::helpers::screen(&app);
        assert!(rendered.contains("Document Symbols"), "{rendered}");
        assert!(rendered.contains("Loading symbols..."), "{rendered}");
        let request = message(&log, "textDocument/documentSymbol", index + 1).await?;
        assert_ne!(request["id"], background["id"]);
        assert_ne!(Some(&request["id"]), previous.as_ref());
        super::helpers::keys(&mut app, "<esc>").await?;
        let cancel = message(&log, "$/cancelRequest", index).await?;
        assert_eq!(cancel["params"]["id"], request["id"]);
        assert!(!super::helpers::screen(&app).contains("Document Symbols"));
        previous = Some(request["id"].clone());
    }
    assert!(!lsp::read_log(&log)?.iter().any(|message| {
        message["method"] == "$/cancelRequest" && message["params"]["id"] == background["id"]
    }));
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn document_symbol_queries_preserve_hierarchy_locations_and_origin() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let gate = Gate::new(dir.path().join("initialize-ready"));
    let servers = format!(
        "{}{}{}",
        ServerConfig::feature("nested", "--document-symbols", dir.path())
            .initialize_gate(&gate)
            .toml(),
        ServerConfig::feature("flat", "--document-symbols", dir.path())
            .initialize_gate(&gate)
            .arg("--flat-symbols")
            .toml(),
        ServerConfig::feature("failing", "--document-symbols", dir.path())
            .initialize_gate(&gate)
            .arg("--fail-symbols")
            .toml()
    );
    let mut config = test_config();
    config.editor.lsp.enable = true;
    config.editor.breadcrumb.enable = false;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_lang_loader(lsp::syntax_loader(
            "symbols-test",
            "symbols-test",
            &["nested", "flat", "failing"],
            &servers,
        ))
        .build()?;
    let path = dir.path().join("document.symbols-test");
    std::fs::write(&path, "abcd\n")?;
    app.editor.open(&path, Action::Replace)?;
    gate.release()?;
    lsp::initialize(&mut app, 3).await?;
    let (view, doc) = current_ref!(app.editor);
    let (document, view) = (doc.id(), view.id);
    let symbols = app
        .editor
        .document_symbols(document, view)?
        .run()
        .await
        .unwrap()
        .into_symbols(&app.editor)
        .unwrap();
    assert_eq!(symbols.len(), 2);
    let nested = symbols
        .iter()
        .find(|symbol| symbol.symbol.name == "nested")
        .unwrap();
    assert_eq!(nested.children[0].symbol.name, "child");
    assert_eq!(nested.symbol.location.range.end.character, 1);
    let flat = symbols
        .iter()
        .find(|symbol| symbol.symbol.name == "flat")
        .unwrap();
    assert!(flat.symbol.location.uri.to_string().ends_with(".other"));

    let replaced = app
        .editor
        .document_symbols(document, view)?
        .run()
        .await
        .unwrap();
    let latest = app.editor.document_symbols(document, view)?;
    assert!(replaced.into_symbols(&app.editor).is_none());
    let queued = latest.run().await.unwrap();
    let (active_view, doc) = current!(app.editor);
    let transaction =
        Transaction::insert(doc.text(), doc.selection(active_view.id), "typed".into());
    view::editing::apply(doc, &transaction, active_view.id).unwrap();
    assert!(queued.into_symbols(&app.editor).is_none());

    let queued = app
        .editor
        .document_symbols(document, view)?
        .run()
        .await
        .unwrap();
    app.editor.new_file(Action::HorizontalSplit);
    assert!(queued.into_symbols(&app.editor).is_none());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn breadcrumbs_refresh_both_splits_and_coalesce_edits() -> anyhow::Result<()> {
    use view::features::document_symbols::DocumentSymbolsHandler;
    let dir = tempfile::tempdir()?;
    let (mut app, mut callbacks, gate) = lsp::feature_app(
        dir.path(),
        "first\n",
        "symbols-test",
        &["symbols"],
        test_config(),
        |name| ServerConfig::feature(name, "--document-symbols", dir.path()).arg("--null-on-empty"),
        |handlers, sender, _| handlers.document_symbols = DocumentSymbolsHandler::new(sender),
    )?;
    let (view, doc) = current!(app.editor);
    doc.set_selection(view.id, editor_core::Selection::point(0));
    let path = dir.path().join("second.symbols-test");
    std::fs::write(&path, "second\n")?;
    app.editor.open(&path, Action::HorizontalSplit)?;
    gate.release()?;
    lsp::initialize(&mut app, 1).await?;
    super::helpers::keys(&mut app, ":set breadcrumb.enable true<ret>").await?;
    let timeout = std::time::Duration::from_secs(5);
    for _ in 0..2 {
        let (scheduling, publish) = tokio::time::timeout(timeout, callbacks.recv())
            .await?
            .unwrap();
        assert!(!scheduling);
        publish(&mut app.editor);
    }
    for (view, _) in app.editor.tree.views() {
        let doc = app.editor.document(view.document_id()).unwrap();
        assert!(!doc.breadcrumbs(view.id).unwrap().is_empty());
    }

    for replacement in ["intermediate", "final", "\n"] {
        let (view, doc) = current!(app.editor);
        let edit = Transaction::change(
            doc.text(),
            [(0, doc.text().len_chars(), Some(replacement.into()))].into_iter(),
        );
        view::editing::apply(doc, &edit, view.id).unwrap();
    }
    // A single scheduling callback followed by the server's null response.
    for expected in [true, false] {
        let (scheduling, callback) = tokio::time::timeout(timeout, callbacks.recv())
            .await?
            .unwrap();
        assert_eq!(scheduling, expected);
        callback(&mut app.editor);
    }
    let (view, doc) = current_ref!(app.editor);
    assert!(doc.breadcrumbs(view.id).is_none());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn syntax_breadcrumbs_follow_edits_and_cursor_without_a_server() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("file.rs");
    std::fs::write(&path, "impl Café { fn first() {} fn second() {} }\n")?;
    let mut config = test_config();
    config.editor.lsp.enable = false;
    config.editor.breadcrumb.enable = true;
    config.editor.breadcrumb.path = editor_config::BreadcrumbPathOptions::File;
    let mut app = AppBuilder::new().with_config(config).build()?;
    let id = app.editor.open(&path, Action::Replace)?;
    app.editor.ensure_syntax(id);
    let (view, doc) = current!(app.editor);
    for (cursor, expected) in [
        (0, vec!["Café"]),
        (16, vec!["Café", "first"]),
        (29, vec!["Café", "second"]),
        (42, vec![]),
    ] {
        doc.set_selection(view.id, editor_core::Selection::point(cursor));
        let names = doc
            .breadcrumbs(view.id)
            .unwrap()
            .iter()
            .map(|crumb| crumb.name.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(names, expected, "cursor {cursor}");
    }

    doc.set_selection(view.id, editor_core::Selection::point(29));
    let edit = Transaction::change(doc.text(), [(29, 35, Some("updated".into()))].into_iter());
    view::editing::apply(doc, &edit, view.id).unwrap();
    assert_eq!(
        doc.breadcrumbs(view.id)
            .unwrap()
            .last()
            .unwrap()
            .name
            .as_ref(),
        "updated"
    );
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn syntax_breadcrumbs_use_markdown_section_bodies() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("file.md");
    std::fs::write(&path, "# Parent\n\n## Child\n\nbody\n")?;
    let mut config = test_config();
    config.editor.lsp.enable = false;
    config.editor.breadcrumb.enable = true;
    config.editor.breadcrumb.path = editor_config::BreadcrumbPathOptions::File;
    let mut app = AppBuilder::new().with_config(config).build()?;
    let id = app.editor.open(&path, Action::Replace)?;
    app.editor.ensure_syntax(id);
    super::helpers::keys(&mut app, "4j").await?;
    let screen = super::helpers::screen(&app);
    assert!(screen.contains("file.md > Parent > Child"), "{screen}");
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn breadcrumb_clicks_follow_the_rendered_split_and_preserve_jump_history(
) -> anyhow::Result<()> {
    use ui_core::{
        input::{Event, MouseButton, MouseEvent, MouseEventKind},
        keyboard::KeyModifiers,
    };

    async fn click(app: &mut term::application::TestApplication, row: u16, label: &str) {
        let buffer = app.terminal_backend().buffer();
        let cells = buffer
            .content
            .chunks(buffer.area.width as usize)
            .nth(row as usize)
            .unwrap();
        let column = cells
            .windows(label.chars().count())
            .position(|window| window.iter().map(|cell| cell.symbol()).collect::<String>() == label)
            .unwrap_or_else(|| panic!("missing {label} in row {row}"));
        app.job_sender()
            .send(move |compositor, cx| {
                for kind in [
                    MouseEventKind::Down(MouseButton::Left),
                    MouseEventKind::Up(MouseButton::Left),
                ] {
                    compositor.handle_event(
                        &Event::Mouse(MouseEvent {
                            kind,
                            column: column as u16,
                            row,
                            modifiers: KeyModifiers::empty(),
                        }),
                        cx,
                    );
                }
            })
            .await;
        super::helpers::run_event_loop_until_idle(app).await;
    }

    let dir = tempfile::tempdir()?;
    std::fs::create_dir(dir.path().join(".git"))?;
    let src = dir.path().join("src");
    std::fs::create_dir_all(src.join("nested"))?;
    std::fs::write(src.join("sibling.txt"), "")?;
    let path = src.join("nested/file.rs");
    std::fs::write(
        &path,
        "impl Demo {\n    fn run() {\n        let x = 1;\n    }\n}\n",
    )?;
    let mut config = test_config();
    config.editor.mouse.enable = true;
    config.editor.breadcrumb.enable = true;
    config.editor.icons = true;
    config.editor.breadcrumb.separator = "界".into();
    config.editor.breadcrumb.symbols = editor_config::BreadcrumbSymbolOptions::Last;
    let mut app = AppBuilder::new().with_config(config).build()?;
    let id = app.editor.open(&path, Action::Replace)?;
    app.editor.ensure_syntax(id);
    super::helpers::keys(&mut app, "2j").await?;
    let (view, doc) = current_ref!(app.editor);
    let first = view.id;
    let row = view.content_area(doc).y;
    let original = doc.selection(first).clone();
    app.editor.new_file(Action::HorizontalSplit);
    super::helpers::run_event_loop_until_idle(&mut app).await;
    let second = app.editor.tree.focus();
    click(&mut app, row, "界").await;
    assert_eq!(app.editor.tree.focus(), second);
    click(&mut app, row, "run").await;
    let (view, doc) = current_ref!(app.editor);
    assert_eq!(view.id, first);
    assert_eq!(
        doc.selection(first).primary().cursor(doc.text().slice(..)),
        16
    );
    super::helpers::keys(&mut app, "<C-o>").await?;
    assert_eq!(current_ref!(app.editor).1.selection(first), &original);

    click(&mut app, row, "file.rs").await;
    assert!(super::helpers::screen(&app).contains("Document Symbols"));
    super::helpers::keys(&mut app, "<esc>").await?;
    click(&mut app, row, "src").await;
    let screen = super::helpers::screen(&app);
    assert!(
        screen.contains("File Explorer") && screen.contains("sibling.txt"),
        "{screen}"
    );
    super::helpers::keys(&mut app, "<esc>").await?;
    assert!(app.close().await.is_empty());
    Ok(())
}
