use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use super::super::test::{application, draw, until};
use super::super::*;
use view::file_watcher::{CanonicalPathBuf, Event as FileEvent, EventType, Events};

fn changed(editor: &mut Editor, path: &Path, ty: EventType) {
    editor.handle_file_events(&Events::from(vec![FileEvent {
        path: CanonicalPathBuf::assert_canonicalized(&stdx::path::canonicalize_existing(path)),
        ty,
    }]));
}

#[tokio::test]
async fn reordered_selection_near_the_end_keeps_the_results_page_full() -> anyhow::Result<()> {
    let mut app = application(false)?;
    let mut picker = Picker::new(
        app.editor.redraw().clone(),
        [Column::new("name", |item: &u32, _: &()| {
            format!("result-{item:02}").into()
        })],
        0,
        0..40,
        (),
        |_, _, _| {},
    )
    .with_item_key(|item| *item);
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().matched_item_count() == 40
    })
    .await?;
    assert_eq!(picker.selection(), Some(&0));
    picker.refresh_options(
        (1..40).chain([0]).collect(),
        picker.results.editor_data.clone(),
    );
    until(&mut picker, &mut app, |picker| picker.results.cursor == 39).await?;
    assert_eq!(picker.selection(), Some(&0));
    assert_eq!(picker.results.matcher.snapshot().matched_item_count(), 40);
    // Every available row should be filled, even though selection moved to the end.
    let frame = super::super::test::frame(&mut picker, &mut app);
    let visible_rows = frame
        .content
        .chunks(frame.area.width as usize)
        .filter(|row| {
            row.iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
                .contains("result-")
        })
        .count();
    assert_eq!(visible_rows, picker.completion_height as usize);
    assert!(visible_rows > 1);
    Ok(())
}

#[tokio::test]
async fn refresh_keeps_navigation_and_viewport_until_publication() -> anyhow::Result<()> {
    let mut app = application(false)?;
    let dir = tempfile::tempdir()?;
    let paths: Vec<_> = (0..40)
        .map(|index| dir.path().join(format!("{index:02}.txt")))
        .collect();
    for path in &paths {
        std::fs::write(path, "preview")?;
    }
    let mut picker = ui::file_picker(&app.editor, dir.path().to_owned());
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 40
    })
    .await?;
    picker.results.cursor = 20;
    draw(&mut picker, &mut app);
    let selected = picker.selection().unwrap().clone();
    let old_offset = picker.results.offset;
    let mut next = paths.clone();
    next.insert(0, dir.path().join("00-new.txt"));
    picker.refresh_options(next, picker.results.editor_data.clone());
    assert_eq!(picker.selection(), Some(&selected));
    // Moving while the new matcher runs must not be undone by publication.
    picker.move_by(1, Direction::Forward);
    let selected = picker.selection().unwrap().clone();
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 41
    })
    .await?;
    assert_eq!(picker.selection(), Some(&selected));
    assert_eq!(picker.results.cursor, 22);
    assert_eq!(picker.results.offset, old_offset + 2);
    Ok(())
}

#[tokio::test]
async fn refresh_preserves_identity_and_uses_surviving_neighbours() -> anyhow::Result<()> {
    let mut app = application(false)?;
    let mut picker = Picker::new(
        app.editor.redraw().clone(),
        [Column::new("name", |item: &(u32, &str), _: &()| {
            item.1.into()
        })],
        0,
        [(1, "one"), (2, "two"), (3, "three"), (4, "four")],
        (),
        |_, _, _| {},
    )
    .with_item_key(|item| item.0);
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 4
    })
    .await?;
    picker.results.cursor = 1;
    picker.refresh_options(
        vec![
            (0, "zero"),
            (1, "one"),
            (2, "changed"),
            (3, "three"),
            (4, "four"),
        ],
        picker.results.editor_data.clone(),
    );
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 5
    })
    .await?;
    assert_eq!(picker.selection(), Some(&(2, "changed")));
    // Two removed neighbours and an insertion must not select the new row or restart at one.
    picker.refresh_options(
        vec![(0, "zero"), (1, "one"), (9, "new"), (4, "four")],
        picker.results.editor_data.clone(),
    );
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 4
    })
    .await?;
    assert_eq!(picker.selection(), Some(&(4, "four")));
    picker.refresh_options(
        vec![(0, "zero"), (1, "one")],
        picker.results.editor_data.clone(),
    );
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 2
    })
    .await?;
    assert_eq!(picker.selection(), Some(&(1, "one")));
    Ok(())
}

