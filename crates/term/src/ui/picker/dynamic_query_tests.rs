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
    let syntax = language::Loader::new(
        language_config::Configuration {
            language: vec![],
            language_server: Default::default(),
        },
        Default::default(),
    )?;
    TestApplication::new(
        Default::default(),
        config,
        syntax,
        workspace::trust::WorkspaceTrust::fully_trusted(loader::workspace_trust_dir()),
    )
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

fn query(query: &str) -> DynamicQueryChange {
    DynamicQueryChange {
        query: query.into(),
        is_paste: true,
    }
}

fn handler(
    picker: &mut Picker<u8, ()>,
    jobs: &Jobs,
) -> (
    DynamicQueryHandler<u8, ()>,
    tokio::sync::mpsc::Receiver<DynamicQueryChange>,
) {
    // Drive debounce by hand to control queued callback ordering.
    let (sender, changes) = tokio::sync::mpsc::channel(4);
    picker.dynamic_query = Some(DynamicQuery::new(sender, picker.primary_query()));
    let handler = DynamicQueryHandler::new(
        |query, editor, _, _| {
            editor.set_status(format!("query: {query}"));
            Box::pin(async { Ok(()) })
        },
        None,
        jobs.sender(),
        picker.results.version.clone(),
    );
    (handler, changes)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pending_search_cannot_accept_a_previous_row() -> anyhow::Result<()> {
    use crate::{compositor::Event, ui::picker::test};

    let mut app = application()?;
    let mut picker = Picker::new(
        app.editor.redraw().clone(),
        [
            Column::hidden("query"),
            Column::new("name", |_: &u8, _: &()| "entry".into()),
        ],
        0,
        [1],
        (),
        |cx, _, _| cx.editor.set_status("accepted"),
    );
    test::until(&mut picker, &mut app, |p| p.selection().is_some()).await?;
    let jobs = Jobs::new();
    let (_handler, _changes) = handler(&mut picker, &jobs);
    picker.prompt.set_line("new".into(), &app.editor);
    picker.handle_prompt_change(false);
    assert!(picker.dynamic_query_pending());
    assert_eq!(picker.selection(), Some(&1));
    test::event_with_config(
        &mut picker,
        &mut app,
        &Config::default(),
        Event::Key("ret".parse().unwrap()),
    );
    assert!(app.editor.get_status().is_none());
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
        let (mut handler, _changes) = handler(&mut original, &jobs);
        handler.handle_event(query("old"), None);
        compositor.push(Box::new(overlaid(original)));
        let callback = jobs.callbacks.recv().await.unwrap();
        match change {
            "replace" => {
                compositor.pop();
                compositor.push(Box::new(overlaid(picker(&app.editor))));
            }
            "supersede" => {
                handler.handle_event(query("new"), None);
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
        jobs.handle_callback(
            crate::config::Context {
                current: &crate::config::Config::default(),
                updates: &tokio::sync::mpsc::unbounded_channel().0,
            },
            &mut app.editor,
            &mut app.interaction,
            &mut compositor,
            Ok(Some(callback)),
        );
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
    let (mut handler, _changes) = handler(&mut picker, &jobs);
    compositor.push(Box::new(overlaid(picker)));
    handler.handle_event(query("old"), None);
    handler.handle_event(query("new"), None);
    let old = jobs.callbacks.recv().await.unwrap();
    let new = jobs.callbacks.recv().await.unwrap();
    jobs.handle_callback(
        crate::config::Context {
            current: &crate::config::Config::default(),
            updates: &tokio::sync::mpsc::unbounded_channel().0,
        },
        &mut app.editor,
        &mut app.interaction,
        &mut compositor,
        Ok(Some(old)),
    );
    assert!(app.editor.get_status().is_none());
    jobs.handle_callback(
        crate::config::Context {
            current: &crate::config::Config::default(),
            updates: &tokio::sync::mpsc::unbounded_channel().0,
        },
        &mut app.editor,
        &mut app.interaction,
        &mut compositor,
        Ok(Some(new)),
    );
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
    let (mut handler, _changes) = handler(&mut picker, &jobs);
    compositor.push(Box::new(overlaid(picker)));
    handler.handle_event(query("old"), None);
    let skipped = jobs.callbacks.recv().await.unwrap();
    jobs.handle_callback(
        crate::config::Context {
            current: &crate::config::Config::default(),
            updates: &tokio::sync::mpsc::unbounded_channel().0,
        },
        &mut app.editor,
        &mut app.interaction,
        &mut compositor,
        Ok(Some(skipped)),
    );
    assert!(app.editor.get_status().is_none());
    let picker = &mut compositor
        .find::<Overlay<Picker<u8, ()>>>()
        .unwrap()
        .content;
    picker.prompt.set_line("old".into(), &app.editor);
    picker.handle_prompt_change(false);
    handler.handle_event(query("old"), None);
    let callback = jobs
        .callbacks
        .try_recv()
        .expect("revisited query is queued");
    jobs.handle_callback(
        crate::config::Context {
            current: &crate::config::Config::default(),
            updates: &tokio::sync::mpsc::unbounded_channel().0,
        },
        &mut app.editor,
        &mut app.interaction,
        &mut compositor,
        Ok(Some(callback)),
    );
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
        jobs.handle_callback(
            crate::config::Context {
                current: &crate::config::Config::default(),
                updates: &tokio::sync::mpsc::unbounded_channel().0,
            },
            &mut app.editor,
            &mut app.interaction,
            &mut compositor,
            Ok(Some(callback)),
        );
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
