use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context as _;
use editor_core::Transaction;
use term::application::TestApplication;
use tokio::sync::mpsc;
use view::{
    callbacks::EditorCallback, current, current_ref, document::Mode, editor::Action,
    features::auto_save::AutoSaveHandler,
};

use super::helpers::{test_config, AppBuilder};

struct Fixture {
    app: TestApplication,
    path: PathBuf,
    callbacks: mpsc::UnboundedReceiver<EditorCallback>,
}

impl Fixture {
    fn new(dir: &Path) -> anyhow::Result<Self> {
        let path = dir.join("autosave.txt");
        std::fs::write(&path, "before\n")?;
        let mut config = test_config();
        config.editor.files.auto_save.after_delay.enable = true;
        config.editor.files.auto_save.after_delay.timeout = 10;
        let (sender, callbacks) = super::helpers::callbacks::channel();
        let mut app = AppBuilder::new()
            .with_config(config)
            .with_handler_setup(move |handlers, _| {
                handlers.auto_save = AutoSaveHandler::new(sender);
            })
            .build()?;
        app.editor.open(&path, Action::Replace)?;
        Ok(Self {
            app,
            path,
            callbacks,
        })
    }

    fn edit(&mut self, text: &str) {
        let (view, doc) = current!(self.app.editor);
        let change = Transaction::change(
            doc.text(),
            [(0, doc.text().len_chars(), Some(text.into()))].into_iter(),
        );
        view::editing::apply(doc, &change, view.id).unwrap();
    }

    async fn next(&mut self) -> anyhow::Result<EditorCallback> {
        tokio::time::timeout(Duration::from_secs(5), self.callbacks.recv())
            .await?
            .context("autosave callback queue closed")
    }

    async fn publish(&mut self) -> anyhow::Result<()> {
        self.next().await?(&mut self.app.editor);
        self.app.editor.flush_writes().await?;
        Ok(())
    }

    fn disk(&self) -> String {
        std::fs::read_to_string(&self.path).unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn insert_mode_defers_saves_until_the_terminal_forwards_exit() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path())?;
    f.app.editor.set_mode(Mode::Insert);
    f.edit("inserted\n");
    f.publish().await?;
    assert_eq!(f.disk(), "before\n");
    #[cfg(not(windows))]
    let escape = termina::event::Event::Key(tui::backend::native::adapt(
        ui_core::input::parse_macro("<esc>")?[0],
    ));
    #[cfg(windows)]
    let escape = crossterm::event::Event::Key(tui::backend::native::adapt(
        ui_core::input::parse_macro("<esc>")?[0],
    ));
    f.app.handle_terminal_events(Ok(escape)).await;
    assert_eq!(f.app.editor.mode(), Mode::Normal);
    f.publish().await?;
    assert_eq!(f.disk(), "inserted\n");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn closed_documents_reject_old_work_and_drop_releases_callbacks() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path())?;
    f.edit("closed\n");
    let old = f.next().await?;
    let id = current_ref!(f.app.editor).1.id();
    assert!(f.app.editor.close_document(id, true).is_ok());
    old(&mut f.app.editor);
    f.app.editor.flush_writes().await?;
    assert_eq!(f.disk(), "before\n");

    f.app.editor.open(&f.path, Action::Replace)?;
    f.edit("reopened\n");
    f.publish().await?;
    assert_eq!(f.disk(), "reopened\n");

    let fresh = Fixture::new(dir.path())?;
    let Fixture {
        app, mut callbacks, ..
    } = fresh;
    drop(app);
    assert!(
        tokio::time::timeout(Duration::from_secs(5), callbacks.recv())
            .await?
            .is_none()
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn leaving_insert_after_a_new_edit_preserves_the_full_delay() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut f = Fixture::new(dir.path())?;
    f.app.editor.set_mode(Mode::Insert);
    f.edit("deferred\n");
    f.next().await?(&mut f.app.editor);
    assert_eq!(f.disk(), "before\n");

    f.edit("newer\n");
    let edited = tokio::time::Instant::now();
    f.app.editor.set_mode(Mode::Normal);
    let save = f.next().await?;
    assert!(edited.elapsed() >= Duration::from_millis(10));
    save(&mut f.app.editor);
    f.app.editor.flush_writes().await?;
    assert_eq!(f.disk(), "newer\n");
    Ok(())
}