#[tokio::test]
async fn query_edits_during_refresh_filter_the_new_rows_and_reset_selection() -> anyhow::Result<()>
{
    let mut app = application(false)?;
    let mut picker = Picker::new(
        app.editor.redraw().clone(),
        [Column::new("name", |item: &(u32, &str), _: &()| {
            item.1.into()
        })],
        0,
        [(1, "same"), (2, "same"), (3, "other")],
        (),
        |_, _, _| {},
    )
    .with_item_key(|item| item.1);
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 3
    })
    .await?;
    picker.results.cursor = 1;
    picker.refresh_options(
        vec![(0, "new"), (1, "same"), (2, "same"), (3, "other")],
        picker.results.editor_data.clone(),
    );
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 4
    })
    .await?;
    assert_eq!(picker.selection(), Some(&(2, "same")));
    picker.refresh_options(
        vec![(1, "same"), (2, "same"), (4, "other-new")],
        picker.results.editor_data.clone(),
    );
    picker.prompt.set_line("other".into(), &app.editor);
    picker.handle_prompt_change(false);
    until(&mut picker, &mut app, |picker| {
        picker.selection() == Some(&(4, "other-new"))
    })
    .await?;
    assert_eq!(picker.results.cursor, 0);
    assert_eq!(picker.results.matcher.snapshot().matched_item_count(), 1);
    Ok(())
}

#[tokio::test]
async fn unsaved_document_changes_refresh_without_filesystem_events_or_polling(
) -> anyhow::Result<()> {
    let mut app = application(false)?;
    let dir = tempfile::tempdir()?;
    let root = stdx::path::canonicalize(dir.path());
    let path = root.join("file.txt");
    std::fs::write(&path, "old")?;
    let document = app.editor.open(&path, view::editor::Action::Replace)?;
    let mut picker = Picker::new(
        app.editor.redraw().clone(),
        [Column::new("length", |length: &usize, _: &PathBuf| {
            length.to_string().into()
        })],
        0,
        [3],
        root,
        |_, _, _| {},
    )
    .with_file_updates(
        &app.editor,
        |root| root,
        |_, editor, root, _| {
            let length = editor
                .document_by_path(root.join("file.txt"))
                .unwrap()
                .text()
                .len_chars();
            Box::pin(async move { Ok(vec![length]) })
        },
        view::features::workspace_changes::Policy {
            documents: view::features::workspace_changes::Documents::Workspace,
            ..Default::default()
        },
    );
    until(&mut picker, &mut app, |picker| {
        picker.selection() == Some(&3)
    })
    .await?;
    let (view, doc) = view::current!(app.editor);
    let edit = editor_core::Transaction::insert(doc.text(), doc.selection(view.id), "new".into());
    view::editing::apply(doc, &edit, view.id).unwrap();
    until(&mut picker, &mut app, |picker| {
        picker.selection() == Some(&6)
    })
    .await?;
    assert!(app.editor.document(document).unwrap().is_modified());
    assert_eq!(std::fs::read_to_string(&path)?, "old");
    Ok(())
}

