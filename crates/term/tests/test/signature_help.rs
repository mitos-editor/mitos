use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context as _;
use editor_core::{Selection, Transaction};
use term::{application::TestApplication, ui::lsp::signature_help::SignatureHelp};
use tokio::sync::mpsc;
use view::{
    callbacks::EditorCallback,
    current, current_ref,
    document::Mode,
    editor::{Action, EditorEvent},
    features::signature_help::{
        self, SignatureHelpChange, SignatureHelpHandler, SignatureHelpInvoked, SignatureHelpUpdate,
    },
};

use super::helpers::lsp::{self, Gate, ServerConfig};
use super::helpers::{keys, run_event_loop_until_idle, screen, test_config};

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
        let response_gate = dir.join("respond-ready");
        std::fs::write(&response_gate, "ready")?;
        let mut config = test_config();
        config.editor.lsp.signature_help.auto_trigger = true;
        let (app, callbacks, gate) = lsp::feature_app(
            dir,
            text,
            "signature-test",
            names,
            config,
            |name| {
                ServerConfig::feature(name, "--signature-help", dir)
                    .arg("--response-gate")
                    .arg(&response_gate)
            },
            |handlers, sender, _| {
                handlers.signature_hints =
                    SignatureHelpHandler::new(sender, handlers.presentation_inbox().clone());
            },
        )?;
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

    fn trigger(&self, invoked: SignatureHelpInvoked) {
        self.app
            .editor
            .handlers()
            .signature_hints
            .trigger(&self.app.editor, invoked);
    }

    async fn next(&mut self) -> anyhow::Result<EditorCallback> {
        let (blocking, callback) =
            tokio::time::timeout(Duration::from_secs(5), self.callbacks.recv())
                .await?
                .context("signature callback queue closed")?;
        assert!(!blocking, "signature delivery must await queue capacity");
        Ok(callback)
    }

    async fn response(&mut self) -> anyhow::Result<EditorCallback> {
        // Start the request and let the test choose when to apply the reply.
        self.next().await?(&mut self.app.editor);
        self.next().await
    }

    async fn update(&mut self) -> anyhow::Result<SignatureHelpUpdate> {
        self.response().await?(&mut self.app.editor);
        signature_help::next_update(&self.app.editor).context("signature update missing")
    }

    fn take_change(&self) -> Option<SignatureHelpChange> {
        signature_help::next_update(&self.app.editor)
            .and_then(|update| update.resolve(&self.app.editor))
    }

    async fn label(&mut self) -> anyhow::Result<String> {
        self.response().await?(&mut self.app.editor);
        self.take_label()
    }

    fn take_label(&self) -> anyhow::Result<String> {
        match self.take_change() {
            Some(SignatureHelpChange::Show(response)) => {
                let label = response.signatures[0].label.clone();
                self.app
                    .editor
                    .handlers()
                    .signature_hints
                    .set_active_help(Some(response));
                Ok(label)
            }
            _ => anyhow::bail!("expected signatures"),
        }
    }

    fn select(&mut self, cursor: usize) {
        let (view, doc) = current!(self.app.editor);
        doc.set_selection(view.id, Selection::point(cursor));
    }

    fn edit(&mut self, text: &str) {
        let (view, doc) = current!(self.app.editor);
        let transaction = Transaction::change(
            doc.text(),
            [(0, doc.text().len_chars(), Some(text.into()))].into_iter(),
        );
        view::editing::apply(doc, &transaction, view.id).unwrap();
    }

    fn automatic(&mut self, enabled: bool) {
        let mut config = (*self.app.editor.config()).clone();
        config.lsp.signature_help.auto_trigger = enabled;
        self.app
            .apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(config)));
    }

    async fn popup_selection(&mut self) -> anyhow::Result<Option<usize>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.app
            .job_sender()
            .send(move |compositor, _| {
                let selection = SignatureHelp::visible_popup(compositor)
                    .map(|popup| popup.contents().active_signature());
                let _ = tx.send(selection);
            })
            .await;
        self.app.editor.reset_idle_timer();
        tokio::time::timeout(
            Duration::from_secs(5),
            run_event_loop_until_idle(&mut self.app),
        )
        .await?;
        Ok(rx.await?)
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
}

