//! Exercise workspace session restoration through the headless frontend.
use super::SessionStore;
use crate::{
    application::{StartupPlugins, TerminalEvent, TestApplication, TestBackend},
    args::Args,
    config::Config,
};
use editor_core::{Range, Selection, Transaction};
use language::syntax;
use std::{fs, path::Path};
use view::{editor::Action, tree::Dimension, view::ViewPosition, Editor};

async fn press(app: &mut TestApplication, keys: &str) -> anyhow::Result<()> {
    for key in ui_core::input::parse_macro(keys)? {
        let key = TerminalEvent::Key(tui::backend::native::adapt(key));
        app.handle_terminal_events(Ok(key)).await;
    }
    Ok(())
}

fn workspace_app(
    directory: &Path,
    width: u16,
    height: u16,
    no_restore: bool,
) -> anyhow::Result<TestApplication> {
    let mut config = Config::default();
    config.editor.restore_session = Some(true);
    config.editor.lsp.enable = false;
    config.editor.files.watch.enable = false;
    config.editor.files.reload.poll.enable = false;
    config.editor.scroll.padding = 0;
    TestApplication::build(
        TestBackend::new(width, height),
        Args {
            no_restore,
            ..Args::default()
        },
        config,
        syntax::Loader::new(
            toml::from_str("language = []")?,
            loader::syntax::Resources::default(),
        )?,
        workspace::WorkspaceTrust::fully_trusted(directory.join("trust")),
        event::EventHub::default(),
        |_, _| {},
        StartupPlugins::default(),
        None,
        Some(SessionStore::new(
            &directory.join("state"),
            &directory.join("workspace"),
        )?),
        None,
    )
}

#[tokio::test]
async fn quitting_retains_the_checkpoint_if_the_session_save_fails() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let workspace = directory.path().join("workspace");
    fs::create_dir(&workspace)?;
    let path = workspace.join("notes.txt");
    fs::write(&path, "notes\n")?;
    let session = SessionStore::new(&directory.path().join("state"), &workspace)?;
    let mut app = workspace_app(directory.path(), 80, 24, false)?;
    app.editor.open(&path, Action::Replace)?;

    let mut recovery = super::super::recovery::Recovery::new(&session, true, false)?;
    recovery.checkpoint(&app.editor);
    let recovery_root = session.recovery_directory();
    let instance = fs::read_dir(&recovery_root)?.next().unwrap()?.path();
    let checkpoint = session.checkpoint(instance.join("layout.json"));
    assert!(checkpoint.load()?.is_some());

    let session_path = recovery_root.with_extension("json");
    // A directory at the destination makes atomic replacement fail on every platform.
    fs::create_dir(&session_path)?;
    app.recovery = Some(recovery);
    app.editor.quit();
    assert!(app.close().await.is_empty());
    app.finish_workspace_recovery().await;
    assert!(checkpoint.load()?.is_some());

    fs::remove_dir(session_path)?;
    let mut app = workspace_app(directory.path(), 80, 24, false)?;
    app.editor.open(&path, Action::Replace)?;
    let mut recovery = super::super::recovery::Recovery::new(&session, true, false)?;
    recovery.checkpoint(&app.editor);
    assert_eq!(fs::read_dir(&recovery_root)?.count(), 2);
    app.recovery = Some(recovery);
    app.editor.quit();
    assert!(app.close().await.is_empty());
    app.finish_workspace_recovery().await;
    assert!(session.load()?.is_some());
    assert_eq!(fs::read_dir(recovery_root)?.count(), 1);
    Ok(())
}