#[tokio::test]
async fn embedded_directory_navigation_rejects_the_previous_scan() -> anyhow::Result<()> {
    let mut app = application(false)?;
    let dir = tempfile::tempdir()?;
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub)?;
    type Scan = (
        event::TaskHandle,
        tokio::sync::oneshot::Sender<anyhow::Result<Vec<(PathBuf, bool)>>>,
    );
    struct Data {
        root: PathBuf,
        started: tokio::sync::mpsc::UnboundedSender<Scan>,
    }
    let (started, mut scans) = tokio::sync::mpsc::unbounded_channel();
    let mut picker = Picker::new(
        app.editor.redraw().clone(),
        [Column::new("path", |item: &(PathBuf, bool), _: &Data| {
            item.0.display().to_string().into()
        })],
        0,
        [(sub.clone(), true)],
        Data {
            root: dir.path().to_owned(),
            started: started.clone(),
        },
        |_, _, _| {},
    )
    .embedded(|_, _| {})
    .with_file_updates(
        &app.editor,
        |data| &data.root,
        |_, _, data, cancel| {
            Box::pin(async move {
                let (complete, result) = tokio::sync::oneshot::channel();
                data.started.send((cancel, complete)).unwrap();
                result.await?
            })
        },
        Default::default(),
    );
    until(&mut picker, &mut app, |picker| picker.selection().is_some()).await?;
    changed(&mut app.editor, &sub, EventType::Create);
    draw(&mut picker, &mut app);
    let (cancel, mut complete) = tokio::time::timeout(Duration::from_secs(5), scans.recv())
        .await?
        .unwrap();
    picker.replace_options(
        vec![(sub.clone(), true)],
        Data { root: sub, started },
        None,
        &app.editor,
    );
    assert!(cancel.is_canceled());
    tokio::time::timeout(Duration::from_secs(5), complete.closed()).await?;
    Ok(())
}

#[tokio::test]
async fn embedded_explorer_expansion_cancels_an_in_flight_scan() -> anyhow::Result<()> {
    let mut app = application(false)?;
    let dir = tempfile::tempdir()?;
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub)?;
    let child = sub.join("child.txt");
    std::fs::write(&child, "child")?;
    let mut picker =
        ui::file_explorer::picker(dir.path().to_owned(), &app.editor, true)?.embedded(|_, _| {});
    until(&mut picker, &mut app, |picker| {
        picker.selection().is_some_and(|item| item.0 == sub)
    })
    .await?;

    let (complete, result) = tokio::sync::oneshot::channel();
    // Install a scan on the real explorer source and keep it in flight through Enter.
    // The coordinator owns the source, so use a fresh adapter with this pending read.
    let pending = super::Pending {
        version: picker.results.version.load(atomic::Ordering::Relaxed),
        data: picker.results.editor_data.clone(),
        result,
    };
    picker = picker.with_updates(
        super::FileUpdates {
            changes: super::WorkspaceChanges::new(
                &app.editor,
                dir.path(),
                super::Policy::default(),
            ),
            root: |data: &ui::file_explorer::ExplorerData| &data.root,
            refresh: |_, _, _, _| Box::pin(std::future::pending()),
            dirty: false,
            pending: Some(pending),
        },
        super::SourceKind::Files,
    );
    super::super::test::event_with_config(
        &mut picker,
        &mut app,
        &crate::config::Config::default(),
        Event::Key("ret".parse().unwrap()),
    );
    assert!(complete.send(Ok(Vec::new())).is_err());
    until(&mut picker, &mut app, |picker| {
        super::super::test::items(picker).any(|item| item.0 == child)
    })
    .await?;
    assert!(picker
        .editor_data()
        .tree
        .as_ref()
        .unwrap()
        .is_expanded(&sub));
    Ok(())
}

