use super::*;
use crate::{
    application::TestApplication,
    compositor::Compositor,
    config::Config,
    job::Jobs,
    ui::{overlay::overlaid, picker::Column},
};
use view::graphics::Rect;

fn application() -> anyhow::Result<TestApplication> {
    let mut config = Config::default();
    config.editor.files.watch.enable = false;
    config.editor.lsp.enable = false;
    crate::application::test::with_config(config)
}

fn picker(editor: &view::Editor) -> Picker<u8, ()> {
    Picker::new(
        editor.redraw().clone(),
        [Column::new("name", |_: &u8, _: &()| "entry".into())],
        0,
        [1],
        (),
        |_, _, _| {},
    )
}

fn apply(
    jobs: &mut Jobs,
    app: &mut TestApplication,
    compositor: &mut Compositor,
    callback: job::Callback,
) {
    jobs.handle_callback(
        crate::config::Context {
            current: &crate::config::Config::default(),
            updates: &tokio::sync::mpsc::unbounded_channel().0,
        },
        &mut app.editor,
        &mut app.interaction,
        compositor,
        Ok(Some(callback)),
    );
}

fn query(query: &str) -> DynamicQueryChange {
    DynamicQueryChange {
        query: query.into(),
        is_paste: true,
    }
}

fn handler(picker: &mut Picker<u8, ()>, jobs: &Jobs) -> DynamicQueryHandler<u8, ()> {
    // Drive publication by hand to control queued callback ordering.
    let sender = Latest::spawn(|_| async {});
    picker.dynamic_query = Some(DynamicQuery::new(sender, picker.primary_query()));
    DynamicQueryHandler::new(
        |query, editor, _, _| {
            editor.set_status(format!("query: {query}"));
            Box::pin(async { Ok(()) })
        },
        None,
        jobs.sender(),
        picker.results.version.clone(),
    )
}

