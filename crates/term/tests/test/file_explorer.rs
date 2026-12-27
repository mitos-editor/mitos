//! File explorer actions through real keys: create, move, copy, delete and yank paths.
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use term::application::TestApplication;
use view::{current_ref, editor::Action};

use super::helpers::{keys, test_config, AppBuilder};

/// An app editing `a.txt` in a fresh directory with `b.txt` and `sub/c.txt` beside it,
/// with the explorer open on that directory.
async fn explorer() -> anyhow::Result<(TestApplication, tempfile::TempDir, PathBuf)> {
    let dir = tempfile::tempdir()?;
    let root = stdx::path::canonicalize(dir.path());
    std::fs::write(root.join("a.txt"), "a\n")?;
    std::fs::write(root.join("b.txt"), "b\n")?;
    std::fs::create_dir(root.join("sub"))?;
    std::fs::write(root.join("sub/c.txt"), "c\n")?;
    let mut app = AppBuilder::new().with_config(test_config()).build()?;
    app.editor.open(&root.join("a.txt"), Action::Replace)?;
    keys(&mut app, "<space>E").await?;
    Ok((app, dir, root))
}

fn screen(app: &TestApplication) -> String {
    let buffer = app.terminal_backend().buffer();
    buffer
        .content
        .chunks(buffer.area.width as usize)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Settle the event loop until the rendered screen satisfies `done`.
async fn wait_for(app: &mut TestApplication, done: impl Fn(&str) -> bool) -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !done(&screen(app)) {
            keys(app, "").await?;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        anyhow::Ok(())
    })
    .await
    .map_err(|_| anyhow::anyhow!("timed out; screen:\n{}", screen(app)))?
}

/// Filter the explorer to one entry, so the following action applies to it.
async fn select(app: &mut TestApplication, name: &str) -> anyhow::Result<()> {
    // `C-u` pages the picker; `C-w` clears a query without path separators.
    keys(app, &format!("<C-w><C-w>{name}")).await
}