#[tokio::test]
async fn continuous_changes_publish_completed_scans_and_queue_a_followup() -> anyhow::Result<()> {
    type Scan = (
        event::TaskHandle,
        tokio::sync::oneshot::Sender<anyhow::Result<Vec<PathBuf>>>,
    );
    struct Data {
        root: PathBuf,
        started: tokio::sync::mpsc::UnboundedSender<Scan>,
    }
    let mut app = application(false)?;
    let dir = tempfile::tempdir()?;
    let (started, mut scans) = tokio::sync::mpsc::unbounded_channel();
    let mut picker = Picker::new(
        app.editor.redraw().clone(),
        [Column::new("path", |path: &PathBuf, _: &Data| {
            path.to_string_lossy().into_owned().into()
        })],
        0,
        [dir.path().join("old.txt")],
        Data {
            root: dir.path().to_owned(),
            started,
        },
        |_, _, _| {},
    )
    .with_file_updates(
        &app.editor,
        |data| &data.root,
        |_, _, data, cancel| {
            Box::pin(async move {
                let (tx, rx) = tokio::sync::oneshot::channel();
                data.started.send((cancel, tx)).unwrap();
                rx.await?
            })
        },
        Default::default(),
    );
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 1
    })
    .await?;
    changed(
        &mut app.editor,
        &dir.path().join("new.txt"),
        EventType::Create,
    );
    draw(&mut picker, &mut app);
    for index in 0..=3 {
        let (cancel, complete) = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                draw(&mut picker, &mut app);
                if let Ok(scan) = scans.try_recv() {
                    break scan;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        assert!(
            !cancel.is_canceled(),
            "follow-up scan captured an obsolete generation"
        );
        drop(cancel);
        if index == 3 {
            break;
        }
        // The second completed scan has unchanged rows. It must still arrange
        // its dirty follow-up rather than waiting for more input.
        let latest = dir.path().join(format!("latest-{}.txt", index / 2));
        changed(&mut app.editor, &latest, EventType::Create);
        complete.send(Ok(vec![latest.clone()])).unwrap();
        until(&mut picker, &mut app, |picker| {
            picker.selection() == Some(&latest)
        })
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn file_refresh_keeps_the_query_and_selected_path() -> anyhow::Result<()> {
    let mut app = application(false)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path().to_owned();
    std::fs::write(root.join("b-keep.txt"), "b")?;
    std::fs::write(root.join("z-keep.txt"), "z")?;
    let mut picker = ui::file_picker(&app.editor, root.clone());
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 2
    })
    .await?;
    picker.prompt.set_line("keep".into(), &app.editor);
    picker.handle_prompt_change(false);
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().matched_item_count() == 2
    })
    .await?;
    picker.results.cursor = 1;
    let selected = picker.selection().unwrap().clone();
    std::fs::write(root.join("a-keep.txt"), "a")?;
    changed(&mut app.editor, &root.join("a-keep.txt"), EventType::Create);
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 3
    })
    .await?;
    assert_eq!(picker.results.editor_data.files.lock().unwrap().scans, 1);
    assert_eq!(picker.results.editor_data.files.lock().unwrap().updates, 1);
    let version = picker.results.version.load(atomic::Ordering::Relaxed);
    changed(&mut app.editor, &root.join("a-keep.txt"), EventType::Create);
    until(&mut picker, &mut app, |picker| !picker.source_pending()).await?;
    assert_eq!(
        picker.results.version.load(atomic::Ordering::Relaxed),
        version
    );
    assert_eq!(picker.primary_query().as_ref(), "keep");
    assert_eq!(picker.selection(), Some(&selected));
    assert_eq!(picker.results.cursor, 2);
    std::fs::remove_file(&selected)?;
    changed(&mut app.editor, &selected, EventType::Delete);
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 2
    })
    .await?;
    assert!(picker.selection().is_some_and(|path| path != &selected));
    Ok(())
}

