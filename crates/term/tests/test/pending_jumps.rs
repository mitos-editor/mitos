//! Jump locations must refer to the text at the time of the jump, even mid-insert.

use super::helpers::{keys, test_config, AppBuilder};
use diagnostics::{Diagnostic, DiagnosticProvider, Severity};
use term::application::TestApplication;
use view::{current, current_ref, editor::ViewSnapshot};

fn bind_in_insert(command: &str) -> anyhow::Result<TestApplication> {
    let source = format!("[keys.insert]\nC-p = \"{command}\"\n");
    let mut config = test_config();
    config.keys =
        term::config::Config::load(Ok(&source), Err(term::config::ConfigLoadError::default()))
            .expect("valid insert mode keymap")
            .keys;
    AppBuilder::new().with_config(config).build()
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_tracks_only_later_edits_and_preserves_one_undo_group() -> anyhow::Result<()> {
    let mut app = bind_in_insert(":goto 1")?;
    keys(&mut app, "ihello<C-p>界<C-p>á<esc>").await?;
    let (view, doc) = current_ref!(app.editor);
    assert_eq!(doc.text().to_string(), "á界hello\n");
    let starts: Vec<_> = view
        .jumps
        .iter()
        .map(|(_, selection)| selection.primary().from())
        .collect();
    assert_eq!(starts, [7, 2]);
    keys(&mut app, "u").await?;
    assert_eq!(current_ref!(app.editor).1.text().to_string(), "\n");
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn goto_keeps_both_endpoints_even_when_a_second_map_would_fit() -> anyhow::Result<()> {
    let mut app = bind_in_insert(":goto 1")?;
    keys(&mut app, "i0123456789<esc>ghiXY").await?;
    let (view, doc) = current_ref!(app.editor);
    let origin = doc.selection(view.id).primary();
    assert_eq!((origin.from(), origin.to()), (2, 3));
    keys(&mut app, "<C-p><esc>").await?;
    let (view, doc) = current_ref!(app.editor);
    assert_eq!(doc.text().to_string(), "XY0123456789\n");
    let saved = view.jumps.iter().next_back().unwrap().1.primary();
    assert_eq!((saved.anchor, saved.head), (origin.anchor, origin.head));
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn capture_a_session_after_goto_before_leaving_insert() -> anyhow::Result<()> {
    let mut app = bind_in_insert(":goto 1")?;
    keys(&mut app, "ihello<C-p>").await?;
    let (view, doc) = current_ref!(app.editor);
    assert!(!doc.changes().is_empty());
    let snapshot = ViewSnapshot::capture(&app.editor, view, |_| Some(0));
    let state = serde_json::to_value(snapshot)?;
    let range = &state["jumplist"]["entries"][0]["ranges"][0];
    assert_eq!(range[0]["row"], 1);
    assert_eq!(range[1]["col"], 5);
    keys(&mut app, "<esc>").await?;
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn jump_backward_records_the_live_return_location() -> anyhow::Result<()> {
    let mut app = bind_in_insert("jump_backward")?;
    keys(&mut app, "<C-s>ihello<C-p><esc>").await?;
    let (view, _) = current_ref!(app.editor);
    let saved = view.jumps.iter().next_back().unwrap().1.primary();
    assert_eq!(saved.from(), 5);
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn severity_jump_leaves_insert_edits_pending_until_escape() -> anyhow::Result<()> {
    let mut app = bind_in_insert("goto_first_error")?;
    keys(&mut app, "ihello").await?;
    current!(app.editor).1.replace_diagnostics(
        [Diagnostic {
            range: editor_core::Range::new(0, 1).into(),
            ends_at_word: false,
            starts_at_word: false,
            zero_width: false,
            line: 0,
            message: "error at the start of the buffer".into(),
            severity: Some(Severity::Error),
            code: None,
            provider: DiagnosticProvider::Spelling,
            tags: vec![],
            source: None,
            data: None,
        }],
        &[],
        None,
    );
    keys(&mut app, "<C-p>").await?;
    let (view, doc) = current_ref!(app.editor);
    assert!(!doc.changes().is_empty());
    assert_eq!(doc.selection(view.id).primary().from(), 0);
    keys(&mut app, "<esc>").await?;
    let (view, _) = current_ref!(app.editor);
    assert_eq!(view.jumps.iter().next_back().unwrap().1.primary().from(), 5);
    assert!(app.close().await.is_empty());
    Ok(())
}
