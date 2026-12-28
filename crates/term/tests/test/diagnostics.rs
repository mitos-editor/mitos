use diagnostics::{Diagnostic, DiagnosticProvider, NumberOrString, Severity};
use editor_config::DiagnosticFilter;
use theme::{Color, Modifier, Theme};
use view::{current, current_ref};

use super::helpers::{keys, test_config, AppBuilder};

fn diagnostic(start: usize, severity: Option<Severity>) -> Diagnostic {
    Diagnostic {
        range: editor_core::Range::new(start, start + 1).into(),
        ends_at_word: false,
        starts_at_word: false,
        zero_width: false,
        line: 0,
        message: "diagnostic message\nsecond line".into(),
        severity,
        code: Some(NumberOrString::String("test-code".into())),
        provider: DiagnosticProvider::Spelling,
        tags: vec![],
        source: None,
        data: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn diagnostic_commands_select_the_requested_severity_and_direction() -> anyhow::Result<()> {
    use Severity::{Error, Hint, Info, Warning};
    // Each group contains an error, a warning, an info and a hint, in that order.
    // The cursor starts between the two middle groups.
    for (kind, first, previous, next, last) in [
        ("error", 0, 4, 12, 16),
        ("warning", 1, 5, 13, 17),
        ("info", 2, 6, 14, 18),
        ("hint", 3, 7, 15, 19),
        ("diagnostic", 0, 7, 12, 19),
    ] {
        for (movement, start) in [
            ("first", first),
            ("previous", previous),
            ("next", next),
            ("last", last),
        ] {
            let name = format!("goto_{movement}_{kind}");
            let keymap = format!("[keys.normal]\nF2 = '{name}'");
            let mut config = test_config();
            config.keys = term::config::Config::load(Ok(&keymap), Ok(String::new()))
                .unwrap()
                .keys;
            let mut app = AppBuilder::new()
                .with_config(config)
                .with_input_text("0123456789#[|a]#bcdefghij\n")
                .build()?;
            app.editor.commit_changes();
            let diagnostics = [0, 4, 12, 16].into_iter().flat_map(|base| {
                [Error, Warning, Info, Hint]
                    .into_iter()
                    .enumerate()
                    .map(move |(offset, severity)| diagnostic(base + offset, Some(severity)))
            });
            current!(app.editor)
                .1
                .replace_diagnostics(diagnostics, &[], None);
            keys(&mut app, "<F2>").await?;
            let (view, doc) = current_ref!(app.editor);
            let range = doc.selection(view.id).primary();
            let expected = if movement == "previous" {
                (start + 1, start)
            } else {
                (start, start + 1)
            };
            assert_eq!((range.anchor, range.head), expected, "{name}");

            // Only next and previous should become the last repeatable motion.
            let (view, doc) = current!(app.editor);
            doc.set_selection(view.id, editor_core::Selection::single(10, 11));
            app.editor.repeat_last_motion(1);
            let (view, doc) = current_ref!(app.editor);
            let repeated = doc.selection(view.id).primary();
            let expected = match movement {
                "first" | "last" => (10, 11),
                _ => expected,
            };
            assert_eq!((repeated.anchor, repeated.head), expected, "repeat {name}");
            assert!(app.close().await.is_empty());
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn overlay_diagnostics_preserve_severity_styles() -> anyhow::Result<()> {
    let mut config = test_config();
    config.editor.diagnostics.end_of_line.severity = DiagnosticFilter::Disable;
    config.editor.diagnostics.inline.cursor_line = DiagnosticFilter::Disable;
    config.editor.diagnostics.inline.other_lines = DiagnosticFilter::Disable;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_input_text("#[x|]#\n")
        .build()?;
    app.editor.theme = Theme::from(toml::from_str::<toml::Value>(
        r#"
        "ui.background" = { fg = "gray", bg = "black" }
        "ui.gutter" = "gray"
        "ui.gutter.selected" = "light-gray"
        "ui.cursor" = { modifiers = ["reversed"] }
        "ui.selection" = { bg = "blue" }
        warning = { fg = "yellow", modifiers = ["bold"] }
        error = { fg = "red", modifiers = ["bold"] }
        info = { fg = "blue", modifiers = ["bold"] }
        hint = { fg = "green", modifiers = ["bold"] }
        "#,
    )?);

    for (severity, color) in [
        (Some(Severity::Error), Color::Red),
        (Some(Severity::Warning), Color::Yellow),
        (Some(Severity::Info), Color::Blue),
        (Some(Severity::Hint), Color::Green),
        (None, Color::Yellow),
    ] {
        current!(app.editor)
            .1
            .replace_diagnostics([diagnostic(0, severity)], &[], None);
        keys(&mut app, "<esc>").await?;
        let (view, doc) = current_ref!(app.editor);
        let area = view.inner_area(doc);
        let buffer = app.terminal_backend().buffer();
        for (row, expected) in ["diagnostic message", "second line", "(test-code)"]
            .into_iter()
            .enumerate()
        {
            let y = area.y + 1 + row as u16;
            let x = area.right() - expected.len() as u16;
            let actual: String = (x..area.right()).map(|x| buffer[(x, y)].symbol()).collect();
            assert_eq!(actual, expected);
            for x in x..area.right() {
                let cell = &buffer[(x, y)];
                assert_eq!(cell.fg, color, "{severity:?}: {expected}");
                assert_eq!(cell.bg, Color::Black);
                assert!(cell.modifier.contains(Modifier::BOLD));
            }
        }
    }
    Ok(())
}