#[tokio::test]
async fn explorer_polling_covers_hidden_ignored_files_and_external_renames() -> anyhow::Result<()> {
    let mut app = application(true)?;
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join(".gitignore"), "ignored.txt\n")?;
    let mut picker = ui::file_explorer(dir.path().to_owned(), &app.editor)?;
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 2
    })
    .await?;
    let hidden = dir.path().join(".hidden.txt");
    let ignored = dir.path().join("ignored.txt");
    std::fs::write(&hidden, "hidden")?;
    std::fs::write(&ignored, "ignored")?;
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 4
    })
    .await?;
    let renamed = dir.path().join("renamed.txt");
    std::fs::rename(&hidden, &renamed)?;
    until(&mut picker, &mut app, |picker| {
        picker
            .results
            .matcher
            .snapshot()
            .matched_items(0..picker.results.matcher.snapshot().matched_item_count())
            .any(|item| item.data.0 == renamed)
    })
    .await?;
    std::fs::remove_file(&ignored)?;
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 3
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn stopping_a_refresh_cancels_its_worker_and_rechecks_on_resume() -> anyhow::Result<()> {
    struct Data {
        root: PathBuf,
        started: tokio::sync::mpsc::UnboundedSender<event::TaskHandle>,
    }
    let mut app = application(false)?;
    let dir = tempfile::tempdir()?;
    let (started, mut workers) = tokio::sync::mpsc::unbounded_channel();
    let mut picker = Picker::new(
        app.editor.redraw().clone(),
        [Column::new("path", |path: &PathBuf, _: &Data| {
            path.to_string_lossy().into_owned().into()
        })],
        0,
        [dir.path().join("old")],
        Data {
            root: dir.path().to_owned(),
            started,
        },
        |_, _, _| {},
    )
    .with_file_updates(
        &app.editor,
        |data| &data.root,
        |_, _, data, cancel| {
            Box::pin(async move {
                data.started.send(cancel)?;
                std::future::pending().await
            })
        },
        Default::default(),
    );
    changed(&mut app.editor, &dir.path().join("new"), EventType::Create);
    until(&mut picker, &mut app, |picker| picker.source_pending()).await?;
    let worker = tokio::time::timeout(Duration::from_secs(5), workers.recv())
        .await?
        .unwrap();
    let started = picker.results.editor_data.started.clone();
    picker.reset_options(
        vec![dir.path().join("other/old")],
        Data {
            root: dir.path().join("other"),
            started,
        },
    );
    assert!(worker.is_canceled());
    draw(&mut picker, &mut app);
    let changed_root = tokio::time::timeout(Duration::from_secs(5), workers.recv())
        .await?
        .unwrap();
    assert!(!changed_root.is_canceled());
    picker
        .results
        .version
        .fetch_add(1, atomic::Ordering::Relaxed);
    draw(&mut picker, &mut app);
    assert!(changed_root.is_canceled());
    let current_query = tokio::time::timeout(Duration::from_secs(5), workers.recv())
        .await?
        .unwrap();
    picker.invalidate_source(super::super::updates::Invalidation::Refresh);
    assert!(current_query.is_canceled());
    draw(&mut picker, &mut app);
    let resumed = tokio::time::timeout(Duration::from_secs(5), workers.recv())
        .await?
        .unwrap();
    assert!(!resumed.is_canceled());
    drop(picker);
    assert!(resumed.is_canceled());
    Ok(())
}

#[tokio::test]
async fn content_refresh_preserves_the_selected_location_within_a_file() -> anyhow::Result<()> {
    let mut app = application(false)?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("same-file.txt");
    std::fs::write(&path, "before")?;
    let mut picker = Picker::new(
        app.editor.redraw().clone(),
        [Column::new(
            "path",
            |item: &(PathBuf, usize), _: &PathBuf| item.0.to_string_lossy().into_owned().into(),
        )],
        0,
        [(path.clone(), 0), (path.clone(), 1)],
        dir.path().to_owned(),
        |_, _, _| {},
    )
    .with_file_updates(
        &app.editor,
        |root| root,
        |_, _, root, _| {
            Box::pin(async move {
                Ok(vec![
                    (root.join("another-file.txt"), 0),
                    (root.join("same-file.txt"), 0),
                    (root.join("same-file.txt"), 1),
                ])
            })
        },
        view::features::workspace_changes::Policy {
            contents: true,
            ..Default::default()
        },
    );
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 2
    })
    .await?;
    picker.results.cursor = 1;
    changed(&mut app.editor, &path, EventType::Modified);
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 3
    })
    .await?;
    assert_eq!(picker.selection(), Some(&(path, 1)));
    assert_eq!(picker.results.cursor, 2);
    Ok(())
}

