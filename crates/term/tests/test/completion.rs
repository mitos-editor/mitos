use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context as _;
use editor_core::Selection;
use term::application::TestApplication;
use tokio::sync::mpsc;
use view::{
    callbacks::EditorCallback,
    current, current_ref,
    document::Mode,
    editor::{Action, EditorEvent},
    features::completion::{
        self, CompletionChange, CompletionEvent, CompletionHandler, CompletionItem,
        CompletionUpdate,
    },
};

use super::helpers::lsp::{self, Gate, ServerConfig};
use super::helpers::test_config;

struct Fixture {
    app: TestApplication,
    callbacks: mpsc::UnboundedReceiver<(bool, EditorCallback)>,
    log: PathBuf,
    response_gate: PathBuf,
    initialize_gate: Gate,
    server_count: usize,
}

impl Fixture {
    async fn new(dir: &Path, text: &str, names: &[&str]) -> anyhow::Result<Self> {
        let mut fixture = Self::uninitialized(dir, text, names)?;
        fixture.initialize().await?;
        Ok(fixture)
    }

    fn uninitialized(dir: &Path, text: &str, names: &[&str]) -> anyhow::Result<Self> {
        Self::uninitialized_with_config(dir, text, names, test_config())
    }

    fn uninitialized_with_config(
        dir: &Path,
        text: &str,
        names: &[&str],
        config: term::config::Config,
    ) -> anyhow::Result<Self> {
        Self::uninitialized_with_response(dir, text, names, config, None)
    }

    fn uninitialized_with_response(
        dir: &Path,
        text: &str,
        names: &[&str],
        mut config: term::config::Config,
        response_file: Option<&Path>,
    ) -> anyhow::Result<Self> {
        let response_gate = dir.join("alpha-ready");
        std::fs::write(&response_gate, "ready")?;
        config.editor.completion.auto_trigger = false;
        config.editor.completion.path.enable = false;
        // Provider-specific response and resolve gates remain independently controllable.
        for name in names {
            std::fs::write(dir.join(format!("{name}-ready")), "ready")?;
            std::fs::write(dir.join(format!("{name}-resolve-ready")), "ready")?;
        }
        let (mut app, callbacks, gate) = lsp::feature_app(
            dir,
            text,
            "completion-test",
            names,
            config,
            |name| {
                let server = ServerConfig::feature(name, "--completion", dir)
                    .arg("--request-log")
                    .arg(dir.join(format!("{name}-protocol.jsonl")));
                let server = if let Some(response_file) = response_file {
                    server.arg("--completion-result").arg(response_file)
                } else {
                    server
                };
                server
                    .arg("--response-gate")
                    .arg(dir.join(format!("{name}-ready")))
                    .arg("--resolve-gate")
                    .arg(dir.join(format!("{name}-resolve-ready")))
                    .arg("--resolve-log")
                    .arg(dir.join(format!("{name}-resolves.jsonl")))
            },
            |handlers, sender, config| {
                handlers.completions = CompletionHandler::new(sender, config);
            },
        )?;
        app.editor.set_mode(Mode::Insert);
        while completion::next_update(&mut app.editor).is_some() {}
        Ok(Self {
            app,
            callbacks,
            log: lsp::log_path(dir, "alpha"),
            response_gate,
            initialize_gate: gate,
            server_count: names.len(),
        })
    }

    async fn initialize(&mut self) -> anyhow::Result<()> {
        self.initialize_gate.release()?;
        lsp::initialize(&mut self.app, self.server_count).await
    }

    fn schedule(&self) {
        let (view, doc) = current_ref!(self.app.editor);
        self.app
            .editor
            .handlers()
            .completions
            .event(CompletionEvent::ManualTrigger {
                cursor: doc
                    .selection(view.id)
                    .primary()
                    .cursor(doc.text().slice(..)),
                doc: doc.id(),
                view: view.id,
            });
    }

    async fn trigger(&mut self) -> anyhow::Result<()> {
        self.schedule();
        self.start().await
    }

    async fn start(&mut self) -> anyhow::Result<()> {
        // A callback that resolves a previously accepted item can arrive
        // before the next request starts, without publishing an update.
        let mut next = Some(self.update().await?);
        while let Some(update) = next {
            self.app
                .handle_editor_event(EditorEvent::Completion(update))
                .await;
            next = completion::next_update(&mut self.app.editor);
        }
        Ok(())
    }

    async fn response(&mut self) -> anyhow::Result<EditorCallback> {
        let (_, callback) = tokio::time::timeout(Duration::from_secs(5), self.callbacks.recv())
            .await?
            .context("completion callback queue closed")?;
        Ok(callback)
    }