#[tokio::test]
async fn the_final_query_survives_a_saturated_job_queue() -> anyhow::Result<()> {
    let mut app = application()?;
    let mut jobs = Jobs::new();
    let mut compositor = Compositor::new(Rect::new(0, 0, 80, 24));
    let capacity = jobs.callbacks.max_capacity();
    let sender = jobs.sender();
    for _ in 0..capacity {
        sender.enqueue(job::Callback::editor(|_| {}));
    }
    let mut picker = picker(&app.editor).with_dynamic_query(
        |query, editor, _, _| {
            editor.set_status(format!("query: {query}"));
            Box::pin(async { Ok(()) })
        },
        None,
        &jobs,
    );
    tokio::task::yield_now().await;
    for index in 1..=256 {
        picker.prompt.set_line(index.to_string(), &app.editor);
        picker.handle_prompt_change(true);
    }
    compositor.push(Box::new(overlaid(picker)));
    tokio::task::yield_now().await;
    for _ in 0..capacity {
        assert!(matches!(
            jobs.callbacks.try_recv(),
            Ok(job::Callback::Editor(_))
        ));
    }
    let callback = tokio::time::timeout(Duration::from_secs(5), jobs.callbacks.recv())
        .await?
        .unwrap();
    apply(&mut jobs, &mut app, &mut compositor, callback);
    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "query: 256");
    assert!(!compositor
        .find::<Overlay<Picker<u8, ()>>>()
        .unwrap()
        .content
        .dynamic_query_pending());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_queries_validate_picker_identity_and_generation() -> anyhow::Result<()> {
    for change in ["none", "replace", "supersede", "close"] {
        let mut app = application()?;
        let mut jobs = Jobs::new();
        let mut compositor = Compositor::new(Rect::new(0, 0, 80, 24));
        let mut original = picker(&app.editor);
        original.prompt.set_line("old".into(), &app.editor);
        original.handle_prompt_change(false);
        let handler = handler(&mut original, &jobs);
        handler.queue(query("old")).await;
        compositor.push(Box::new(overlaid(original)));
        let callback = jobs.callbacks.recv().await.unwrap();
        match change {
            "replace" => {
                compositor.pop();
                compositor.push(Box::new(overlaid(picker(&app.editor))));
            }
            "supersede" => {
                let picker = &mut compositor
                    .find::<Overlay<Picker<u8, ()>>>()
                    .unwrap()
                    .content;
                picker.prompt.set_line("new".into(), &app.editor);
                picker.handle_prompt_change(true);
                picker.prompt.set_line("old".into(), &app.editor);
                picker.handle_prompt_change(true);
            }
            "close" => {
                let original = &compositor
                    .find::<Overlay<Picker<u8, ()>>>()
                    .unwrap()
                    .content;
                original
                    .results
                    .version
                    .fetch_add(1, atomic::Ordering::Relaxed);
            }
            _ => {}
        }
        apply(&mut jobs, &mut app, &mut compositor, callback);
        assert_eq!(
            app.editor.get_status().map(|(message, _)| message.as_ref()),
            (change == "none").then_some("query: old"),
            "{change}"
        );
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_latest_queued_query_starts_a_provider() -> anyhow::Result<()> {
    let mut app = application()?;
    let mut jobs = Jobs::new();
    let mut compositor = Compositor::new(Rect::new(0, 0, 80, 24));
    let mut picker = picker(&app.editor);
    picker.prompt.set_line("new".into(), &app.editor);
    picker.handle_prompt_change(false);
    let handler = handler(&mut picker, &jobs);
    compositor.push(Box::new(overlaid(picker)));
    handler.queue(query("old")).await;
    handler.queue(query("new")).await;
    let old = jobs.callbacks.recv().await.unwrap();
    let new = jobs.callbacks.recv().await.unwrap();
    apply(&mut jobs, &mut app, &mut compositor, old);
    assert!(app.editor.get_status().is_none());
    apply(&mut jobs, &mut app, &mut compositor, new);
    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "query: new");
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn queries_skipped_during_debounce_can_be_requested_again() -> anyhow::Result<()> {
    let mut app = application()?;
    let mut jobs = Jobs::new();
    let mut compositor = Compositor::new(Rect::new(0, 0, 80, 24));
    let mut picker = picker(&app.editor);
    picker.prompt.set_line("new".into(), &app.editor);
    picker.handle_prompt_change(false);
    let handler = handler(&mut picker, &jobs);
    compositor.push(Box::new(overlaid(picker)));
    handler.queue(query("old")).await;
    let skipped = jobs.callbacks.recv().await.unwrap();
    apply(&mut jobs, &mut app, &mut compositor, skipped);
    assert!(app.editor.get_status().is_none());
    let picker = &mut compositor
        .find::<Overlay<Picker<u8, ()>>>()
        .unwrap()
        .content;
    picker.prompt.set_line("old".into(), &app.editor);
    picker.handle_prompt_change(false);
    handler.queue(query("old")).await;
    let callback = jobs
        .callbacks
        .try_recv()
        .expect("revisited query is queued");
    apply(&mut jobs, &mut app, &mut compositor, callback);
    assert_eq!(app.editor.get_status().unwrap().0.as_ref(), "query: old");
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn editing_suspending_or_closing_a_picker_drops_its_running_provider() -> anyhow::Result<()> {
    use std::time::Duration;
    use tokio::sync::{mpsc, oneshot};

    struct Finished(Option<oneshot::Sender<()>>);
    impl Drop for Finished {
        fn drop(&mut self) {
            let _ = self.0.take().unwrap().send(());
        }
    }

    for change in ["edit", "suspend", "close"] {
        let mut app = application()?;
        let mut jobs = Jobs::new();
        let mut compositor = Compositor::new(Rect::new(0, 0, 80, 24));
        let (started, mut running) = mpsc::unbounded_channel();
        let picker = Picker::new(
            app.editor.redraw().clone(),
            [Column::new(
                "name",
                |_: &u8, _: &mpsc::UnboundedSender<oneshot::Receiver<()>>| "entry".into(),
            )],
            0,
            [],
            started,
            |_, _, _| {},
        )
        .with_dynamic_query(
            |_, _, started, _| {
                Box::pin(async move {
                    let (finished, done) = oneshot::channel();
                    let _finished = Finished(Some(finished));
                    started.send(done).unwrap();
                    std::future::pending().await
                })
            },
            Some(0),
            &jobs,
        );
        compositor.push(Box::new(overlaid(picker)));
        let callback = tokio::time::timeout(Duration::from_secs(5), jobs.callbacks.recv())
            .await?
            .unwrap();
        apply(&mut jobs, &mut app, &mut compositor, callback);
        let done = tokio::time::timeout(Duration::from_secs(5), running.recv())
            .await?
            .unwrap();
        if change == "close" {
            compositor.pop();
        } else {
            let picker = &mut compositor
                .find::<Overlay<Picker<u8, mpsc::UnboundedSender<oneshot::Receiver<()>>>>>()
                .unwrap()
                .content;
            if change == "suspend" {
                picker.suspend();
                assert!(!picker.dynamic_query_pending());
                picker.refresh_query_if_changed(&mut app.editor);
                assert!(picker.dynamic_query_pending());
            } else {
                picker.prompt.set_line("new".into(), &app.editor);
                picker.handle_prompt_change(true);
            }
        }
        tokio::time::timeout(Duration::from_secs(5), done).await??;
        assert!(app.close().await.is_empty());
    }
    Ok(())
}