#[tokio::test]
async fn vcs_metadata_outside_the_worktree_refreshes_without_polling() -> anyhow::Result<()> {
    let mut app = application(false)?;
    let worktree = tempfile::tempdir()?;
    let metadata = tempfile::tempdir()?;
    let index = metadata.path().join("index");
    std::fs::write(&index, "index")?;
    app.editor
        .file_watcher
        .set_extra_watched_paths(vec![index.clone()], Vec::new());
    let latest = worktree.path().join("latest.txt");
    let mut picker = Picker::new(
        app.editor.redraw().clone(),
        [Column::new("path", |path: &PathBuf, _: &PathBuf| {
            path.to_string_lossy().into_owned().into()
        })],
        0,
        [worktree.path().join("old.txt")],
        worktree.path().to_owned(),
        |_, _, _| {},
    )
    .with_file_updates(
        &app.editor,
        |root| root,
        |_, _, root, _| Box::pin(async move { Ok(vec![root.join("latest.txt")]) }),
        view::features::workspace_changes::Policy {
            vcs: true,
            ..Default::default()
        },
    );
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.snapshot().item_count() == 1
    })
    .await?;
    changed(&mut app.editor, &index, EventType::Modified);
    until(&mut picker, &mut app, |picker| {
        picker.selection() == Some(&latest)
    })
    .await?;
    Ok(())
}

/// Full frontend refresh, including path cloning, Nucleo reinjection and publication.
/// Run explicitly with --release --ignored --nocapture; timing never gates CI.
#[tokio::test]
#[ignore = "manual file-picker performance probe"]
async fn benchmark_incremental_file_picker_refresh() -> anyhow::Result<()> {
    let mut app = application(false)?;
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    std::fs::write(root.join(".ignore"), "")?;
    let directories: u32 = std::env::var("MITOS_BENCH_DIRECTORIES")
        .ok()
        .map(|value| value.parse().unwrap())
        .unwrap_or(100);
    let initial_count = directories * 100;
    for directory in 0..directories {
        let path = root.join(format!("dir{directory:03}"));
        std::fs::create_dir(&path)?;
        for file in 0..100 {
            std::fs::write(path.join(format!("file{file:03}.rs")), "")?;
        }
    }
    let mut picker = ui::file_picker(&app.editor, root.clone());
    until(&mut picker, &mut app, |picker| {
        picker.results.matcher.active_injectors() == 0
            && !picker.source_pending()
            && picker.results.matcher.snapshot().item_count() == initial_count
    })
    .await?;
    let mut count = initial_count;
    for incremental in [false, true] {
        let mut samples = Vec::new();
        for iteration in 0..21 {
            let path = root.join(format!("new-{incremental}-{iteration}.rs"));
            std::fs::write(&path, "")?;
            count += 1;
            let start = std::time::Instant::now();
            if !incremental {
                changed(&mut app.editor, &root.join(".ignore"), EventType::Modified);
            }
            changed(&mut app.editor, &path, EventType::Create);
            until(&mut picker, &mut app, |picker| {
                picker.results.matcher.active_injectors() == 0
                    && !picker.source_pending()
                    && picker.results.matcher.snapshot().item_count() == count
            })
            .await?;
            samples.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "picker incremental={incremental}, files={initial_count}, median_publication_ms={:.6}",
            samples[10]
        );
    }
    assert_eq!(picker.results.editor_data.files.lock().unwrap().updates, 21);
    Ok(())
}