    async fn update(&mut self) -> anyhow::Result<CompletionUpdate> {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                self.response().await?(&mut self.app.editor);
                if let Some(update) = completion::next_update(&mut self.app.editor) {
                    return Ok(update);
                }
                // A reply queued before cancellation can legitimately publish nothing.
            }
        })
        .await
        .context("completion update missing")?
    }

    async fn items(&mut self) -> anyhow::Result<Vec<CompletionItem>> {
        match self.update().await?.apply(&mut self.app.editor) {
            Some(CompletionChange::Show { items, .. }) => Ok(items),
            _ => anyhow::bail!("expected completion items"),
        }
    }

    async fn completion_with_count(
        &mut self,
        count: usize,
    ) -> anyhow::Result<(Vec<CompletionItem>, completion::CompletionSession)> {
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut items = Vec::new();
            let mut session = None;
            loop {
                match self.update().await?.apply(&mut self.app.editor) {
                    Some(CompletionChange::Show {
                        items: initial,
                        session: shown,
                    }) => {
                        // Later providers can publish only after the initial menu is shown.
                        assert!(self.app.editor.begin_completion(&shown));
                        items = initial;
                        session = Some(shown);
                    }
                    Some(CompletionChange::Provider {
                        mut response,
                        is_incomplete,
                    }) => {
                        if is_incomplete {
                            items.retain(|item| item.provider() != response.provider());
                        }
                        response.take_items(&mut items);
                    }
                    // Cancellation and a new request can leave lifecycle updates or
                    // stale replies ahead of the next valid provider result.
                    Some(CompletionChange::Started | CompletionChange::Hide) | None => continue,
                    _ => anyhow::bail!("expected completion items"),
                }
                if items.len() == count {
                    return Ok((items, session.context("completion session missing")?));
                }
            }
        })
        .await
        .context("completion providers did not publish the expected items")?
    }

    async fn key(&mut self, key: &str) -> anyhow::Result<()> {
        #[cfg(not(windows))]
        let event = termina::event::Event::Key(tui::backend::native::adapt(
            ui_core::input::parse_macro(key)?[0],
        ));
        #[cfg(windows)]
        let event = crossterm::event::Event::Key(tui::backend::native::adapt(
            ui_core::input::parse_macro(key)?[0],
        ));
        self.app.handle_terminal_events(Ok(event)).await;
        Ok(())
    }

    fn text(&self) -> String {
        current_ref!(self.app.editor).1.text().to_string()
    }

    fn presentation_text(&self) -> String {
        let doc = current_ref!(self.app.editor).1;
        self.app
            .editor
            .completion_presentation(doc)
            .text()
            .to_string()
    }

    async fn show(&mut self) -> anyhow::Result<()> {
        self.trigger().await?;
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let update = self.update().await?;
                self.app
                    .handle_editor_event(EditorEvent::Completion(update))
                    .await;
                if completion::is_shown(&self.app.editor) {
                    return anyhow::Ok(());
                }
            }
        })
        .await??;
        Ok(())
    }
}

