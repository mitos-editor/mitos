use std::{path::PathBuf, time::Duration};

use super::helpers::{keys, screen, test_config, test_syntax_loader};
use editor_core::Selection;
use stdx::rope::RopeExt;
use term::{application::TestApplication, args::Args, config::Config};
use view::{current_ref, DocumentId};

pub(super) fn open_diff(paths: [PathBuf; 2], config: Config) -> anyhow::Result<TestApplication> {
    TestApplication::new(
        Args {
            diff: Some(paths),
            ..Args::default()
        },
        config,
        test_syntax_loader(None),
        workspace::trust::WorkspaceTrust::fully_trusted(loader::workspace_trust_dir()),
    )
}

async fn wait_for_review(
    app: &mut TestApplication,
    id: DocumentId,
    text: &str,
) -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            keys(app, "").await?;
            let doc = app.editor.document(id).unwrap();
            if !doc.review().unwrap().is_loading() && doc.text().to_string().contains(text) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?
}

#[tokio::test(flavor = "multi_thread")]
async fn file_diff_jumps_to_the_editable_pane_and_follows_unsaved_edits() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let before = dir.path().join("package config.conf");
    let after = dir.path().join("current config.conf");
    std::fs::write(&before, "header\npackage value\nfooter\n")?;
    std::fs::write(&after, "header\ncurrent value\nfooter\n")?;
    let mut app = open_diff([before.clone(), after.clone()], test_config())?;
    let right = current_ref!(app.editor).0.id;
    assert_eq!(
        current_ref!(app.editor).1.path().unwrap().canonicalize()?,
        after.canonicalize()?
    );
    let (review_view, review_id) = app
        .editor
        .tree
        .views()
        .find_map(|(view, focused)| (!focused).then_some((view.id, view.document_id())))
        .unwrap();
    wait_for_review(&mut app, review_id, "package value").await?;
    assert!(app.editor.tree.get(review_view).area.x < app.editor.tree.get(right).area.x);
    let frame = screen(&app);
    assert!(frame.contains("package config.conf"));
    assert!(frame.contains("current config.conf"));
    let review = app.editor.document_mut(review_id).unwrap();
    assert!(review.is_readonly());
    let row = review
        .review()
        .unwrap()
        .review()
        .lines
        .iter()
        .position(|line| line.text == "current value")
        .unwrap();
    review.set_selection(
        review_view,
        Selection::point(review.text().line_to_char_idx(row)),
    );
    app.editor.focus(review_view);

    keys(&mut app, "<ret>").await?;
    let (view, target) = current_ref!(app.editor);
    assert_eq!(view.id, right);
    assert_eq!(target.cursor_line(right), 1);
    assert_eq!(app.editor.tree.get(review_view).document_id(), review_id);
    keys(&mut app, "iedited-<esc>").await?;
    wait_for_review(&mut app, review_id, "edited-current value").await?;
    assert_eq!(
        std::fs::read_to_string(&after)?,
        "header\ncurrent value\nfooter\n"
    );

    keys(&mut app, ":write<ret>").await?;
    assert!(app.close().await.is_empty());
    assert_eq!(
        std::fs::read_to_string(after)?,
        "header\nedited-current value\nfooter\n"
    );
    assert_eq!(
        std::fs::read_to_string(before)?,
        "header\npackage value\nfooter\n"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn file_diff_polls_the_baseline_when_native_watching_is_disabled() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let before = dir.path().join("before.txt");
    let after = dir.path().join("after.txt");
    std::fs::write(&before, "before\n")?;
    std::fs::write(&after, "after\n")?;
    let mut config = test_config();
    config.editor.files.reload.poll.enable = true;
    config.editor.files.reload.poll.interval = 100;
    let mut app = open_diff([before.clone(), after], config)?;
    let review = app
        .editor
        .documents()
        .find(|doc| doc.review().is_some())
        .unwrap()
        .id();
    wait_for_review(&mut app, review, "before").await?;
    std::fs::write(before, "baseline updated externally\n")?;
    wait_for_review(&mut app, review, "baseline updated externally").await?;
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn file_diff_opens_an_editable_added_file() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("added file.txt");
    std::fs::write(&file, "new line\n")?;
    let mut app = open_diff([PathBuf::from("/dev/null"), file.clone()], test_config())?;
    let target = current_ref!(app.editor).1;
    assert_eq!(target.path().unwrap().canonicalize()?, file.canonicalize()?);
    assert!(!target.is_readonly());
    let review_id = app
        .editor
        .documents()
        .find(|doc| doc.review().is_some())
        .unwrap()
        .id();
    wait_for_review(&mut app, review_id, "new line").await?;
    let review = app
        .editor
        .document(review_id)
        .unwrap()
        .review()
        .unwrap()
        .review();
    assert_eq!((review.additions, review.deletions), (1, 0));
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn file_diff_reviews_deleted_text_in_a_single_pane() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("old file.txt");
    std::fs::write(&file, "old line\n")?;
    let mut app = open_diff([file, PathBuf::from("/dev/null")], test_config())?;
    let review_id = current_ref!(app.editor).1.id();
    wait_for_review(&mut app, review_id, "old line").await?;
    let doc = current_ref!(app.editor).1;
    assert!(doc.is_readonly());
    let review = doc.review().unwrap().review();
    assert_eq!((review.additions, review.deletions), (0, 1));
    assert_eq!(app.editor.tree.views().count(), 1);
    let error = app
        .editor
        .open_review_source(true, view::editor::Action::Replace)
        .unwrap_err();
    assert_eq!(error.to_string(), "The right side has no file to open");
    assert!(app.close().await.is_empty());
    Ok(())
}
