//! Deferred lifecycle operations must preserve accepted saves and the user's current view.
use super::*;
use crate::{
    config::Config,
    job::{Callback, Job},
};
use std::sync::Arc;
use view::editor::Action;

fn application() -> anyhow::Result<TestApplication> {
    let mut config = Config::default();
    config.editor.lsp.enable = false;
    config.editor.format.on_save = false;
    config.editor.files.watch.enable = false;
    config.editor.files.reload.poll.enable = false;
    super::test::with_config(config)
}

async fn keys(app: &mut TestApplication, keys: &str) -> anyhow::Result<()> {
    #[cfg(windows)]
    use crossterm::event::Event;
    #[cfg(not(windows))]
    use termina::event::Event;
    for key in ui_core::input::parse_macro(keys)? {
        app.handle_terminal_events(Event::Key(tui::backend::native::adapt(key)))
            .await;
    }
    Ok(())
}

async fn idle(app: &mut TestApplication) -> anyhow::Result<()> {
    assert!(
        app.wait_until_idle(&mut app.event_stream(), std::time::Duration::from_secs(5))
            .await?
    );
    Ok(())
}

#[tokio::test]
async fn read_failure_drains_writes_preserves_later_edits_and_restores_the_terminal(
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let session = session::SessionStore::new(&dir.path().join("state"), dir.path())?;
    let mut recovery = recovery::Recovery::new(&session, true, true)?;
    // Fail before the first periodic checkpoint.
    recovery
        .timer
        .reset_after(std::time::Duration::from_secs(60));
    let mut app = application()?;
    app.interaction.draft_access = recovery.bind_drafts(&app.editor);
    app.recovery = Some(recovery);

    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "original\n")?;
    let id = app.editor.open(&path, Action::Replace)?;
    keys(&mut app, "isaved <esc>").await?;
    app.editor.save(id, None::<std::path::PathBuf>, false)?;
    keys(&mut app, "Ilater <esc>").await?;
    assert!(app.editor.has_pending_writes());

    // Without a cursor owner, only terminal restoration can show the cursor.
    app.compositor.pop();
    app.terminal.hide_cursor()?;
    let failure = std::io::Error::other("synthetic terminal read failure");
    let mut input = futures_util::stream::iter([Err(failure)]);
    let error = tokio::time::timeout(std::time::Duration::from_secs(3), app.run(&mut input))
        .await?
        .unwrap_err();
    assert_eq!(
        error.root_cause().to_string(),
        "synthetic terminal read failure"
    );
    assert!(app.terminal_backend().cursor_visible());
    assert!(!app.editor.has_pending_writes());
    assert_eq!(std::fs::read_to_string(path)?, "saved original\n");

    let instance = std::fs::read_dir(session.recovery_directory())?
        .next()
        .unwrap()?
        .path();
    assert!(session
        .checkpoint(instance.join("layout.json"))
        .load()?
        .is_some());
    let draft: serde_json::Value =
        serde_json::from_slice(&std::fs::read(instance.join(format!("draft-{id}.json")))?)?;
    assert_eq!(draft["text"], "later saved original\n");
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn idle_probe_propagates_read_errors() -> anyhow::Result<()> {
    use crate::compositor::{Component, Context, DrawContext, Event, EventResult};
    use std::sync::atomic::{AtomicBool, Ordering};

    struct FailAfterIdle(Arc<AtomicBool>);
    impl Component for FailAfterIdle {
        fn render(
            &mut self,
            _: view::graphics::Rect,
            _: &mut tui::buffer::Buffer,
            _: &mut DrawContext,
        ) {
        }
        fn handle_event(&mut self, event: &Event, _: &mut Context) -> EventResult {
            if matches!(event, Event::IdleTimeout) {
                self.0.store(true, Ordering::Relaxed);
            }
            EventResult::Ignored(None)
        }
    }

    let mut app = application()?;
    let idle = Arc::new(AtomicBool::new(false));
    app.compositor.push(Box::new(FailAfterIdle(idle.clone())));
    let mut input = futures_util::stream::poll_fn(|_| {
        if idle.load(Ordering::Relaxed) {
            std::task::Poll::Ready(Some(Err(std::io::Error::other("idle probe failure"))))
        } else {
            std::task::Poll::Pending
        }
    });
    let error = app
        .wait_until_idle(&mut input, std::time::Duration::from_secs(3))
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "idle probe failure");
    Ok(())
}

#[tokio::test]
async fn idle_timeout_reports_an_unfinished_required_job() -> anyhow::Result<()> {
    let mut app = application()?;
    idle(&mut app).await?;
    let (done, wait) = tokio::sync::oneshot::channel();
    app.jobs.add(
        Job::new(async move {
            wait.await?;
            Ok(())
        })
        .wait_before_exiting(),
    );

    let error = app
        .wait_until_idle(&mut app.event_stream(), std::time::Duration::ZERO)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("required job"), "{error}");
    done.send(()).unwrap();
    idle(&mut app).await?;
    assert!(app.pending_work().is_none());
    Ok(())
}