#[tokio::test]
async fn manual_completion_survives_a_saturated_callback_queue() -> anyhow::Result<()> {
    let (tx, mut callbacks) = mpsc::channel::<EditorCallback>(1);
    tx.try_send(Box::new(|_| ().into())).unwrap();
    let (attempts, mut started) = mpsc::unbounded_channel();
    let sender = super::helpers::callbacks::bounded_sender(&tx, move |blocking, callback| {
        assert!(
            !blocking,
            "completion must wait asynchronously for queue space"
        );
        attempts.send(()).unwrap();
        callback
    });
    let mut app = super::helpers::AppBuilder::new()
        .with_handler_setup(move |handlers, config| {
            handlers.completions = CompletionHandler::new(sender, config);
        })
        .build()?;
    app.editor.set_mode(Mode::Insert);
    while completion::next_update(&mut app.editor).is_some() {}
    let handler = &app.editor.handlers().completions;
    let (view, doc) = current_ref!(app.editor);
    let request = || CompletionEvent::ManualTrigger {
        cursor: 0,
        doc: doc.id(),
        view: view.id,
    };
    handler.event(request());
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), started.recv()).await?,
        Some(())
    );
    for _ in 0..256 {
        handler.event(request());
    }
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), started.recv()).await?,
        Some(())
    );
    // Typing in the same view keeps the manual request in flight.
    handler.event(CompletionEvent::AutoTrigger {
        cursor: 1,
        doc: doc.id(),
        view: view.id,
    });
    drop(callbacks.recv().await.unwrap());
    let last = tokio::time::timeout(Duration::from_secs(5), callbacks.recv())
        .await?
        .unwrap();
    last(&mut app.editor);
    assert!(completion::next_update(&mut app.editor).is_some());
    assert!(started.try_recv().is_err());

    let (view, doc) = current_ref!(app.editor);
    let handler = &app.editor.handlers().completions;
    handler.event(CompletionEvent::TriggerChar {
        cursor: 1,
        doc: doc.id(),
        view: view.id,
    });
    let stale = tokio::time::timeout(Duration::from_secs(5), callbacks.recv())
        .await?
        .unwrap();
    handler.event(CompletionEvent::DeleteText { cursor: 0 });
    stale(&mut app.editor);
    assert!(completion::next_update(&mut app.editor).is_none());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn shared_providers_preserve_protocol_ordering_and_incomplete_refresh() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 incomplete ap\n", &["alpha", "beta"]).await?;
    f.trigger().await?;
    let (items, _) = f.completion_with_count(4).await?;
    assert_eq!(items.len(), 4);
    for (priority, name) in [(0, "alpha"), (-1, "beta")] {
        let items: Vec<_> = items
            .iter()
            .filter(|item| item.provider_priority() == priority)
            .collect();
        assert_eq!(items[0].filter_text(), "apricot");
        assert_eq!(items[1].filter_text(), "apple");
        let requests = std::fs::read_to_string(dir.path().join(format!("{name}.jsonl")))?;
        let request: serde_json::Value = serde_json::from_str(requests.lines().last().unwrap())?;
        assert_eq!(request["position"]["character"], 16);
        assert_eq!(request["context"]["triggerKind"], 1);
    }
    completion::request_incomplete_completion_list(&mut f.app.editor);
    for _ in 0..2 {
        assert!(matches!(
            f.update().await?.apply(&mut f.app.editor),
            Some(CompletionChange::Provider {
                is_incomplete: true,
                ..
            })
        ));
    }
    let requests = std::fs::read_to_string(&f.log)?;
    let request: serde_json::Value = serde_json::from_str(requests.lines().last().unwrap())?;
    assert_eq!(request["context"]["triggerKind"], 3);
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn typing_survives_but_cancel_mode_rename_and_focus_reject_old_results() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 ap\n", &["alpha"]).await?;
    f.trigger().await?;
    let old = f.response().await?;
    f.key("p").await?;
    old(&mut f.app.editor);
    let update = completion::next_update(&mut f.app.editor).unwrap();
    assert!(matches!(
        update.apply(&mut f.app.editor),
        Some(CompletionChange::Show { .. })
    ));
    f.trigger().await?;
    let old = f.update().await?;
    f.app
        .editor
        .handlers()
        .completions
        .event(CompletionEvent::Cancel);
    assert!(old.apply(&mut f.app.editor).is_none());
    f.trigger().await?;
    let old = f.update().await?;
    f.app.editor.set_mode(Mode::Normal);
    assert!(old.apply(&mut f.app.editor).is_none());
    f.app.editor.set_mode(Mode::Insert);
    f.trigger().await?;
    let old = f.update().await?;
    f.app.editor.set_doc_path(
        current_ref!(f.app.editor).1.id(),
        &dir.path().join("renamed.completion-test"),
    );
    assert!(old.apply(&mut f.app.editor).is_none());
    f.trigger().await?;
    let old = f.update().await?;
    let doc = current_ref!(f.app.editor).1.id();
    f.app.editor.new_file(Action::Replace);
    f.app.editor.switch(doc, Action::Replace);
    assert!(old.apply(&mut f.app.editor).is_none());
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn editor_ownership_rejects_queued_work() -> anyhow::Result<()> {
    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir()?;
    let mut first = Fixture::new(a.path(), "😀 ap\n", &["alpha"]).await?;
    let mut second = Fixture::new(b.path(), "😀 ap\n", &["alpha"]).await?;
    first.trigger().await?;
    first.response().await?(&mut second.app.editor);
    assert!(completion::next_update(&mut second.app.editor).is_none());
    first.trigger().await?;
    let update = first.update().await?;
    assert!(update.apply(&mut second.app.editor).is_none());
    second.trigger().await?;
    assert_eq!(second.items().await?.len(), 2);
    assert!(first.app.close().await.is_empty());
    assert!(second.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn completion_preview_preserves_text_history_and_protocol_updates() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 ap\n", &["alpha"]).await?;
    f.show().await?;
    let before = current_ref!(f.app.editor).1.snapshot();
    f.key("<C-n>").await?;
    assert_eq!(f.presentation_text(), "😀 apricot\n");
    assert_eq!(f.text(), "😀 ap\n");
    assert_eq!(
        current_ref!(f.app.editor).1.snapshot().version(),
        before.version()
    );
    super::helpers::run_event_loop_until_idle(&mut f.app).await;
    let rendered: String = f
        .app
        .terminal_backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
    assert!(rendered.contains("apricot"));
    assert_eq!(f.text(), "😀 ap\n");
    f.key("<C-c>").await?;
    assert_eq!(f.text(), "😀 ap\n");
    f.show().await?;
    f.key("<C-n>").await?;
    f.key("<ret>").await?;
    assert_eq!(f.text(), "😀 apricot\n");
    f.key("<esc>").await?;
    f.key("u").await?;
    assert_eq!(f.text(), "😀 ap\n");
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn completion_command_applies_server_edits_and_keeps_insert_mode() -> anyhow::Result<()> {
    use serde_json::json;

    let dir = tempfile::tempdir()?;
    let response = dir.path().join("response.json");
    let position = json!({"line": 0, "character": 8});
    let range = json!({"start": position, "end": position});
    std::fs::write(
        &response,
        serde_json::to_vec(&json!([{
            "label": "LocalDate",
            "textEdit": {"newText": "", "insert": range, "replace": range},
            "command": {"title": "Apply Completion", "command": "fixture.complete", "arguments": [1]}
        }]))?,
    )?;
    let mut f = Fixture::uninitialized_with_response(
        dir.path(),
        "LocalDat\n",
        &["alpha"],
        test_config(),
        Some(&response),
    )?;
    f.initialize().await?;
    let protocol = dir.path().join("alpha-protocol.jsonl");

    f.show().await?;
    f.key("<C-n>").await?;
    assert_eq!(f.text(), "LocalDat\n");
    assert!(!lsp::read_log(&protocol)?
        .iter()
        .any(|message| message["method"] == "workspace/executeCommand"));
    f.key("<ret>").await?;
    let request = lsp::wait_message(&protocol, "workspace/executeCommand").await?;
    assert_eq!(request["params"]["command"], "fixture.complete");
    assert_eq!(request["params"]["arguments"], json!([1]));

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            f.app.editor.reset_idle_timer();
            super::helpers::run_event_loop_until_idle(&mut f.app).await;
            let messages = lsp::read_log(&protocol)?;
            if let Some(reply) = messages.iter().find(|msg| msg["id"] == "completion-cursor") {
                assert_eq!(reply["result"]["success"], true);
                assert_eq!(
                    messages
                        .iter()
                        .filter(|msg| msg["method"] == "workspace/executeCommand")
                        .count(),
                    1
                );
                return anyhow::Ok(());
            }
        }
    })
    .await
    .context("server cursor request did not complete")??;
    let expected = "import java.time.LocalDate\nLocalDate";
    assert_eq!(f.text(), format!("{expected}\n"));
    let (view, doc) = current_ref!(f.app.editor);
    assert_eq!(
        doc.selection(view.id)
            .primary()
            .cursor(doc.text().slice(..)),
        expected.len()
    );
    assert_eq!(f.app.editor.mode(), Mode::Insert);
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn accepted_completions_resolve_imports_without_blocking_typing_or_resurrecting_undo(
) -> anyhow::Result<()> {
    for action in ["typing", "undo", "close", "preview", "reload"] {
        let dir = tempfile::tempdir()?;
        let mut f = Fixture::new(dir.path(), "imports 😀 ap\n", &["alpha"]).await?;
        std::fs::remove_file(dir.path().join("alpha-resolve-ready"))?;
        f.show().await?;
        f.key("<C-n>").await?;
        f.key("<ret>").await?;
        assert_eq!(f.text(), "imports 😀 apricot\n");
        tokio::time::timeout(Duration::from_secs(10), async {
            while !dir.path().join("alpha-resolves.jsonl").exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        if action == "typing" {
            f.key("x").await?;
            assert_eq!(f.text(), "imports 😀 apricotx\n");
        }
        std::fs::write(dir.path().join("alpha-resolve-ready"), "ready")?;
        let callback = f.response().await?;
        if action == "preview" {
            f.key(" ").await?;
            f.show().await?;
            f.key("<C-n>").await?;
            assert_ne!(f.presentation_text(), "imports 😀 apricot \n");
        }
        if action == "undo" {
            f.key("<esc>").await?;
            f.key("u").await?;
            assert_eq!(f.text(), "imports 😀 ap\n");
        }
        if action == "reload" {
            let document = current_ref!(f.app.editor).1.id();
            f.app.editor.force_reload_document(document)?;
        }
        if action == "close" {
            let doc = current_ref!(f.app.editor).1.id();
            f.app.editor.new_file(Action::Replace);
            assert!(f.app.editor.close_document(doc, true).is_ok());
        }
        callback(&mut f.app.editor);
        match action {
            "typing" => {
                assert_eq!(f.text(), "use fruit;\nimports 😀 apricotx\n");
                f.key("<esc>").await?;
                f.key("u").await?;
                assert_eq!(f.text(), "imports 😀 ap\n");
            }
            "preview" => {
                assert_eq!(f.text(), "use fruit;\nimports 😀 apricot \n");
                assert!(!completion::is_active(&f.app.editor));
            }
            "undo" | "reload" => assert_eq!(f.text(), "imports 😀 ap\n"),
            "close" => assert!(!f.text().contains("use fruit")),
            _ => unreachable!(),
        }
        assert!(f.app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn resolved_imports_preserve_edited_snippet_placeholders() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "imports snippet ap\n", &["alpha"]).await?;
    std::fs::remove_file(dir.path().join("alpha-resolve-ready"))?;
    f.show().await?;
    f.key("<C-n>").await?;
    f.key("<ret>").await?;
    assert_eq!(f.text(), "imports snippet apricot(value)\n");
    f.key("x").await?;
    assert_eq!(f.text(), "imports snippet apricot(x)\n");
    std::fs::write(dir.path().join("alpha-resolve-ready"), "ready")?;
    f.response().await?(&mut f.app.editor);
    assert_eq!(f.text(), "use fruit;\nimports snippet apricot(x)\n");
    assert!(current_ref!(f.app.editor).1.active_snippet().is_some());
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn focus_change_restores_preview_in_original_document() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 ap\n", &["alpha"]).await?;
    f.show().await?;
    f.key("<C-n>").await?;
    let doc = current_ref!(f.app.editor).1.id();
    f.app.editor.new_file(Action::Replace);
    let scratch = f.text();
    let update = completion::next_update(&mut f.app.editor).unwrap();
    f.app
        .handle_editor_event(EditorEvent::Completion(update))
        .await;
    assert_eq!(
        f.app.editor.document(doc).unwrap().text().to_string(),
        "😀 ap\n"
    );
    assert_eq!(f.text(), scratch);
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_stale_response_does_not_hide_fresh_completions() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 ap\n", &["alpha"]).await?;
    f.trigger().await?;
    let stale = f.response().await?;
    f.trigger().await?;
    let fresh = f.response().await?;

    // Replay real replies in a fixed order after the new trigger invalidates the first.
    let stale: EditorCallback = Box::new(move |editor| {
        stale(editor);
        assert!(completion::next_update(editor).is_none());
        view::callbacks::CallbackOutcome::Redraw
    });
    let (sender, callbacks) = mpsc::unbounded_channel();
    assert!(sender.send((false, stale)).is_ok());
    assert!(sender.send((false, fresh)).is_ok());
    drop(sender);
    f.callbacks = callbacks;

    assert_eq!(f.items().await?.len(), 2);
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn canceled_inflight_requests_and_late_providers_keep_their_session() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 ap\n", &["alpha", "beta"]).await?;
    // Let alpha provide the initial list, then release beta after that menu exists.
    let beta_gate = dir.path().join("beta-ready");
    std::fs::remove_file(&beta_gate)?;
    f.show().await?;
    assert_eq!(
        f.app.editor.handlers().completions.active_completions.len(),
        1
    );
    std::fs::write(&beta_gate, "ready")?;
    let old = f.update().await?;
    f.key("<C-c>").await?;
    assert!(old.apply(&mut f.app.editor).is_none());
    // Hold a request after the server has received it, then cancel before its reply.
    std::fs::remove_file(&f.response_gate)?;
    f.schedule();
    assert!(matches!(
        f.update().await?.apply(&mut f.app.editor),
        Some(CompletionChange::Started)
    ));
    tokio::time::timeout(Duration::from_secs(5), async {
        while std::fs::read_to_string(&f.log)
            .unwrap_or_default()
            .lines()
            .count()
            < 2
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    f.app
        .editor
        .handlers()
        .completions
        .event(CompletionEvent::Cancel);
    f.trigger().await?;
    std::fs::write(&f.response_gate, "ready")?;
    let (items, _) = f.completion_with_count(4).await?;
    assert_eq!(items.len(), 4);
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn resolved_items_and_incomplete_refreshes_expire_with_the_menu() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 incomplete ap\n", &["alpha"]).await?;
    f.trigger().await?;
    let Some(CompletionChange::Show { mut items, session }) =
        f.update().await?.apply(&mut f.app.editor)
    else {
        panic!("expected completion items");
    };
    assert!(f.app.editor.begin_completion(&session));
    let mut resolver = completion::ResolveHandler::new();
    let CompletionItem::Lsp(item) = &mut items[0] else {
        panic!("expected LSP completion")
    };
    resolver.ensure_item_resolved(&mut f.app.editor, item);
    assert!(
        matches!(f.update().await?.apply(&mut f.app.editor), Some(CompletionChange::Resolved { item, .. }) if matches!(&*item, CompletionItem::Lsp(item) if item.resolved && item.item.documentation.is_some()))
    );
    completion::request_incomplete_completion_list(&mut f.app.editor);
    let old = f.update().await?;
    completion::request_incomplete_completion_list(&mut f.app.editor);
    assert!(old.apply(&mut f.app.editor).is_none());
    let old = f.update().await?;
    f.app.editor.dismiss_completions();
    assert!(old.apply(&mut f.app.editor).is_none());
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn shared_path_and_word_providers_work_without_lsp() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("apple.txt"), "")?;
    let text = "./ap\n";
    let mut f = Fixture::new(dir.path(), text, &[]).await?;
    let mut config = (*f.app.editor.config()).clone();
    config.lsp.enable = false;
    config.completion.path.enable = true;
    f.app
        .apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(config)));
    while completion::next_update(&mut f.app.editor).is_some() {}
    assert!(current_ref!(f.app.editor).1.path_completion_enabled());
    assert_eq!(f.app.editor.mode(), Mode::Insert);
    f.trigger().await?;
    assert!(f
        .items()
        .await
        .context("path provider")?
        .iter()
        .any(|item| item.filter_text() == "apple.txt"));
    let mut config = (*f.app.editor.config()).clone();
    config.completion.word.enable = true;
    config.completion.path.enable = false;
    f.app
        .apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(config)));
    let path = dir.path().join("words.completion-test");
    std::fs::write(&path, "apple apricot ap\n")?;
    f.app.editor.open(&path, Action::Replace)?;
    f.app.editor.set_mode(Mode::Insert);
    let (view, doc) = current!(f.app.editor);
    doc.set_selection(view.id, Selection::point(doc.text().len_chars() - 1));
    while completion::next_update(&mut f.app.editor).is_some() {}
    tokio::time::timeout(Duration::from_secs(5), async {
        while f.app.editor.handlers().word_index().matches("ap").len() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .context("word indexing")?;
    f.trigger().await?;
    let items = f.items().await.context("word provider")?;
    assert!(items.iter().any(|item| item.filter_text() == "apple"));
    assert!(items.iter().any(|item| item.filter_text() == "apricot"));
    assert!(items.iter().all(|item| item.filter_text() != "ap"));
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn automatic_triggers_and_configuration_changes_keep_request_lifetimes() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 ap.\n", &["alpha"]).await?;
    let mut config = (*f.app.editor.config()).clone();
    config.completion.auto_trigger = true;
    f.app
        .apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(config)));
    completion::trigger_auto_completion(&f.app.editor, true);
    f.start().await?;
    let update = f.update().await?;
    let requests = std::fs::read_to_string(&f.log)?;
    let request: serde_json::Value = serde_json::from_str(requests.lines().last().unwrap())?;
    assert_eq!(request["context"]["triggerKind"], 2);
    assert_eq!(request["context"]["triggerCharacter"], ".");
    let mut config = (*f.app.editor.config()).clone();
    config.completion.auto_trigger = false;
    f.app
        .apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(config)));
    assert!(update.apply(&mut f.app.editor).is_none());
    while completion::next_update(&mut f.app.editor).is_some() {}
    f.trigger().await?;
    assert_eq!(f.items().await?.len(), 2);
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_insert_repeat_uses_the_original_request_savepoint() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "ap\nap\n", &["alpha"]).await?;
    f.app.editor.set_mode(Mode::Normal);
    let (view, doc) = current!(f.app.editor);
    doc.set_selection(view.id, Selection::point(1));
    f.key("a").await?;
    f.show().await?;
    f.key("<C-n>").await?;
    f.key("<ret>").await?;
    f.key("<esc>").await?;
    assert_eq!(f.text(), "apricot\nap\n");
    let (view, doc) = current!(f.app.editor);
    doc.set_selection(view.id, Selection::point(9));
    f.key(".").await?;
    assert_eq!(f.text(), "apricot\napricot\n");
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn component_keymaps_completion_acceptance_does_not_synthesize_remapped_enter(
) -> anyhow::Result<()> {
    use term::config::{Config, ConfigLoadError};

    let dir = tempfile::tempdir()?;
    let mut config = test_config();
    config.component_keys = Config::load(
        Ok(&"[keys.menu]\nret = 'no_op'\nC-j = 'move_down'\nC-space = 'accept'".into()),
        Err(ConfigLoadError::default()),
    )
    .unwrap()
    .component_keys;
    let mut f = Fixture::uninitialized_with_config(dir.path(), "😀 ap\n", &["alpha"], config)?;
    f.initialize().await?;
    f.show().await?;
    f.key("<C-j>").await?;
    assert_eq!(f.presentation_text(), "😀 apricot\n");
    f.key("<ret>").await?;
    assert_eq!(f.presentation_text(), "😀 apricot\n");
    // A character passing through the menu accepts the preview before editing.
    // Acceptance used to send a fake Enter, which is now disabled by this config.
    f.key("x").await?;
    assert_eq!(f.text(), "😀 apricotx\n");
    assert!(!completion::is_active(&f.app.editor));
    f.key("<esc>").await?;
    f.key("u").await?;
    assert_eq!(f.text(), "😀 ap\n");
    f.key("i").await?;
    f.show().await?;
    f.key("<C-j>").await?;
    f.key("<C-space>").await?;
    assert_eq!(f.text(), "😀 apricot\n");
    assert!(!completion::is_active(&f.app.editor));
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_snippet_completions_preserve_typing_and_existing_previews() -> anyhow::Result<()> {
    use lsp_client::lsp as protocol;

    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 ap\n", &["alpha"]).await?;
    f.trigger().await?;
    let Some(CompletionChange::Show { items, session }) =
        f.update().await?.apply(&mut f.app.editor)
    else {
        anyhow::bail!("expected completion session");
    };
    let CompletionItem::Lsp(item) = &items[0] else {
        anyhow::bail!("expected language-server completion");
    };
    let mut bad_snippet = item.clone();
    bad_snippet.item.insert_text_format = Some(protocol::InsertTextFormat::SNIPPET);
    bad_snippet.item.text_edit = Some(protocol::CompletionTextEdit::Edit(protocol::TextEdit {
        range: protocol::Range::new(protocol::Position::new(0, 3), protocol::Position::new(0, 5)),
        new_text: String::new(),
    }));
    let item = CompletionItem::Lsp(bad_snippet);
    f.key("p").await?;
    assert_eq!(f.text(), "😀 app\n");
    for preview in [false, true] {
        if preview {
            assert!(f
                .app
                .editor
                .preview_completion(&session, &items[0])
                .unwrap());
        }
        let before = f.text();
        let version = current_ref!(f.app.editor).1.version();
        assert!(!f.app.editor.preview_completion(&session, &item).unwrap());
        assert!(!f.app.editor.accept_completion(&session, &item).unwrap());
        assert_eq!(f.text(), before);
        assert_eq!(current_ref!(f.app.editor).1.version(), version);
    }
    assert!(f.app.editor.finish_completion().is_none());
    assert_eq!(f.text(), "😀 app\n");
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn accepting_a_trigger_character_preserves_the_next_completion_request() -> anyhow::Result<()>
{
    use lsp_client::lsp as protocol;

    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 ap\n", &["alpha"]).await?;
    f.trigger().await?;
    let Some(CompletionChange::Show { items, session }) =
        f.update().await?.apply(&mut f.app.editor)
    else {
        anyhow::bail!("expected completion session");
    };
    let mut item = items[0].clone();
    let CompletionItem::Lsp(lsp_item) = &mut item else {
        anyhow::bail!("expected language-server completion");
    };
    lsp_item.item.text_edit = Some(protocol::CompletionTextEdit::Edit(protocol::TextEdit {
        range: protocol::Range::new(protocol::Position::new(0, 3), protocol::Position::new(0, 5)),
        new_text: "apricot.".into(),
    }));
    let mut config = (*f.app.editor.config()).clone();
    config.completion.auto_trigger = true;
    f.app
        .apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(config)));
    assert!(f.app.editor.accept_completion(&session, &item).unwrap());
    assert!(f.app.editor.finish_completion().is_some());
    assert_eq!(f.text(), "😀 apricot.\n");
    f.start().await?;
    assert!(matches!(
        f.update().await?.apply(&mut f.app.editor),
        Some(CompletionChange::Show { .. })
    ));
    let requests = std::fs::read_to_string(&f.log)?;
    let request: serde_json::Value = serde_json::from_str(requests.lines().last().unwrap())?;
    assert_eq!(request["context"]["triggerKind"], 2);
    assert_eq!(request["context"]["triggerCharacter"], ".");
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn postfix_snippet_previews_switch_cancel_accept_and_undo() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let original = "// postfix\n/* 😀 */ x.f\n";
    let mut f = Fixture::new(dir.path(), original, &["alpha"]).await?;
    f.show().await?;
    f.key("<tab>").await?;
    assert_eq!(
        f.presentation_text(),
        "// postfix\n/* 😀 */ for i := range x {\n\t\n}\n"
    );
    f.key("<tab>").await?;
    let expanded = "// postfix\n/* 😀 */ for i, v := range x {\n\t\n}\n";
    assert_eq!(f.presentation_text(), expanded);
    assert_eq!(f.text(), original);
    f.key("<C-c>").await?;
    assert_eq!(f.text(), original);
    assert!(current_ref!(f.app.editor).1.active_snippet().is_none());

    f.show().await?;
    f.key("<tab>").await?;
    f.key("<tab>").await?;
    f.key("<ret>").await?;
    assert_eq!(f.text(), expanded);
    // The receiver deletion must move snippet placeholders along with the text.
    for key in ["i", "d", "x"] {
        f.key(key).await?;
    }
    assert_eq!(f.text(), expanded.replace("for i,", "for idx,"));
    f.key("<tab>").await?;
    for key in ["v", "a", "l", "u", "e"] {
        f.key(key).await?;
    }
    assert_eq!(f.text(), expanded.replace("for i, v", "for idx, value"));
    f.key("<esc>").await?;
    f.key("u").await?;
    assert_eq!(f.text(), original);
    f.key("U").await?;
    assert_eq!(f.text(), expanded.replace("for i, v", "for idx, value"));
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn postfix_snippets_accept_without_preview_and_preserve_typing_on_cancel(
) -> anyhow::Result<()> {
    for preview in [false, true] {
        let dir = tempfile::tempdir()?;
        let original = "// postfix\nx.f\n";
        let mut config = test_config();
        config.editor.completion.preview_insert = preview;
        let mut f = Fixture::uninitialized_with_config(dir.path(), original, &["alpha"], config)?;
        f.initialize().await?;
        f.show().await?;
        // Preserve input typed since the completion request when dismissing a preview.
        f.key("o").await?;
        f.key("<tab>").await?;
        f.key("<C-c>").await?;
        assert_eq!(f.text(), "// postfix\nx.fo\n");
        f.show().await?;
        f.key("<tab>").await?;
        f.key("<ret>").await?;
        assert_eq!(f.text(), "// postfix\nfor i := range x {\n\t\n}\n");
        f.key("<esc>").await?;
        f.key("u").await?;
        assert_eq!(f.text(), "// postfix\nx.fo\n");
        assert!(current_ref!(f.app.editor).1.active_snippet().is_none());
        assert!(f.app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn repeating_postfix_snippets_preserves_receiver_edits_tabstops_and_undo(
) -> anyhow::Result<()> {
    for ending in ["\n", "\r\n"] {
        let dir = tempfile::tempdir()?;
        let prefix = format!("// postfix{ending}");
        let line = format!("/* 😀 */ x.f{ending}");
        let original = format!("{prefix}{line}{line}");
        let expanded = "/* 😀 */ for idx, value := range x {\n\t\n}\n".replace('\n', ending);
        let mut f = Fixture::new(dir.path(), &original, &["alpha"]).await?;
        f.app.editor.set_mode(Mode::Normal);
        let (view, doc) = current!(f.app.editor);
        doc.set_selection(
            view.id,
            Selection::point(original.chars().count() - ending.chars().count() - 1),
        );
        f.key("a").await?;
        f.show().await?;
        f.key("<tab>").await?;
        f.key("<tab>").await?;
        f.key("<ret>").await?;
        for key in ["i", "d", "x", "<tab>", "v", "a", "l", "u", "e"] {
            f.key(key).await?;
        }
        f.key("<esc>").await?;
        assert_eq!(f.text(), format!("{prefix}{line}{expanded}"));
        let (view, doc) = current!(f.app.editor);
        let cursor = original[..original.find("x.f").unwrap() + 2]
            .chars()
            .count();
        doc.set_selection(view.id, Selection::point(cursor));
        f.key(".").await?;
        assert_eq!(f.text(), format!("{prefix}{expanded}{expanded}"));
        f.key("u").await?;
        assert_eq!(f.text(), format!("{prefix}{line}{expanded}"));
        assert!(current_ref!(f.app.editor).1.active_snippet().is_none());
        f.key("U").await?;
        assert_eq!(f.text(), format!("{prefix}{expanded}{expanded}"));
        assert!(f.app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn completion_popup_and_documentation_share_the_live_border_override() -> anyhow::Result<()> {
    use editor_config::{BorderStyle, BorderStyleOverride};
    use term::{
        compositor::{Component, Context},
        job::Jobs,
        ui::Completion,
    };
    use tui::buffer::Buffer;
    use view::graphics::Rect;

    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "ap\n", &["alpha"]).await?;
    f.trigger().await?;
    let (mut items, session) = f.completion_with_count(2).await?;
    for item in &mut items {
        if let CompletionItem::Lsp(item) = item {
            item.item.detail = None;
            item.item.documentation = Some(lsp_client::lsp::Documentation::String(
                "completion documentation".into(),
            ));
            item.resolved = true;
        }
    }
    let mut config = test_config();
    config.editor.completion.preview_insert = false;
    f.app
        .apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(
            config.editor.clone(),
        )));
    let mut completion = Completion::new(&f.app.editor, items, session);
    let viewport = Rect::new(0, 0, 120, 40);
    let area = completion.area(viewport, &f.app.editor);
    let mut jobs = Jobs::new();
    let (updates, _receiver) = mpsc::unbounded_channel();
    let mut selected = false;
    for (global, preference, corner) in [
        (
            BorderStyle::Rounded,
            BorderStyleOverride::Style(BorderStyle::None),
            " ",
        ),
        (
            BorderStyle::None,
            BorderStyleOverride::Style(BorderStyle::Double),
            "╔",
        ),
        (BorderStyle::Rounded, BorderStyleOverride::Inherit, "╭"),
    ] {
        config.editor.border_style = global;
        config.editor.completion.border_style = preference;
        f.app
            .apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(
                config.editor.clone(),
            )));
        let mut buffer = Buffer::empty(viewport);
        let mut cx = Context {
            config: term::config::Context {
                current: &config,
                updates: &updates,
            },
            editor: &mut f.app.editor,
            interaction: &mut f.app.interaction,
            scroll: None,
            jobs: &mut jobs,
            image_picker: None,
            is_cursor_owner: false,
        };
        if !selected {
            completion.handle_event(&ui_core::input::Event::Key("down".parse()?), &mut cx);
            selected = true;
        }
        completion.update_and_render(viewport, &mut buffer, &mut cx);
        assert_eq!(completion.area(viewport, &f.app.editor), area);
        assert_eq!(buffer[(area.x, area.y)].symbol(), corner);
        assert_eq!(buffer[(area.right(), area.y)].symbol(), corner);
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(text.contains("completion documentation"));
        if corner == " " {
            assert!(!text.contains(['╭', '╮', '╰', '╯', '─', '│', '═', '║']));
        }
    }
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn label_details_preserve_filtering_preselection_and_insert_text() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let response = dir.path().join("response.json");
    std::fs::write(
        &response,
        serde_json::to_vec(&serde_json::json!([
            {"label":"print", "insertText":"print()"},
            {"label":"打印", "filterText":"pr", "insertText":"print(value)", "preselect":true,
                "labelDetails":{"detail":"(值: 字符串)","description":"工具::print"}}
        ]))?,
    )?;
    let mut f = Fixture::uninitialized_with_response(
        dir.path(),
        "pr\n",
        &["alpha"],
        test_config(),
        Some(&response),
    )?;
    f.initialize().await?;
    let protocol = lsp::read_log(&dir.path().join("alpha-protocol.jsonl"))?;
    let capabilities = &protocol
        .iter()
        .find(|message| message["method"] == "initialize")
        .unwrap()["params"]["capabilities"]["textDocument"]["completion"];
    assert_eq!(capabilities["completionItem"]["labelDetailsSupport"], true);
    assert_eq!(capabilities["completionItem"]["preselectSupport"], true);
    assert_eq!(capabilities["contextSupport"], true);

    f.show().await?;
    f.key("<tab>").await?;
    assert_eq!(f.presentation_text(), "print(value)\n");
    assert_eq!(f.text(), "pr\n");
    f.key("<ret>").await?;
    assert_eq!(f.text(), "print(value)\n");
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn list_defaults_feed_preview_acceptance_and_resolution() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let response = dir.path().join("response.json");
    std::fs::write(
        &response,
        serde_json::to_vec(&serde_json::json!({
            "isIncomplete":false,
            "itemDefaults":{"editRange":{"start":{"line":0,"character":3},"end":{"line":0,"character":5}},
                "insertTextFormat":2,"data":{"provider":"alpha","nested":{"old":1}}},
            "applyKind":{"data":2},
            "items":[{"label":"apple", "textEditText":"apple(${1:value})$0", "data":{"nested":{"new":2}}}]
        }))?,
    )?;
    let mut f = Fixture::uninitialized_with_response(
        dir.path(),
        "😀 ap\n",
        &["alpha"],
        test_config(),
        Some(&response),
    )?;
    f.initialize().await?;
    f.trigger().await?;
    let (mut items, session) = f.completion_with_count(1).await?;
    let CompletionItem::Lsp(item) = &mut items[0] else {
        panic!("LSP item")
    };
    let expected = serde_json::json!({"provider":"alpha","nested":{"new":2}});
    assert_eq!(item.item.data, Some(expected.clone()));
    let mut resolver = completion::ResolveHandler::new();
    resolver.ensure_item_resolved(&mut f.app.editor, item);
    assert!(matches!(
        f.update().await?.apply(&mut f.app.editor),
        Some(CompletionChange::Resolved { .. })
    ));
    let resolves = lsp::read_log(&dir.path().join("alpha-resolves.jsonl"))?;
    assert_eq!(resolves[0]["data"], expected);
    f.app.editor.preview_completion(&session, &items[0])?;
    assert_eq!(f.presentation_text(), "😀 apple(value)\n");
    assert_eq!(f.text(), "😀 ap\n");
    assert!(f.app.editor.accept_completion(&session, &items[0])?);
    assert_eq!(f.text(), "😀 apple(value)\n");
    assert!(current_ref!(f.app.editor).1.active_snippet().is_some());
    f.key("x").await?;
    assert_eq!(f.text(), "😀 apple(x)\n");
    let protocol = lsp::read_log(&dir.path().join("alpha-protocol.jsonl"))?;
    let caps = &protocol
        .iter()
        .find(|m| m["method"] == "initialize")
        .unwrap()["params"]["capabilities"]["textDocument"]["completion"];
    assert_eq!(caps["completionList"]["applyKindSupport"], true);
    assert_eq!(
        caps["completionList"]["itemDefaults"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn default_commit_characters_accept_then_type_once() -> anyhow::Result<()> {
    for (apply, explicit, key, commits) in [
        (2, serde_json::json!([";"]), ".", true),
        (2, serde_json::json!([";"]), ";", true),
    ] {
        let dir = tempfile::tempdir()?;
        let response = dir.path().join("response.json");
        std::fs::write(
            &response,
            serde_json::to_vec(&serde_json::json!({
                "isIncomplete":false,"itemDefaults":{"commitCharacters":["."]},
                "applyKind":{"commitCharacters":apply},"items":[{"label":"apple","commitCharacters":explicit}]
            }))?,
        )?;
        let mut config = test_config();
        config.editor.completion.preview_insert = false;
        let mut f = Fixture::uninitialized_with_response(
            dir.path(),
            "ap\n",
            &["alpha"],
            config,
            Some(&response),
        )?;
        f.initialize().await?;
        f.show().await?;
        f.key("<C-n>").await?;
        f.key(key).await?;
        assert_eq!(
            f.text(),
            format!("{}{key}\n", if commits { "apple" } else { "ap" })
        );
        f.key("<esc>").await?;
        f.key("u").await?;
        assert_eq!(f.text(), "ap\n");
        f.key("U").await?;
        assert_eq!(f.text(), format!("apple{key}\n"));
        assert!(f.app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn default_insert_text_modes_preserve_or_adjust_multiline_indentation() -> anyhow::Result<()>
{
    for format in [1, 2] {
        for mode in [1, 2] {
            let dir = tempfile::tempdir()?;
            let response = dir.path().join("response.json");
            let body = if format == 2 {
                "apple(${1:value})\nnext$0"
            } else {
                "apple($literal)\nnext"
            };
            std::fs::write(
                &response,
                serde_json::to_vec(&serde_json::json!({
                    "isIncomplete":false,"itemDefaults":{"insertTextMode":mode,"insertTextFormat":format},
                    "items":[{"label":"apple","insertText":body}]
                }))?,
            )?;
            let mut f = Fixture::uninitialized_with_response(
                dir.path(),
                "  ap\n",
                &["alpha"],
                test_config(),
                Some(&response),
            )?;
            f.initialize().await?;
            f.show().await?;
            f.key("<C-n>").await?;
            f.key("<ret>").await?;
            let body = if format == 2 {
                "apple(value)"
            } else {
                "apple($literal)"
            };
            assert_eq!(
                f.text(),
                format!("  {body}\n{}next\n", if mode == 2 { "  " } else { "" })
            );
            assert_eq!(
                current_ref!(f.app.editor).1.active_snippet().is_some(),
                format == 2
            );
            assert!(f.app.close().await.is_empty());
        }
    }
    Ok(())
}
