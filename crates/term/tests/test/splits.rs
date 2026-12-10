use super::*;

use stdx::path;
use view::tree::Direction;

#[tokio::test(flavor = "multi_thread")]
async fn split_commands_open_in_the_named_direction() -> anyhow::Result<()> {
    let mut config = helpers::test_config();
    config.keys = toml::from_str("[normal]\nA-left = 'split_left'\nA-up = 'split_up'")?;
    let mut app = helpers::AppBuilder::new().with_config(config).build()?;
    let original = app.editor.tree.focus();

    for (keys, direction) in [
        ("<C-w>s", Direction::Down),
        ("<C-w>S", Direction::Right),
        ("<space>ws", Direction::Down),
        ("<space>wS", Direction::Right),
        (":split-down<ret>", Direction::Down),
        (":split-right<ret>", Direction::Right),
        (":split-left<ret>", Direction::Left),
        (":split-up<ret>", Direction::Up),
        ("<A-left>", Direction::Left),
        ("<A-up>", Direction::Up),
    ] {
        helpers::keys(&mut app, keys).await?;
        helpers::assert_status_not_error(&app.editor);
        assert_eq!(app.editor.tree.views().count(), 2, "{keys}");
        let current = app.editor.tree.focus();
        assert_eq!(
            app.editor.tree.find_split_in_direction(original, direction),
            Some(current),
            "{keys}"
        );
        assert_eq!(
            app.editor.tree.get(current).document_id(),
            app.editor.tree.get(original).document_id()
        );
        helpers::keys(&mut app, "<C-w>q").await?;
        assert_eq!(app.editor.tree.focus(), original);
    }

    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn split_left_and_up_open_files_and_scratch_buffers() -> anyhow::Result<()> {
    let file = tempfile::NamedTempFile::new()?;
    for (name, direction) in [("left", Direction::Left), ("up", Direction::Up)] {
        let mut app = helpers::AppBuilder::new().build()?;
        let original = app.editor.tree.focus();

        helpers::keys(
            &mut app,
            &format!(":split-{name} \"{}\"<ret>", file.path().display()),
        )
        .await?;
        helpers::assert_status_not_error(&app.editor);
        let opened = app.editor.tree.focus();
        let doc = app
            .editor
            .document(app.editor.tree.get(opened).document_id())
            .unwrap();
        assert_eq!(doc.path().unwrap(), &path::normalize(file.path()));

        helpers::keys(&mut app, &format!(":split-{name}-new<ret>")).await?;
        helpers::assert_status_not_error(&app.editor);
        let scratch = app.editor.tree.focus();
        let tree = &app.editor.tree;
        assert_eq!(
            tree.find_split_in_direction(original, direction),
            Some(opened)
        );
        assert_eq!(
            tree.find_split_in_direction(opened, direction),
            Some(scratch)
        );
        assert!(app
            .editor
            .document(tree.get(scratch).document_id())
            .unwrap()
            .path()
            .is_none());
        assert!(app.close().await.is_empty());
    }

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn split_strategy_can_be_changed_through_runtime_commands() -> anyhow::Result<()> {
    let mut app = helpers::AppBuilder::new()
        .with_lang_loader(language::syntax::Loader::default())
        .build()?;
    // Leave a vertical group nested inside another vertical group by closing
    // its perpendicular sibling, then rebalance through the public command.
    helpers::keys(&mut app, "<C-w>v<C-w>s<C-w>k<C-w>v<C-w>j<C-w>q").await?;
    let original: Vec<_> = app
        .editor
        .tree
        .traverse()
        .map(|(id, view)| (id, view.area))
        .collect();
    assert_eq!(original.len(), 3);
    assert!(original[0].1.width > original[1].1.width);
    let focus = app.editor.tree.focus();

    helpers::keys(&mut app, ":set splits.strategy balanced<ret>").await?;
    helpers::assert_status_not_error(&app.editor);
    assert_eq!(
        app.editor.config().splits.strategy,
        editor_config::SplitStrategy::Balanced
    );
    assert_eq!(app.editor.tree.focus(), focus);
    let widths: Vec<_> = app
        .editor
        .tree
        .traverse()
        .map(|(_, view)| view.area.width)
        .collect();
    assert!(widths.iter().max().unwrap() - widths.iter().min().unwrap() <= 1);

    helpers::keys(&mut app, ":set splits.strategy equal-siblings<ret>").await?;
    helpers::assert_status_not_error(&app.editor);
    assert_eq!(
        app.editor
            .tree
            .traverse()
            .map(|(id, view)| (id, view.area))
            .collect::<Vec<_>>(),
        original
    );
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_split_write_quit_all() -> anyhow::Result<()> {
    let mut file1 = tempfile::NamedTempFile::new()?;
    let mut file2 = tempfile::NamedTempFile::new()?;
    let mut file3 = tempfile::NamedTempFile::new()?;

    let mut app = helpers::AppBuilder::new()
        .with_file(file1.path(), None)
        .build()?;

    test_key_sequences(
        &mut app,
        vec![
            (
                Some(&format!(
                    "ihello1<esc>:sp<ret>:o {}<ret>ihello2<esc>:sp<ret>:o {}<ret>ihello3<esc>",
                    file2.path().to_string_lossy(),
                    file3.path().to_string_lossy()
                )),
                Some(&|app| {
                    let docs: Vec<_> = app.editor.documents().collect();
                    assert_eq!(3, docs.len());

                    let doc1 = docs
                        .iter()
                        .find(|doc| doc.path().unwrap() == path::normalize(file1.path()))
                        .unwrap();

                    assert_eq!("hello1", doc1.text().to_string());

                    let doc2 = docs
                        .iter()
                        .find(|doc| doc.path().unwrap() == path::normalize(file2.path()))
                        .unwrap();

                    assert_eq!("hello2", doc2.text().to_string());

                    let doc3 = docs
                        .iter()
                        .find(|doc| doc.path().unwrap() == path::normalize(file3.path()))
                        .unwrap();

                    assert_eq!("hello3", doc3.text().to_string());

                    helpers::assert_status_not_error(&app.editor);
                    assert_eq!(3, app.editor.tree.views().count());
                }),
            ),
            (
                Some(":wqa<ret>"),
                Some(&|app| {
                    helpers::assert_status_not_error(&app.editor);
                    assert_eq!(0, app.editor.tree.views().count());
                }),
            ),
        ],
        true,
    )
    .await?;

    helpers::assert_file_has_content(&mut file1, &LineFeedHandling::Native.apply("hello1"))?;
    helpers::assert_file_has_content(&mut file2, &LineFeedHandling::Native.apply("hello2"))?;
    helpers::assert_file_has_content(&mut file3, &LineFeedHandling::Native.apply("hello3"))?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_split_write_quit_same_file() -> anyhow::Result<()> {
    let mut file = tempfile::NamedTempFile::new()?;
    let mut app = helpers::AppBuilder::new()
        .with_file(file.path(), None)
        .build()?;

    test_key_sequences(
        &mut app,
        vec![
            (
                Some("O<esc>ihello<esc>:sp<ret>ogoodbye<esc>"),
                Some(&|app| {
                    assert_eq!(2, app.editor.tree.views().count());
                    helpers::assert_status_not_error(&app.editor);

                    let mut docs: Vec<_> = app.editor.documents().collect();
                    assert_eq!(1, docs.len());

                    let doc = docs.pop().unwrap();

                    assert_eq!(
                        LineFeedHandling::Native.apply("hello\ngoodbye"),
                        doc.text().to_string()
                    );

                    assert!(doc.is_modified());
                }),
            ),
            (
                Some(":wq<ret>"),
                Some(&|app| {
                    helpers::assert_status_not_error(&app.editor);
                    assert_eq!(1, app.editor.tree.views().count());

                    let mut docs: Vec<_> = app.editor.documents().collect();
                    assert_eq!(1, docs.len());

                    let doc = docs.pop().unwrap();

                    assert_eq!(
                        LineFeedHandling::Native.apply("hello\ngoodbye"),
                        doc.text().to_string()
                    );

                    assert!(!doc.is_modified());
                }),
            ),
        ],
        false,
    )
    .await?;

    helpers::assert_file_has_content(&mut file, &LineFeedHandling::Native.apply("hello\ngoodbye"))?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_changes_in_splits_apply_to_all_views() -> anyhow::Result<()> {
    // See <https://github.com/helix-editor/helix/issues/4732>.
    // Transactions must be applied to any view that has the changed document open.
    // This sequence would panic since the jumplist entry would be modified in one
    // window but not the other. Attempting to update the changelist in the other
    // window would cause a panic since it would point outside of the document.

    // The key sequence here:
    // * <C-w>v       Create a vertical split of the current buffer.
    //                Both views look at the same doc.
    // * [<space>     Add a line ending to the beginning of the document.
    //                The cursor is now at line 2 in window 2.
    // * <C-s>        Save that selection to the jumplist in window 2.
    // * <C-w>w       Switch to window 1.
    // * kd           Delete line 1 in window 1.
    // * <C-w>q       Close window 1, focusing window 2.
    // * d            Delete line 1 in window 2.
    //
    // This panicked in the past because the jumplist entry on line 2 of window 2
    // was not updated and after the `kd` step, pointed outside of the document.
    test((
        "#[|]#",
        "<C-w>v[<space><C-s><C-w>wkd<C-w>qd",
        "#[|]#",
        LineFeedHandling::AsIs,
    ))
    .await?;

    // Transactions are applied to the views for windows lazily when they are focused.
    // This case panics if the transactions and inversions are not applied in the
    // correct order as we switch between windows.
    test((
        "#[|]#",
        "[<space>[<space>[<space><C-w>vuuu<C-w>wUUU<C-w>quuu",
        "#[|]#",
        LineFeedHandling::AsIs,
    ))
    .await?;

    // See <https://github.com/helix-editor/helix/issues/4957>.
    // This sequence undoes part of the history and then adds new changes, creating a
    // new branch in the history tree. `View::sync_changes` applies transactions down
    // and up to the lowest common ancestor in the path between old and new revision
    // numbers. If we apply these up/down transactions in the wrong order, this case
    // panics.
    // The key sequence:
    // * 3[<space>    Create three empty lines so we are at the end of the document.
    // * <C-w>v<C-s>  Create a split and save that point at the end of the document
    //                in the jumplist.
    // * <C-w>w       Switch back to the first window.
    // * uu           Undo twice (not three times which would bring us back to the
    //                root of the tree).
    // * 3[<space>    Create three empty lines. Now the end of the document is past
    //                where it was on step 1.
    // * <C-w>q       Close window 1, focusing window 2 and causing a sync. This step
    //                panics if we don't apply in the right order.
    // * %d           Clean up the buffer.
    test((
        "#[|]#",
        "3[<space><C-w>v<C-s><C-w>wuu3[<space><C-w>q%d",
        "#[|]#",
        LineFeedHandling::AsIs,
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_changes_in_splits_jumplist_sync() -> anyhow::Result<()> {
    // See <https://github.com/helix-editor/helix/issues/9833>
    // When jumping backwards (<C-o>) switches between two documents, we need to
    // ensure that the current view has been synced with all changes to the
    // document that occurred since the last time the view focused this document.
    // If the view isn't synced then this case panics since we try to form a
    // selection on "test" (which was deleted in the other view).
    test((
        "#[test|]#",
        "<C-w>sgf<C-w>wd<C-w>w<C-o><C-w>qd",
        "#[|]#",
        LineFeedHandling::AsIs,
    ))
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_reload_all_with_split_jumplist() -> anyhow::Result<()> {
    // See reproduction from <https://github.com/helix-editor/helix/issues/9830>
    //
    // The key sequence:
    // * <C-w>s   Horizontal split: two views on the same document.
    // * ]<space> Add an empty line below, growing the document.
    // * %        Select the whole document.
    // * 2G       Go to line 2. `goto_line` calls `push_jump`, recording a jump
    //            whose selection is valid at the *current* (grown) revision.
    // * ms/      Surround-add `/`, growing the document again.
    // * :rla!    reload-all!: re-reads the file from disk (shrinking the buffer
    //            back to its original contents) but only syncs the first view of
    //            each document, leaving the other split's `doc_revisions` stale.
    // * %J       Select-all and join, forcing a sync of the stale view.
    //
    // On the unfixed code the jumplist entry recorded by `2G` is left ahead of
    // the stale view's `doc_revisions`; once that view is synced, the entry is
    // mapped through a changeset whose pre-image predates it and
    // `ChangeSet::update_positions` panics.
    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new()?;
    // `:reload-all!` re-reads from disk, so the file must have on-disk contents
    // for the reload to shrink the (grown) buffer back down.
    file.write_all(b"line1\nline2\nline3\n")?;
    file.flush()?;

    let mut app = helpers::AppBuilder::new()
        .with_file(file.path(), None)
        .build()?;

    test_key_sequence(
        &mut app,
        // The trailing `<C-w>q` closes the split so a single window remains for
        // the harness's automatic `:q!` teardown. It also exercises the sync
        // that runs when a window is closed.
        Some("<C-w>s]<space>%2Gms/:rla!<ret>%J<C-w>q"),
        Some(&|app| {
            helpers::assert_status_not_error(&app.editor);
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn mouse_wheel_scrolls_the_hovered_split_without_changing_focus() -> anyhow::Result<()> {
    #[cfg(windows)]
    use crossterm::event::{Event, MouseEvent, MouseEventKind};
    #[cfg(not(windows))]
    use termina::event::{Event, MouseEvent, MouseEventKind};

    let file = tempfile::NamedTempFile::new()?;
    std::fs::write(file.path(), "line\n".repeat(100))?;
    let mut app = helpers::AppBuilder::new()
        .with_file(file.path(), None)
        .build()?;
    let (view, doc) = view::current_ref!(app.editor);
    let (first, id) = (view.id, doc.id());
    app.editor.switch(id, view::editor::Action::VerticalSplit);
    app.editor.enter_insert_mode();
    helpers::run_event_loop_until_idle(&mut app).await;
    let focused = app.editor.tree.focus();
    let doc = app.editor.document(id).unwrap();
    let area = app.editor.tree.get(first).inner_area(doc);
    let selection = doc.selection(focused).clone();
    let offset = doc.view_offset(focused);
    #[cfg(not(windows))]
    let modifiers = termina::event::Modifiers::empty();
    #[cfg(windows)]
    let modifiers = crossterm::event::KeyModifiers::empty();
    app.handle_terminal_events(Ok(Event::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: area.x + 1,
        row: area.y + 1,
        modifiers,
    })))
    .await;
    assert_eq!(app.editor.tree.focus(), focused);
    assert_eq!(app.editor.mode(), view::document::Mode::Insert);
    let doc = app.editor.document(id).unwrap();
    assert!(doc.view_offset(first).anchor > 0);
    assert_eq!(doc.selection(focused), &selection);
    assert_eq!(doc.view_offset(focused), offset);
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn mouse_selection_requires_a_text_press_before_dragging_or_yanking() -> anyhow::Result<()> {
    #[cfg(windows)]
    use crossterm::event::{
        Event, KeyModifiers as Modifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    #[cfg(not(windows))]
    use termina::event::{Event, Modifiers, MouseButton, MouseEvent, MouseEventKind};

    let mut config = term::config::Config::default();
    config.editor.mouse.yank_register = 'a';
    let mut app = helpers::AppBuilder::new()
        .with_config(config)
        .with_input_text("#[abc|]#def\n")
        .build()?;
    app.editor.registers.write('a', vec!["original".into()])?;
    let (view, doc) = view::current_ref!(app.editor);
    let (view_id, doc_id) = (view.id, doc.id());
    let area = view.inner_area(doc);
    let selected = doc.selection(view_id).clone();
    let mouse = |kind, column| {
        Ok(Event::Mouse(MouseEvent {
            kind,
            column,
            row: area.y,
            modifiers: Modifiers::empty(),
        }))
    };
    let down = MouseEventKind::Down(MouseButton::Left);
    let drag = MouseEventKind::Drag(MouseButton::Left);
    let up = MouseEventKind::Up(MouseButton::Left);

    app.handle_terminal_events(mouse(down, area.x - 1)).await;
    app.handle_terminal_events(mouse(up, area.x - 1)).await;
    assert_eq!(
        app.editor.registers.read('a').unwrap().next().as_deref(),
        Some("original")
    );

    app.handle_terminal_events(mouse(drag, area.x + 4)).await;
    assert_eq!(
        app.editor.document(doc_id).unwrap().selection(view_id),
        &selected
    );

    app.handle_terminal_events(mouse(down, area.x)).await;
    app.handle_terminal_events(mouse(drag, area.x + 3)).await;
    app.handle_terminal_events(mouse(up, area.x + 3)).await;
    assert_eq!(
        app.editor.registers.read('a').unwrap().next().as_deref(),
        Some("abcd")
    );
    Ok(())
}

async fn assert_rotate_view_reverse_binding(
    keys: &str,
    expected_line: usize,
) -> anyhow::Result<()> {
    let file = helpers::temp_file_with_contents("one\ntwo\nthree\n")?;
    let mut app = helpers::AppBuilder::new()
        .with_file(file.path(), None)
        .build()?;

    test_key_sequence(
        &mut app,
        Some(keys),
        Some(&|app| {
            let (view, doc) = view::current_ref!(app.editor);
            let line = doc
                .selection(view.id)
                .primary()
                .cursor_line(doc.text().slice(..));

            assert_eq!(expected_line, line);
            helpers::assert_status_not_error(&app.editor);
            assert_eq!(1, app.editor.tree.views().count());
        }),
        false,
    )
    .await?;

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn test_rotate_view_reverse_ctrl_w_binding() -> anyhow::Result<()> {
    assert_rotate_view_reverse_binding("<C-w>vj<C-w>vj<C-w>W<C-w>W<C-w>o", 0).await
}

#[tokio::test(flavor = "multi_thread")]
async fn test_rotate_view_reverse_space_w_binding() -> anyhow::Result<()> {
    assert_rotate_view_reverse_binding("<C-w>vj<C-w>v<space>wW<C-w>o", 1).await
}

#[tokio::test(flavor = "multi_thread")]
async fn shifted_arrows_swap_splits_in_both_window_prefixes() -> anyhow::Result<()> {
    let docs_in_screen_order = |app: &term::application::TestApplication| {
        let mut panes: Vec<_> = app
            .editor
            .tree
            .views()
            .map(|(view, _)| (view.area.y, view.area.x, view.document_id()))
            .collect();
        panes.sort_by_key(|(y, x, _)| (*y, *x));
        panes.into_iter().map(|(_, _, id)| id).collect::<Vec<_>>()
    };
    for (action, outward, inward) in [
        (
            view::editor::Action::VerticalSplit,
            "<C-w><S-left>",
            "<space>w<S-right>",
        ),
        (
            view::editor::Action::HorizontalSplit,
            "<C-w><S-up>",
            "<space>w<S-down>",
        ),
    ] {
        let mut app = AppBuilder::new().build()?;
        let first = view::current_ref!(app.editor).1.id();
        let second = app.editor.new_file(action);
        keys(&mut app, outward).await?;
        assert_eq!(docs_in_screen_order(&app), [second, first]);
        keys(&mut app, inward).await?;
        assert_eq!(docs_in_screen_order(&app), [first, second]);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn resize_mode_moves_boundaries_with_defaults_and_exact_counts() -> anyhow::Result<()> {
    let widths = |app: &term::application::TestApplication| {
        let mut panes: Vec<_> = app
            .editor
            .tree
            .views()
            .map(|(view, _)| (view.area.x, view.area.width))
            .collect();
        panes.sort();
        panes
            .into_iter()
            .map(|(_, width)| width)
            .collect::<Vec<_>>()
    };
    let heights = |app: &term::application::TestApplication| {
        let mut panes: Vec<_> = app
            .editor
            .tree
            .views()
            .map(|(view, _)| (view.area.y, view.area.height))
            .collect();
        panes.sort();
        panes
            .into_iter()
            .map(|(_, height)| height)
            .collect::<Vec<_>>()
    };

    for prefix in ["<C-w>", "<space>w"] {
        let mut app = AppBuilder::new().build()?;
        app.editor.new_file(view::editor::Action::VerticalSplit);
        let even = widths(&app);
        let [left, right] = even[..] else {
            panic!("two columns: {even:?}")
        };

        // The mode stays active for every key until Enter.
        keys(&mut app, &format!("{prefix}rlll<right><ret>")).await?;
        assert_eq!(widths(&app), [left + 20, right - 20]);
        keys(&mut app, &format!("{prefix}rhh<ret>")).await?;
        assert_eq!(widths(&app), [left + 10, right - 10]);

        // A count typed inside the mode is an exact cell amount.
        keys(&mut app, &format!("{prefix}r3h<ret>")).await?;
        assert_eq!(widths(&app), [left + 7, right - 7]);

        keys(&mut app, &format!("{prefix}r1h<ret>")).await?;
        assert_eq!(widths(&app), [left + 6, right - 6]);

        // From the left pane, right grows and left shrinks. A count is consumed
        // by the first resize, and the next key uses the default again.
        keys(&mut app, &format!("{prefix}h{prefix}r3l<right><ret>")).await?;
        assert_eq!(widths(&app), [left + 14, right - 14]);
        keys(&mut app, &format!("{prefix}rh<left><ret>")).await?;
        assert_eq!(widths(&app), [left + 4, right - 4]);
        keys(&mut app, &format!("{prefix}=")).await?;
        assert_eq!(widths(&app), even);
        helpers::assert_status_not_error(&app.editor);
    }

    let mut app = AppBuilder::new().build()?;
    app.editor.new_file(view::editor::Action::HorizontalSplit);
    let even = heights(&app);
    let [top, bottom] = even[..] else {
        panic!("two rows: {even:?}")
    };
    keys(&mut app, "<C-w>rkk<up>j<ret>").await?;
    assert_eq!(heights(&app), [top - 4, bottom + 4]);
    keys(&mut app, "<C-w>r1j<ret>").await?;
    assert_eq!(heights(&app), [top - 3, bottom + 3]);
    keys(&mut app, "<C-w>k<C-w>rj<down><ret>").await?;
    assert_eq!(heights(&app), [top + 1, bottom - 1]);
    keys(&mut app, "<C-w>r=<ret>").await?;
    assert_eq!(heights(&app), even);
    helpers::assert_status_not_error(&app.editor);
    Ok(())
}

fn split_areas(
    app: &term::application::TestApplication,
) -> Vec<(view::ViewId, view::graphics::Rect)> {
    app.editor
        .tree
        .views()
        .map(|(view, _)| (view.id, view.area))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn resize_mode_confirms_or_restores_the_entry_layout() -> anyhow::Result<()> {
    for prefix in ["<C-w>", "<space>w"] {
        for select in [false, true] {
            let mut app = AppBuilder::new().build()?;
            app.editor.new_file(view::editor::Action::VerticalSplit);
            app.editor.new_file(view::editor::Action::HorizontalSplit);
            if select {
                keys(&mut app, "v").await?;
            }
            let original = split_areas(&app);
            let focus = app.editor.tree.focus();

            keys(&mut app, &format!("{prefix}r3h1k")).await?;
            assert_ne!(split_areas(&app), original);
            assert!(app.editor.autoinfo.is_some());
            keys(&mut app, "<esc>").await?;
            assert_eq!(split_areas(&app), original);
            assert!(app.editor.autoinfo.is_none());

            keys(&mut app, &format!("{prefix}r3h1k<ret>")).await?;
            let confirmed = split_areas(&app);
            assert_ne!(confirmed, original);
            assert!(app.editor.autoinfo.is_none());

            // Equalizing is part of the same resize session. Cancel restores
            // the last confirmed, uneven layout rather than the initial one.
            keys(&mut app, &format!("{prefix}r=")).await?;
            assert_ne!(split_areas(&app), confirmed);
            keys(&mut app, "19<esc>").await?;
            assert_eq!(split_areas(&app), confirmed);
            assert_eq!(app.interaction.count, None);
            assert_eq!(app.editor.tree.focus(), focus);

            // Both exit keys return input to the editor without leaking a count.
            keys(&mut app, "iX<esc>").await?;
            assert_eq!(
                view::current_ref!(app.editor).1.text().to_string(),
                format!("X{}", editor_core::NATIVE_LINE_ENDING.as_str())
            );
            assert_eq!(split_areas(&app), confirmed);
            helpers::assert_status_not_error(&app.editor);
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn paste_dismisses_resize_mode_and_restores_the_layout() -> anyhow::Result<()> {
    #[cfg(windows)]
    use crossterm::event::Event;
    #[cfg(not(windows))]
    use termina::event::Event;

    let mut app = AppBuilder::new().build()?;
    app.editor.new_file(view::editor::Action::VerticalSplit);
    let original = split_areas(&app);
    keys(&mut app, "<C-w>r3h").await?;
    assert_ne!(split_areas(&app), original);
    app.handle_terminal_events(Ok(Event::Paste("X".into())))
        .await;
    assert_eq!(split_areas(&app), original);
    assert!(app.editor.autoinfo.is_none());
    keys(&mut app, "iY<esc>").await?;
    assert_eq!(
        view::current_ref!(app.editor).1.text().to_string(),
        format!("YX{}", editor_core::NATIVE_LINE_ENDING.as_str())
    );
    helpers::assert_status_not_error(&app.editor);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn resize_mode_exit_clears_pending_counts_even_without_splits() -> anyhow::Result<()> {
    for exit in ["<ret>", "<esc>"] {
        let mut app = AppBuilder::new().build()?;
        let original = split_areas(&app);
        keys(&mut app, &format!("<C-w>r999h12{exit}iX<esc>")).await?;
        assert_eq!(split_areas(&app), original);
        assert!(app.editor.autoinfo.is_none());
        assert_eq!(app.interaction.count, None);
        assert_eq!(
            view::current_ref!(app.editor).1.text().to_string(),
            format!("X{}", editor_core::NATIVE_LINE_ENDING.as_str())
        );
        helpers::assert_status_not_error(&app.editor);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn minimum_split_sizes_survive_terminal_resizes_and_new_splits() -> anyhow::Result<()> {
    use view::editor::Action;
    use view::tree::Tree;

    for (action, key) in [(Action::VerticalSplit, "l"), (Action::HorizontalSplit, "k")] {
        let mut app = AppBuilder::new().build()?;
        app.editor.new_file(action);
        keys(&mut app, &format!("<C-w>r1000{key}<ret>")).await?;

        let area = app.editor.tree.area();
        app.editor.resize(view::graphics::Rect {
            width: 41,
            height: 9,
            ..area
        });
        for add_split in [false, true] {
            if add_split {
                app.editor.new_file(action);
            }
            assert!(app.editor.tree.views().all(|(pane, _)| {
                pane.area.width >= Tree::MIN_PANE_WIDTH && pane.area.height >= Tree::MIN_PANE_HEIGHT
            }));
            helpers::assert_status_not_error(&app.editor);
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn key_sequence_stops_after_closing_last_view() -> anyhow::Result<()> {
    for keys in ["<C-q>", "i<C-q>"] {
        let mut config = test_config();
        let source = r#"
            [keys.normal]
            C-q = ["close_view", "normal_mode"]
            [keys.insert]
            C-q = ["close_view", "normal_mode"]
        "#
        .to_owned();
        config.keys = Config::load(Ok(&source), Err(term::config::ConfigLoadError::default()))
            .unwrap()
            .keys;
        let mut app = AppBuilder::new().with_config(config).build()?;
        test_key_sequence(
            &mut app,
            Some(keys),
            Some(&|app| assert!(app.editor.should_close())),
            true,
        )
        .await?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn startup_preserves_requested_positions_and_focus_with_and_without_splits(
) -> anyhow::Result<()> {
    let first = tempfile::NamedTempFile::new()?;
    let second = tempfile::NamedTempFile::new()?;
    let text = "first line\nsecond line\nthird line\n";
    std::fs::write(first.path(), text)?;
    std::fs::write(second.path(), text)?;
    let first_pos = editor_core::Position::new(1, 3);
    let second_pos = editor_core::Position::new(2, 5);
    for layout in [
        None,
        Some(view::tree::Layout::Horizontal),
        Some(view::tree::Layout::Vertical),
    ] {
        let mut builder = AppBuilder::new()
            .with_file(first.path(), Some(first_pos))
            .with_file(second.path(), Some(second_pos));
        if let Some(layout) = layout {
            builder = builder.with_split(layout);
        }
        let mut app = builder.build()?;
        let (focused_view, focused_doc) = view::current_ref!(app.editor);
        assert_eq!(
            focused_doc.path().unwrap(),
            stdx::path::canonicalize(first.path())
        );
        assert_eq!(
            app.editor.tree.views().count(),
            if layout.is_some() { 2 } else { 1 }
        );
        let focused_view = focused_view.id;
        for (path, position) in [(first.path(), first_pos), (second.path(), second_pos)] {
            let doc = app
                .editor
                .document_by_path(stdx::path::canonicalize(path))
                .unwrap();
            let view_id = app
                .editor
                .tree
                .views()
                .find(|(pane, _)| pane.document_id() == doc.id())
                .map_or(focused_view, |(pane, _)| pane.id);
            assert_eq!(
                doc.selection(view_id)
                    .primary()
                    .cursor(doc.text().slice(..)),
                editor_core::pos_at_coords(doc.text().slice(..), position, true)
            );
        }
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn startup_skips_irregular_files_before_focusing_the_first_valid_split() -> anyhow::Result<()>
{
    let directory = tempfile::tempdir()?;
    let first = directory.path().join("first.txt");
    let second = directory.path().join("second.txt");
    std::fs::write(&first, "first\n")?;
    std::fs::write(&second, "second\n")?;
    for layout in [view::tree::Layout::Horizontal, view::tree::Layout::Vertical] {
        let mut app = AppBuilder::new()
            .with_file("/dev/null", None)
            .with_file(&first, None)
            .with_file(&second, None)
            .with_split(layout)
            .build()?;
        let (_, doc) = view::current_ref!(app.editor);
        assert_eq!(doc.path().unwrap(), stdx::path::canonicalize(&first));
        assert_eq!(app.editor.tree.views().count(), 2);
        assert_eq!(app.editor.documents().count(), 2);
        assert!(app.close().await.is_empty());
    }
    Ok(())
}