#[tokio::test]
async fn control_c_cancels_pre_save_and_its_close_but_keeps_an_accepted_write() -> anyhow::Result<()>
{
    let mut app = application()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("saved.txt");
    std::fs::write(&path, "original\n")?;
    let document = app.editor.open(&path, Action::Replace)?;
    keys(&mut app, "inew <esc>").await?;

    let mut save = view::save::prepare(
        &mut app.editor,
        document,
        None,
        None,
        view::save::WriteOptions {
            force: false,
            auto_format: true,
            code_actions: false,
        },
    )?;
    // Exercise the stage between preparation and write admission without a formatter process.
    save.auto_format = true;
    app.editor.submit_save(save)?;
    app.editor
        .after_writes(Box::new(|_| panic!("cancelled save ran its close barrier")))?;
    assert_eq!(app.editor.activities().next().unwrap().label, "Writing");
    keys(&mut app, "<C-c>").await?;
    idle(&mut app).await?;
    assert_eq!(std::fs::read_to_string(&path)?, "original\n");
    assert!(doc!(app.editor).is_modified());

    let save = view::save::prepare(
        &mut app.editor,
        document,
        None,
        None,
        view::save::WriteOptions {
            force: false,
            auto_format: false,
            code_actions: false,
        },
    )?;
    app.editor.submit_save(save)?;
    keys(&mut app, "<C-c>").await?;
    assert_eq!(app.editor.activities().next().unwrap().label, "Writing");
    idle(&mut app).await?;
    assert_eq!(std::fs::read_to_string(&path)?, "new original\n");
    assert!(app.editor.activities().next().is_none());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_reports_followup_failures_and_drains_other_writes() -> anyhow::Result<()> {
    let mut app = application()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("accepted.txt");
    keys(&mut app, "iaccepted<esc>").await?;
    app.editor
        .save(doc!(app.editor).id(), Some(path.clone()), false)?;
    app.jobs.add(
        Job::with_callback(async {
            Ok(Callback::Ui(Box::new(|_, _| {
                anyhow::bail!("followup failure")
            })))
        })
        .wait_before_exiting(),
    );
    let errors = app.close().await;
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].to_string(), "followup failure");
    assert_eq!(
        std::fs::read_to_string(path)?,
        format!("accepted{}", editor_core::NATIVE_LINE_ENDING.as_str())
    );
    assert!(!app.editor.has_pending_writes());
    assert!(app.jobs.wait_futures.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_required_jobs_cancel_deferred_closes() -> anyhow::Result<()> {
    let mut app = application()?;
    let view = app.editor.tree.focus();
    app.jobs
        .add(Job::new(async { anyhow::bail!("failed save stage") }).wait_before_exiting());
    app.jobs.after_writes(
        &mut app.editor,
        Box::new(move |editor| {
            editor.close(view);
            Ok(())
        }),
    )?;
    idle(&mut app).await?;
    assert!(app.editor.tree.contains(view));
    assert!(app.editor.is_err());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deferred_closes_do_not_follow_rebound_views() -> anyhow::Result<()> {
    for command in [":q", ":q!", ":wq", ":wq!"] {
        let mut app = application()?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("saved.txt");
        std::fs::write(&path, "original")?;
        app.editor.open(&path, Action::Replace)?;
        let (release, ready) = tokio::sync::oneshot::channel();
        app.jobs.add(
            Job::new(async {
                ready.await?;
                Ok(())
            })
            .wait_before_exiting(),
        );
        keys(&mut app, &format!("{command}<ret>")).await?;
        let replacement = app.editor.new_file(Action::Replace);
        release.send(()).unwrap();
        idle(&mut app).await?;
        assert_eq!(doc!(app.editor).id(), replacement, "{command}");
        assert!(!app.editor.should_close(), "{command}");
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forced_save_quit_preserves_edits_made_after_write_submission() -> anyhow::Result<()> {
    for command in [":wq!", ":wqa!", ":wbc!", ":x!"] {
        let mut app = application()?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("saved.txt");
        std::fs::write(&path, "original\n")?;
        app.editor.open(&path, Action::Replace)?;
        let (release, ready) = tokio::sync::oneshot::channel();
        app.jobs.add(
            Job::new(async {
                ready.await?;
                Ok(())
            })
            .wait_before_exiting(),
        );
        keys(
            &mut app,
            &format!("iaccepted<esc>{command}<ret>inewer<esc>"),
        )
        .await?;
        release.send(()).unwrap();
        idle(&mut app).await?;
        assert!(doc!(app.editor).is_modified(), "{command}");
        assert!(app.editor.is_err(), "{command}");
        assert!(!app.editor.should_close(), "{command}");
        assert!(!std::fs::read_to_string(&path)?.contains("newer"));
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_required_jobs_do_not_skip_callbacks_or_their_followups() -> anyhow::Result<()> {
    let mut app = application()?;
    let applied = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let captured = applied.clone();
    app.jobs
        .add(Job::new(async { anyhow::bail!("first failure") }).wait_before_exiting());
    let continuation = Job::with_callback(async move {
        Ok(Callback::editor(move |_| {
            captured.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }))
    })
    .wait_before_exiting();
    let followup = Callback::Ui(Box::new(move |_, cx| {
        cx.jobs.add(continuation);
        Ok(view::callbacks::CallbackOutcome::Redraw)
    }));
    app.jobs
        .add(Job::with_callback(async { Ok(followup) }).wait_before_exiting());
    let errors = app.close().await;
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].to_string(), "first failure");
    assert_eq!(applied.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert!(app.jobs.wait_futures.is_empty());
    assert!(app.close().await.is_empty());
    Ok(())
}