#[tokio::test]
async fn the_last_manual_request_survives_a_saturated_callback_queue() -> anyhow::Result<()> {
    let (tx, mut rx) = mpsc::channel::<EditorCallback>(1);
    tx.try_send(Box::new(|_| ().into())).unwrap();
    let (attempts, mut started) = mpsc::unbounded_channel();
    let sender = super::helpers::callbacks::bounded_sender(&tx, move |blocking, callback| {
        attempts.send(blocking).unwrap();
        callback
    });
    let mut app = super::helpers::AppBuilder::new()
        .with_handler_setup(move |handlers, _| {
            handlers.signature_hints =
                SignatureHelpHandler::new(sender, handlers.presentation_inbox().clone());
        })
        .build()?;
    app.editor.clear_status();
    let handler = &app.editor.handlers().signature_hints;
    handler.trigger(&app.editor, SignatureHelpInvoked::Manual);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), started.recv()).await?,
        Some(false)
    );
    for _ in 0..256 {
        handler.trigger(&app.editor, SignatureHelpInvoked::Manual);
    }
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), started.recv()).await?,
        Some(false)
    );
    drop(rx.recv().await.unwrap());
    let last = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await?
        .unwrap();
    last(&mut app.editor);
    assert_eq!(
        app.editor.get_status().unwrap().0.as_ref(),
        "No configured language server supports signature-help",
    );
    assert!(started.try_recv().is_err());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn signature_help_renders_documentation_when_enabled() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "call(\n", &["alpha"]).await?;

    for enabled in [false, true] {
        let mut config = (*f.app.editor.config()).clone();
        config.lsp.signature_help.show_documentation = enabled;
        f.app
            .apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(config)));
        f.trigger(SignatureHelpInvoked::Manual);
        f.response().await?(&mut f.app.editor);
        keys(&mut f.app, "").await?;

        let rendered = screen(&f.app);
        assert!(rendered.contains("alpha: call("));
        assert_eq!(rendered.contains("first signature"), enabled);
    }

    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn manual_and_automatic_requests_preserve_protocol_and_provider_selection(
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 call(\n", &["alpha", "beta"]).await?;
    f.automatic(false);
    f.trigger(SignatureHelpInvoked::Manual);
    assert_eq!(f.label().await?, "alpha: 😀 call(");
    let request: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&f.log)?.lines().last().unwrap())?;
    assert_eq!(request["position"]["character"], 8);
    assert_eq!(request["context"]["triggerKind"], 1);
    assert_eq!(request["context"]["isRetrigger"], false);
    assert!(request["context"].get("activeSignatureHelp").is_none());
    assert!(std::fs::read_to_string(dir.path().join("beta.jsonl"))?.is_empty());
    f.trigger(SignatureHelpInvoked::Automatic);
    assert!(
        tokio::time::timeout(Duration::from_millis(180), f.callbacks.recv())
            .await
            .is_err()
    );
    f.automatic(true);
    f.app.editor.set_mode(Mode::Insert);
    let triggered = tokio::time::Instant::now();
    signature_help::post_insert_char(&f.app.editor);
    let callback = f.next().await?;
    assert!(triggered.elapsed() >= Duration::from_millis(120));
    callback(&mut f.app.editor);
    f.next().await?(&mut f.app.editor);
    assert_eq!(f.take_label()?, "alpha: 😀 call(");
    let request: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&f.log)?.lines().last().unwrap())?;
    assert_eq!(request["context"]["triggerKind"], 2);
    assert_eq!(request["context"]["triggerCharacter"], "(");
    assert_eq!(request["context"]["isRetrigger"], true);
    f.select(3);
    assert_eq!(f.label().await?, "alpha: 😀 call(");
    let request: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&f.log)?.lines().last().unwrap())?;
    assert_eq!(request["context"]["triggerKind"], 3);
    assert!(request["context"].get("triggerCharacter").is_none());
    assert_eq!(
        request["context"]["activeSignatureHelp"]["activeSignature"],
        0
    );
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn retrigger_characters_require_active_help_and_preserve_the_selected_overload(
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "call)\n", &["alpha"]).await?;
    f.app.editor.set_mode(Mode::Insert);
    f.select(5);
    f.app.editor.handlers().signature_hints.cancel();
    signature_help::post_insert_char(&f.app.editor);
    assert!(
        tokio::time::timeout(Duration::from_millis(180), f.callbacks.recv())
            .await
            .is_err()
    );
    f.trigger(SignatureHelpInvoked::Manual);
    f.label().await?;
    f.app
        .editor
        .handlers()
        .signature_hints
        .set_active_signature(1);
    signature_help::post_insert_char(&f.app.editor);
    f.label().await?;
    let request: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&f.log)?.lines().last().unwrap())?;
    assert_eq!(request["context"]["triggerKind"], 2);
    assert_eq!(request["context"]["triggerCharacter"], ")");
    assert_eq!(request["context"]["isRetrigger"], true);
    assert_eq!(
        request["context"]["activeSignatureHelp"]["activeSignature"],
        1
    );
    f.app.editor.handlers().signature_hints.cancel();
    f.trigger(SignatureHelpInvoked::Manual);
    f.label().await?;
    let request: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&f.log)?.lines().last().unwrap())?;
    assert_eq!(request["context"]["isRetrigger"], false);
    assert!(request["context"].get("activeSignatureHelp").is_none());
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn unpresented_signature_results_preserve_the_visible_retrigger_context() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "call(\n", &["alpha"]).await?;
    f.trigger(SignatureHelpInvoked::Manual);
    assert!(matches!(
        f.update().await?.resolve(&f.app.editor),
        Some(SignatureHelpChange::Show(_))
    ));
    f.trigger(SignatureHelpInvoked::Manual);
    f.label().await?;
    let request: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&f.log)?.lines().last().unwrap())?;
    assert_eq!(request["context"]["isRetrigger"], false);
    f.app
        .editor
        .handlers()
        .signature_hints
        .set_active_signature(1);
    f.edit("replacement(\n");
    f.trigger(SignatureHelpInvoked::Manual);
    // The terminal can suppress this update when it would overlap the completion menu.
    assert!(matches!(
        f.update().await?.resolve(&f.app.editor),
        Some(SignatureHelpChange::Show(_))
    ));
    f.trigger(SignatureHelpInvoked::Manual);
    f.label().await?;
    let request: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&f.log)?.lines().last().unwrap())?;
    assert_eq!(
        request["context"]["activeSignatureHelp"]["signatures"][0]["label"],
        "alpha: call("
    );
    assert_eq!(
        request["context"]["activeSignatureHelp"]["activeSignature"],
        1
    );
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_responses_reject_edits_selection_renames_and_closed_documents() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 call(\n", &["alpha"]).await?;
    f.app.editor.set_mode(Mode::Insert);
    f.trigger(SignatureHelpInvoked::Manual);
    let old = f.response().await?;
    f.select(3);
    f.select(7);
    old(&mut f.app.editor);
    assert!(f.take_change().is_none());
    let old = f.response().await?;
    f.edit("😀 edited(\n");
    old(&mut f.app.editor);
    assert!(f.take_change().is_none());
    let old = f.response().await?;
    f.app.editor.set_doc_path(
        current_ref!(f.app.editor).1.id(),
        &dir.path().join("renamed.signature-test"),
    );
    assert!(matches!(f.take_change(), Some(SignatureHelpChange::Hide)));
    old(&mut f.app.editor);
    assert!(f.take_change().is_none());
    f.trigger(SignatureHelpInvoked::Manual);
    let old = f.response().await?;
    let id = current_ref!(f.app.editor).1.id();
    assert!(f.app.editor.close_document(id, true).is_ok());
    old(&mut f.app.editor);
    assert!(matches!(f.take_change(), Some(SignatureHelpChange::Hide)));
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn newer_requests_mode_configuration_and_focus_invalidate_presentation() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 call(\n", &["alpha"]).await?;
    f.trigger(SignatureHelpInvoked::Manual);
    let old = f.response().await?;
    f.trigger(SignatureHelpInvoked::Manual);
    old(&mut f.app.editor);
    assert!(f.take_change().is_none());
    let update = f.update().await?;
    f.app.editor.set_mode(Mode::Normal);
    f.app.editor.set_mode(Mode::Insert);
    assert!(update.resolve(&f.app.editor).is_none());
    f.trigger(SignatureHelpInvoked::Automatic);
    let update = f.update().await?;
    f.automatic(false);
    f.automatic(true);
    assert!(update.resolve(&f.app.editor).is_none());
    f.trigger(SignatureHelpInvoked::Manual);
    let update = f.update().await?;
    let id = current_ref!(f.app.editor).1.id();
    f.app.editor.new_file(Action::Replace);
    assert!(matches!(f.take_change(), Some(SignatureHelpChange::Hide)));
    f.app.editor.switch(id, Action::Replace);
    assert!(update.resolve(&f.app.editor).is_none());
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn simultaneous_editors_own_triggers_callbacks_and_updates() -> anyhow::Result<()> {
    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir()?;
    let mut first = Fixture::new(a.path(), "😀 first(\n", &["alpha"]).await?;
    let mut second = Fixture::new(b.path(), "😀 second(\n", &["alpha"]).await?;
    assert_eq!(
        current_ref!(first.app.editor).1.id(),
        current_ref!(second.app.editor).1.id()
    );
    first.trigger(SignatureHelpInvoked::Manual);
    let wrong = first.response().await?;
    wrong(&mut second.app.editor);
    assert!(second.take_change().is_none());
    first.trigger(SignatureHelpInvoked::Manual);
    let update = first.update().await?;
    assert!(update.resolve(&second.app.editor).is_none());
    second.trigger(SignatureHelpInvoked::Manual);
    assert_eq!(second.label().await?, "alpha: 😀 second(");
    first.app.editor.set_mode(Mode::Insert);
    first.edit("😀 changed(\n");
    assert_eq!(first.label().await?, "alpha: 😀 changed(");
    assert!(second.callbacks.try_recv().is_err());
    assert!(first.app.close().await.is_empty());
    assert!(second.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn cancellation_stops_inflight_work_and_later_requests_still_succeed() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 call(\n", &["alpha"]).await?;
    std::fs::remove_file(&f.response_gate)?;
    f.trigger(SignatureHelpInvoked::Manual);
    let callback = f.next().await?;
    callback(&mut f.app.editor);
    tokio::time::timeout(Duration::from_secs(5), async {
        while std::fs::read_to_string(&f.log)
            .unwrap_or_default()
            .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    f.app.editor.handlers().signature_hints.cancel();
    f.edit("😀 fresh(\n");
    f.trigger(SignatureHelpInvoked::Manual);
    std::fs::write(&f.response_gate, "ready")?;
    assert_eq!(f.label().await?, "alpha: 😀 fresh(");
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn server_exit_and_drop_invalidate_work() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 call(\n", &["alpha"]).await?;
    f.trigger(SignatureHelpInvoked::Manual);
    let old = f.response().await?;
    let server = current_ref!(f.app.editor)
        .1
        .language_servers()
        .next()
        .unwrap()
        .id();
    f.app.editor.handle_language_server_exit(server);
    old(&mut f.app.editor);
    assert!(matches!(f.take_change(), Some(SignatureHelpChange::Hide)));
    assert!(f.app.close().await.is_empty());

    let f = Fixture::new(dir.path(), "😀 call(\n", &["alpha"]).await?;
    let Fixture {
        app, mut callbacks, ..
    } = f;
    drop(app);
    assert!(
        tokio::time::timeout(Duration::from_secs(5), callbacks.recv())
            .await?
            .is_none()
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_forwards_triggers_and_keeps_popup_navigation_and_dismissal() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "😀 call\n", &["alpha"]).await?;
    f.key("i").await?;
    f.key("(").await?;
    f.response().await?(&mut f.app.editor);
    // Other editor features can publish updates alongside signature help.
    let event = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let event = f.app.editor.wait_event().await;
            if matches!(event, EditorEvent::SignatureHelp(_)) {
                break event;
            }
            f.app.handle_editor_event(event).await;
        }
    })
    .await?;
    f.app.handle_editor_event(event).await;
    assert_eq!(f.popup_selection().await?, Some(0));
    f.key("<A-n>").await?;
    assert_eq!(f.popup_selection().await?, Some(1));
    f.trigger(SignatureHelpInvoked::Manual);
    let _ = f.update().await?;
    let request: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&f.log)?.lines().last().unwrap())?;
    assert_eq!(
        request["context"]["activeSignatureHelp"]["activeSignature"],
        1
    );
    f.key("<esc>").await?;
    assert_eq!(f.popup_selection().await?, None);
    for text in ["empty\n", "no-signatures\n"] {
        f.edit(text);
        f.trigger(SignatureHelpInvoked::Manual);
        let update = f.update().await?;
        assert!(matches!(
            update.resolve(&f.app.editor),
            Some(SignatureHelpChange::Hide)
        ));
    }
    f.app.editor.set_mode(Mode::Insert);
    f.edit("error\n");
    f.trigger(SignatureHelpInvoked::Manual);
    f.response().await?(&mut f.app.editor);
    assert!(f.take_change().is_none());
    // A transient error keeps retriggering available without a new trigger character.
    f.edit("recovered\n");
    assert_eq!(f.label().await?, "alpha: recovered");
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_provider_is_reported_only_manually_and_retries_after_startup() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::uninitialized(dir.path(), "😀 call(\n", &["alpha"])?;
    f.app.editor.clear_status();
    f.app.editor.set_mode(Mode::Insert);
    f.trigger(SignatureHelpInvoked::Automatic);
    f.next().await?(&mut f.app.editor);
    assert!(f.app.editor.get_status().is_none());
    assert!(f.take_change().is_none());
    f.trigger(SignatureHelpInvoked::Manual);
    f.next().await?(&mut f.app.editor);
    assert_eq!(
        f.app.editor.get_status().unwrap().0.as_ref(),
        "No configured language server supports signature-help"
    );
    assert!(f.take_change().is_none());
    f.initialize().await?;
    f.edit("😀 ready(\n");
    assert_eq!(f.label().await?, "alpha: 😀 ready(");
    assert!(f.app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn signature_results_do_not_cross_insert_sessions() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path(), "call(\n", &["alpha"]).await?;
    f.app.editor.set_mode(Mode::Insert);
    f.trigger(SignatureHelpInvoked::Automatic);
    let update = f.update().await?;
    f.app.editor.enter_normal_mode();
    f.app.editor.set_mode(Mode::Insert);
    let stale = update.resolve(&f.app.editor);
    assert!(f.app.close().await.is_empty());
    assert!(
        stale.is_none(),
        "old signature response survived ending its insert session"
    );
    Ok(())
}
