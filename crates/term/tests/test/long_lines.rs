//! The terminal cursor should stay over the selected character on long lines.
use super::*;

use stdx::rope::RopeExt as _;
use term::application::TestApplication;
use view::current_ref;

fn cursor_cell_and_char(app: &TestApplication) -> (String, char) {
    let (position, _) = app.editor.cursor();
    let position = position.expect("a cursor on the screen");
    let shown = {
        let buffer = app.terminal_backend().buffer();
        buffer[(position.col as u16, position.row as u16)]
            .symbol()
            .to_string()
    };
    let (view, doc) = current_ref!(app.editor);
    let text = doc.text().slice(..);
    let cursor = doc.selection(view.id).primary().cursor(text);
    let at = if cursor < text.len_chars() {
        text.char_at(cursor)
    } else {
        ' '
    };
    (shown, at)
}

fn app_with(
    text: &str,
    soft_wrap: bool,
) -> anyhow::Result<(TestApplication, tempfile::NamedTempFile)> {
    let file = helpers::temp_file_with_contents(text)?;
    let mut config = helpers::test_config();
    config.editor.soft_wrap.enable = Some(soft_wrap);
    let app = helpers::AppBuilder::new()
        .with_file(file.path(), None)
        .with_config(config)
        .build()?;
    Ok((app, file))
}

#[tokio::test(flavor = "multi_thread")]
async fn horizontal_scroll_preserves_cursor_alignment() -> anyhow::Result<()> {
    let line = format!(
        "{}\tmid é 名 {}MARK{}\n",
        "a".repeat(4000),
        "b".repeat(3000),
        "c".repeat(3000)
    );
    let (mut app, _file) = app_with(&format!("{line}second\n"), false)?;

    helpers::keys(&mut app, "/MARK<ret>").await?;
    let (shown, at) = cursor_cell_and_char(&app);
    assert_eq!((shown.as_str(), at), ("K", 'K'));
    assert!(helpers::screen(&app).contains("bbbMARKccc"));

    for keys in ["5l", "20h", "gl", "gh", "/é<ret>", "/名<ret>"] {
        helpers::keys(&mut app, keys).await?;
        let (shown, at) = cursor_cell_and_char(&app);
        assert_eq!(shown, at.to_string(), "after {keys}");
    }
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_across_soft_wrap_checkpoints_preserves_cursor_alignment() -> anyhow::Result<()> {
    let line = format!(
        "{}MARK{}",
        "one two ".repeat(4000),
        "three four ".repeat(3000)
    );
    let (mut app, _file) = app_with(&format!("{line}\nsecond\n"), true)?;

    helpers::keys(&mut app, "/MARK<ret>").await?;
    let (shown, at) = cursor_cell_and_char(&app);
    assert_eq!((shown.as_str(), at), ("K", 'K'));
    assert!(helpers::screen(&app).contains("MARK"));

    for keys in ["300k", "700j", "1000k", "3l", "gl", "gg", "G"] {
        helpers::keys(&mut app, keys).await?;
        let (shown, at) = cursor_cell_and_char(&app);
        if !at.is_whitespace() {
            assert_eq!(shown, at.to_string(), "after {keys}");
        }
    }
    assert!(app.close().await.is_empty());
    Ok(())
}