fn names(root: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test(flavor = "multi_thread")]
async fn alt_a_opens_matching_files_from_either_picker() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = stdx::path::canonicalize(dir.path());
    for name in ["start.txt", "match-a.txt", "match-b.txt", "other.txt"] {
        std::fs::write(root.join(name), name)?;
    }
    std::fs::create_dir(root.join("match-dir"))?;

    for (open, title) in [("<space>F", "Files"), ("<space>E", "File Explorer")] {
        let mut app = AppBuilder::new().with_config(test_config()).build()?;
        app.editor.open(&root.join("start.txt"), Action::Replace)?;
        keys(&mut app, open).await?;
        keys(&mut app, "match").await?;
        wait_for(&mut app, |screen| {
            screen.contains("match-a.txt")
                && screen.contains("match-b.txt")
                && !screen.contains("other.txt")
        })
        .await?;
        keys(&mut app, "<A-a>").await?;
        assert!(app
            .editor
            .document_id_by_path(&root.join("match-a.txt"))
            .is_some());
        assert!(app
            .editor
            .document_id_by_path(&root.join("match-b.txt"))
            .is_some());
        assert!(app
            .editor
            .document_id_by_path(&root.join("other.txt"))
            .is_none());
        assert_eq!(app.editor.documents().count(), 3);
        let (_, doc) = current_ref!(app.editor);
        assert!(["match-a.txt", "match-b.txt"]
            .iter()
            .any(|name| doc.path() == Some(root.join(name).as_path())));
        assert_eq!(app.editor.tree.views().count(), 1);
        assert!(!screen(&app).contains(title));
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn alt_a_confirms_large_batches_before_opening_files() -> anyhow::Result<()> {
    let (mut app, _dir, root) = explorer().await?;
    keys(&mut app, "<esc>").await?;
    for i in 0..51 {
        std::fs::write(root.join(format!("batch-{i:02}.txt")), "")?;
    }
    keys(&mut app, "<space>Ebatch").await?;
    wait_for(&mut app, |screen| screen.contains("51/55")).await?;
    keys(&mut app, "<A-a>").await?;
    assert!(screen(&app).contains("Open 51 buffers?"));
    assert_eq!(app.editor.documents().count(), 1);
    keys(&mut app, "<esc>").await?;
    assert!(screen(&app).contains("batch-00.txt"));
    assert_eq!(app.editor.documents().count(), 1);

    keys(&mut app, "<A-a>y<ret>").await?;
    assert_eq!(app.editor.documents().count(), 52);
    assert!(!screen(&app).contains("File Explorer"));
    keys(&mut app, "<space>'").await?;
    assert!(screen(&app).contains("batch-00.txt"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn left_and_right_change_directory_until_a_query_is_typed() -> anyhow::Result<()> {
    // The preview lists directories too, so only look at the results beside it.
    fn results(screen: &str) -> String {
        screen
            .lines()
            .map(|line| line.chars().take(line.chars().count() / 2).collect())
            .collect::<Vec<String>>()
            .join("\n")
    }
    let (mut app, _dir, root) = explorer().await?;
    // `../` is listed first and is not entered with Right, so Right cannot undo itself.
    keys(&mut app, "<right>").await?;
    wait_for(&mut app, |screen| results(screen).contains("sub/")).await?;
    keys(&mut app, "<down><right>").await?;
    wait_for(&mut app, |screen| {
        let results = results(screen);
        results.contains("c.txt") && !results.contains("b.txt")
    })
    .await?;
    keys(&mut app, "<left>").await?;
    wait_for(&mut app, |screen| {
        let results = results(screen);
        results.contains("sub/") && results.contains("b.txt")
    })
    .await?;
    // With a query, the arrow keys move its cursor: "btxt" becomes "b.txt".
    keys(&mut app, "btxt<left><left><left><left><right>.").await?;
    wait_for(&mut app, |screen| {
        let results = results(screen);
        results.contains("> b.txt") && !results.contains("sub/")
    })
    .await?;
    keys(&mut app, "<ret>").await?;
    assert_eq!(
        current_ref!(app.editor).1.path().and_then(Path::file_name),
        Some("b.txt".as_ref())
    );
    // On a file, Right opens it like Enter does and closes the explorer.
    keys(&mut app, "<space>E").await?;
    wait_for(&mut app, |screen| results(screen).contains("sub/")).await?;
    keys(&mut app, "<down><down><right>").await?;
    assert_eq!(
        current_ref!(app.editor).1.path().and_then(Path::file_name),
        Some("a.txt".as_ref())
    );
    wait_for(&mut app, |screen| !results(screen).contains("sub/")).await?;
    assert!(app.editor.document_by_path(root.join("b.txt")).is_some());
    assert_eq!(app.editor.tree.views().count(), 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn alt_n_creates_files_and_directories_in_the_shown_directory() -> anyhow::Result<()> {
    let (mut app, _dir, root) = explorer().await?;
    keys(&mut app, "<A-n>new.txt<ret>").await?;
    assert!(root.join("new.txt").is_file());
    // A trailing separator creates a directory, with missing parents.
    keys(&mut app, "<A-n>deep/er/<ret>").await?;
    assert!(root.join("deep/er").is_dir());
    // The explorer lists the new entries without a file watcher event.
    wait_for(&mut app, |screen| {
        screen.contains("new.txt") && screen.contains("deep/")
    })
    .await?;
    // An existing path is never replaced.
    keys(&mut app, "<A-n>b.txt<ret>").await?;
    assert_eq!(std::fs::read_to_string(root.join("b.txt"))?, "b\n");
    assert!(screen(&app).contains("already exists"), "{}", screen(&app));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn alt_m_renames_before_the_extension_and_retargets_open_buffers() -> anyhow::Result<()> {
    let (mut app, _dir, root) = explorer().await?;
    select(&mut app, "a.txt").await?;
    // The prompt holds the path with the cursor before `.txt`.
    keys(&mut app, "<A-m>-renamed<ret>").await?;
    assert_eq!(names(&root), ["a-renamed.txt", "b.txt", "sub"]);
    let (_, doc) = current_ref!(app.editor);
    assert_eq!(doc.path(), Some(root.join("a-renamed.txt").as_path()));
    // An existing destination is never overwritten by a move.
    select(&mut app, "b.txt").await?;
    keys(&mut app, "<A-m><C-e><C-u>").await?;
    keys(
        &mut app,
        &format!("{}<ret>", root.join("a-renamed.txt").display()),
    )
    .await?;
    assert_eq!(std::fs::read_to_string(root.join("a-renamed.txt"))?, "a\n");
    assert_eq!(std::fs::read_to_string(root.join("b.txt"))?, "b\n");
    assert!(screen(&app).contains("already exists"), "{}", screen(&app));
    // Moving onto a directory moves into it.
    select(&mut app, "b.txt").await?;
    keys(&mut app, "<A-m><C-e><C-u>").await?;
    keys(&mut app, &format!("{}<ret>", root.join("sub").display())).await?;
    assert!(
        root.join("sub/b.txt").is_file(),
        "{:?}\n{}",
        names(&root),
        screen(&app)
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn rename_preserves_unicode_extensions() -> anyhow::Result<()> {
    let (mut app, _dir, root) = explorer().await?;
    for (index, extension) in ["é", "e\u{301}", "👩‍💻"].into_iter().enumerate() {
        let source = format!("file{index}.{extension}");
        std::fs::write(root.join(&source), "contents\n")?;
        keys(&mut app, "<esc><space>E").await?;
        select(&mut app, &source).await?;
        keys(&mut app, "<A-m>-renamed<ret>").await?;
        assert_eq!(
            std::fs::read_to_string(root.join(format!("file{index}-renamed.{extension}")))?,
            "contents\n"
        );
        assert!(!root.join(source).exists());
    }
    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn path_prompts_preserve_spaces_in_filenames() -> anyhow::Result<()> {
    let (mut app, _dir, root) = explorer().await?;
    keys(&mut app, "<A-n> padded.txt <ret>").await?;
    assert!(root.join(" padded.txt ").is_file());
    select(&mut app, "a.txt").await?;
    keys(&mut app, "<A-m><C-e><C-u>").await?;
    keys(
        &mut app,
        &format!("{}<ret>", root.join(" renamed.txt ").display()),
    )
    .await?;
    assert!(root.join(" renamed.txt ").is_file());
    assert!(!root.join("a.txt").exists());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn create_uses_the_directory_after_navigation_even_without_a_selection() -> anyhow::Result<()>
{
    let (mut app, _dir, root) = explorer().await?;
    select(&mut app, "sub").await?;
    keys(&mut app, "<ret>").await?;
    select(&mut app, "no-matches").await?;
    keys(&mut app, "<A-n>new.txt<ret>").await?;
    assert!(root.join("sub/new.txt").is_file());
    assert!(!root.join("new.txt").exists());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn alt_c_copies_files_but_not_directories() -> anyhow::Result<()> {
    let (mut app, _dir, root) = explorer().await?;
    select(&mut app, "b.txt").await?;
    keys(&mut app, "<A-c>-copy<ret>").await?;
    assert_eq!(std::fs::read_to_string(root.join("b-copy.txt"))?, "b\n");
    assert!(root.join("b.txt").is_file());
    wait_for(&mut app, |screen| screen.contains("b-copy.txt")).await?;

    // Copying onto an existing file is refused and leaves it alone.
    select(&mut app, "b.txt").await?;
    keys(&mut app, "<A-c><C-e><C-u>").await?;
    keys(&mut app, &format!("{}<ret>", root.join("a.txt").display())).await?;
    assert_eq!(std::fs::read_to_string(root.join("a.txt"))?, "a\n");
    assert!(screen(&app).contains("already exists"), "{}", screen(&app));

    select(&mut app, "sub").await?;
    keys(&mut app, "<A-c>").await?;
    assert!(
        screen(&app).contains("Copying directories is not supported"),
        "{}",
        screen(&app)
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn alt_d_deletes_only_after_yes_and_removes_directories_with_their_contents(
) -> anyhow::Result<()> {
    let (mut app, _dir, root) = explorer().await?;
    select(&mut app, "b.txt").await?;
    keys(&mut app, "<A-d>n<ret>").await?;
    assert!(root.join("b.txt").exists());
    keys(&mut app, "<A-d><esc>").await?;
    assert!(root.join("b.txt").exists());
    keys(&mut app, "<A-d>y<ret>").await?;
    assert!(!root.join("b.txt").exists());

    select(&mut app, "sub").await?;
    keys(&mut app, "<A-d>").await?;
    assert!(
        screen(&app).contains("and its contents?"),
        "{}",
        screen(&app)
    );
    keys(&mut app, "y<ret>").await?;
    assert_eq!(names(&root), ["a.txt"]);
    wait_for(&mut app, |screen| !screen.contains("sub/")).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn parent_entry_cannot_be_moved_or_deleted_and_alt_y_yanks_paths() -> anyhow::Result<()> {
    let (mut app, _dir, root) = explorer().await?;
    select(&mut app, "..").await?;
    for action in ["<A-m>", "<A-c>", "<A-d>"] {
        keys(&mut app, action).await?;
        assert!(screen(&app).contains("Select a file or directory first"));
    }
    assert_eq!(names(&root), ["a.txt", "b.txt", "sub"]);

    select(&mut app, "b.txt").await?;
    keys(&mut app, "<A-y>").await?;
    let yanked: Vec<_> = app
        .editor
        .registers
        .read('"')
        .expect("default register")
        .map(|value| value.into_owned())
        .collect();
    let expected = stdx::path::get_relative_path(root.join("b.txt"));
    assert_eq!(yanked, [expected.to_string_lossy().into_owned()]);
    Ok(())
}