#[tokio::test]
async fn workspace_restores_sidebar_without_taking_focus() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    fs::create_dir(directory.path().join("workspace"))?;
    let start = |width| workspace_app(directory.path(), width, 24, false);
    let mut app = start(80)?;
    press(&mut app, "<C-e>").await?;
    app.editor.quit();
    assert!(app.close().await.is_empty());

    let mut app = start(30)?;
    app.update_components();
    assert!(!app.interaction.sidebar_visible);
    app.editor.quit();
    assert!(app.close().await.is_empty());

    let mut app = start(80)?;
    app.update_components();
    assert!(app.interaction.sidebar_visible);
    press(&mut app, "<C-e>q").await?;
    assert!(!app.editor.sidebar_open);
    app.editor.quit();
    assert!(app.close().await.is_empty());

    let mut app = start(80)?;
    app.update_components();
    assert!(!app.interaction.sidebar_visible);
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn quitting_an_empty_session_keeps_the_saved_layout() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("workspace");
    fs::create_dir(&root)?;
    let path = stdx::path::canonicalize(root.canonicalize()?).join("notes.txt");
    fs::write(&path, "notes\n")?;

    let start = || workspace_app(directory.path(), 80, 24, false);
    let mut app = start()?;
    app.editor.open(&path, Action::Replace)?;
    app.editor.quit();
    assert!(app.close().await.is_empty());

    fs::remove_file(&path)?;
    let mut empty = start()?;
    assert!(doc!(empty.editor).path().is_none());
    empty.editor.quit();
    assert!(empty.close().await.is_empty());

    fs::write(&path, "notes\n")?;
    let mut app = start()?;
    assert_eq!(doc!(app.editor).path(), Some(path.as_path()));
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn workspace_restores_only_completed_macro_recordings() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    fs::create_dir(directory.path().join("workspace"))?;
    let start = || workspace_app(directory.path(), 80, 24, false);
    let mut app = start()?;
    press(&mut app, r#"Qiabc<esc>Q"aQhQ"bQjQ"cQkQ"dQj"#).await?;
    app.editor.registers.write('b', vec!["yank".into()])?;
    app.editor.registers.remove('c');
    app.editor.quit();
    assert!(app.close().await.is_empty());

    let mut app = start()?;
    press(&mut app, "q").await?;
    assert!(doc!(app.editor).text().to_string().starts_with("abc"));
    let registers = &mut app.editor.registers;
    assert_eq!(registers.read('a').unwrap().next().unwrap(), "h");
    for name in ['b', 'c', 'd'] {
        assert!(registers.read(name).is_none());
    }
    registers.remove('@');
    registers.remove('a');
    app.editor.quit();
    assert!(app.close().await.is_empty());

    let mut app = start()?;
    assert!(app.editor.registers.recorded_macros().next().is_none());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn quicklist_survives_without_open_files_and_skips_unavailable_targets() -> anyhow::Result<()>
{
    use view::quicklist::{QuicklistEntry, QuicklistPosition, QuicklistTarget};

    let directory = tempfile::tempdir()?;
    let root = directory.path().join("workspace");
    fs::create_dir(&root)?;
    let root = stdx::path::canonicalize(root.canonicalize()?);
    let missing = root.join("missing.txt");
    let kept = root.join("kept.txt");
    let outside = directory.path().join("outside.txt");
    for path in [&missing, &kept, &outside] {
        fs::write(path, "example\n")?;
    }
    let entry = |path| QuicklistEntry {
        target: QuicklistTarget::Path(path),
        position: QuicklistPosition::Selection(Selection::single(5, 1)),
    };
    let start = || workspace_app(directory.path(), 80, 24, false);
    let mut app = start()?;
    app.editor.replace_quicklist(vec![
        entry(missing.clone()),
        entry(outside),
        entry(kept.clone()),
    ]);
    app.editor.quicklist.set_current(Some(2));
    app.editor.quit();
    assert!(app.close().await.is_empty());

    fs::remove_file(missing)?;
    let mut app = start()?;
    assert!(doc!(app.editor).path().is_none());
    assert_eq!(app.editor.quicklist.entries(), &[entry(kept)]);
    assert_eq!(app.editor.quicklist.current(), Some(0));
    app.editor.replace_quicklist(Vec::new());
    app.editor.quit();
    assert!(app.close().await.is_empty());

    let mut app = start()?;
    assert!(app.editor.quicklist.entries().is_empty());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn quit_restores_split_proportions_and_positions_in_a_smaller_terminal() -> anyhow::Result<()>
{
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("workspace");
    fs::create_dir(&root)?;
    let root = stdx::path::canonicalize(root.canonicalize()?);
    let start =
        |width, height, no_restore| workspace_app(directory.path(), width, height, no_restore);
    let shared = root.join("shared.txt");
    let missing = root.join("missing.txt");
    let hidden = root.join("hidden.txt");
    let outside = directory.path().join("outside.txt");
    let line = format!("{}\n", "abcdefghij".repeat(7));
    fs::write(&shared, line.repeat(70))?;
    fs::write(&missing, "")?;
    fs::write(&hidden, "abcdef\n")?;
    fs::write(&outside, "outside\n")?;

    let mut app = start(100, 36, false)?;
    let shared_id = app.editor.open(&shared, Action::Replace)?;
    let left = app.editor.tree.focus();
    app.editor.open(&shared, Action::VerticalSplit)?;
    let right = app.editor.tree.focus();
    app.editor.open(&missing, Action::HorizontalSplit)?;
    let hidden_id = app.editor.open(&hidden, Action::Load)?;
    app.editor.open(&outside, Action::Load)?;
    app.editor.new_file(Action::Load);
    app.editor.resize_view(Dimension::Width, -10);
    app.editor.focus(right);
    doc_mut!(app.editor, &hidden_id).set_selection(right, Selection::point(5));

    let left_offset = ViewPosition {
        anchor: 10 * line.len(),
        horizontal_offset: 7,
        ..ViewPosition::default()
    };
    let right_offset = ViewPosition {
        anchor: 27 * line.len(),
        horizontal_offset: 8,
        ..ViewPosition::default()
    };
    let left_cursor = left_offset.anchor + line.len() + 14;
    let right_cursor = right_offset.anchor + line.len() + 16;
    let doc = doc_mut!(app.editor, &shared_id);
    doc.set_view_offset(left, left_offset);
    doc.set_selection(left, Selection::point(left_cursor));
    doc.set_view_offset(right, right_offset);
    doc.set_selection(right, Selection::point(right_cursor));
    let original_left_width = app.editor.tree.get(left).area.width;
    assert!(original_left_width > 50);

    let events = ui_core::input::parse_macro(":qa<ret>")?
        .into_iter()
        .map(|key| Ok(TerminalEvent::Key(tui::backend::native::adapt(key))));
    let mut events = futures_util::stream::iter(events);
    assert!(!app.event_loop_until_idle(&mut events).await);
    assert!(app.close().await.is_empty());

    let mut clean = start(70, 20, true)?;
    assert!(doc!(clean.editor).path().is_none());
    clean.editor.quit();
    assert!(clean.close().await.is_empty());

    fs::write(&hidden, "ab\n")?;
    for missing_exists in [true, false] {
        let mut app = start(70, 20, false)?;
        let paths: Vec<_> = app
            .editor
            .documents()
            .filter_map(|doc| doc.path())
            .collect();
        let expected = if missing_exists {
            vec![shared.as_path(), missing.as_path(), hidden.as_path()]
        } else {
            vec![shared.as_path(), hidden.as_path()]
        };
        assert_eq!(paths, expected);
        assert_eq!(
            app.editor.tree.views().count(),
            if missing_exists { 3 } else { 2 }
        );
        let (right, doc) = current_ref!(app.editor);
        let left = app
            .editor
            .tree
            .views()
            .find(|(view, _)| view.area.x == 0)
            .unwrap()
            .0;
        assert_eq!(right.document_id(), left.document_id());
        assert_eq!(doc.path(), Some(shared.as_path()));
        let expected_width = (u32::from(original_left_width) * 70 / 100) as u16;
        assert_eq!(left.area.width, expected_width);
        if missing_exists {
            let below = app
                .editor
                .tree
                .views()
                .find(|(view, _)| view.area.y > 0)
                .unwrap()
                .0;
            assert_eq!(below.area.x, right.area.x);
            assert_eq!(below.area.y, right.area.bottom());
        } else {
            assert_eq!(left.area.height, right.area.height);
        }
        let text = doc.text().slice(..);
        assert_eq!(doc.selection(left.id).primary().cursor(text), left_cursor);
        assert_eq!(doc.selection(right.id).primary().cursor(text), right_cursor);
        assert_eq!(doc.view_offset(left.id), left_offset);
        assert_eq!(doc.view_offset(right.id), right_offset);
        let hidden_doc = app.editor.document_by_path(&hidden).unwrap();
        assert_eq!(
            hidden_doc
                .selection(right.id)
                .primary()
                .cursor(hidden_doc.text().slice(..)),
            2
        );
        assert!(app.close().await.is_empty());
        if missing_exists {
            fs::remove_file(&missing)?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn workspace_restore_keeps_each_panes_jumplist_and_navigation_cursor() -> anyhow::Result<()> {
    fn cursor(editor: &Editor) -> usize {
        let (view, doc) = current_ref!(editor);
        doc.selection(view.id)
            .primary()
            .cursor(doc.text().slice(..))
    }

    let directory = tempfile::tempdir()?;
    let root = directory.path().join("workspace");
    fs::create_dir(&root)?;
    let root = stdx::path::canonicalize(root.canonicalize()?);
    let first = root.join("first.txt");
    let missing = root.join("missing.txt");
    let second = root.join("second.txt");
    fs::write(&first, "abcdefghijklmnop\n")?;
    fs::write(&missing, "missing\n")?;
    fs::write(&second, "0123456789\n")?;

    let start = || workspace_app(directory.path(), 80, 24, false);
    let mut app = start()?;
    let editor = &mut app.editor;
    editor.open(&first, Action::Replace)?;
    let left = editor.tree.focus();
    doc_mut!(editor).set_selection(left, Selection::point(3));
    editor.open(&missing, Action::Replace)?;
    editor.open(&second, Action::Replace)?;
    let selection = Selection::new(
        [Range::new(1, 3), Range::new(8, 6)].into_iter().collect(),
        1,
    );
    doc_mut!(editor).set_selection(left, selection.clone());
    editor.open(&first, Action::Replace)?;
    doc_mut!(editor).set_selection(left, Selection::point(13));
    editor.jump_backward(left, 1);
    assert_eq!(doc!(editor).selection(left), &selection);

    editor.open(&first, Action::VerticalSplit)?;
    let right = editor.tree.focus();
    doc_mut!(editor).set_selection(right, Selection::point(1));
    editor.open(&second, Action::Replace)?;
    doc_mut!(editor).set_selection(right, Selection::point(2));
    editor.quit();
    assert!(app.close().await.is_empty());

    fs::remove_file(missing)?;
    fs::write(&first, "abcdefgh\n")?;
    let mut app = start()?;
    let left = app
        .editor
        .tree
        .views()
        .find(|(view, focused)| !focused && view.area.x == 0)
        .unwrap()
        .0
        .id;

    let hidden = app.editor.document_by_path(&first).unwrap();
    let insert = Transaction::change(hidden.text(), [(0, 0, Some("+".into()))].into_iter());
    app.editor
        .apply_document_changes(hidden.id(), hidden.version(), insert.changes())?;

    press(&mut app, "<C-o>").await?;
    assert_eq!(doc!(app.editor).path(), Some(first.as_path()));
    assert_eq!(cursor(&app.editor), 2);
    press(&mut app, "<C-i>").await?;
    assert_eq!(doc!(app.editor).path(), Some(second.as_path()));
    assert_eq!(cursor(&app.editor), 2);

    app.editor.focus(left);
    press(&mut app, "<C-o>").await?;
    assert_eq!(doc!(app.editor).path(), Some(first.as_path()));
    assert_eq!(cursor(&app.editor), 4);
    press(&mut app, "<C-i>").await?;
    assert_eq!(doc!(app.editor).path(), Some(second.as_path()));
    assert_eq!(doc!(app.editor).selection(left), &selection);
    press(&mut app, "<C-i>").await?;
    assert_eq!(doc!(app.editor).path(), Some(first.as_path()));
    assert_eq!(cursor(&app.editor), 9);
    assert!(app.close().await.is_empty());
    Ok(())
}
