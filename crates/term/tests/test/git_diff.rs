use std::{path::Path, time::Duration};

use super::helpers::{isolation, keys, run_event_loop_until_idle, test_config, AppBuilder};
use term::application::TestApplication;
use view::current_ref;

fn git(root: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
        ])
        .args(args)
        .env_remove("GIT_DIR")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

async fn ready(app: &mut TestApplication) -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(10), async {
        while current_ref!(app.editor).1.review().unwrap().is_loading() {
            run_event_loop_until_idle(app).await;
            tokio::task::yield_now().await;
        }
    })
    .await?;
    Ok(())
}

async fn preview_contains(app: &mut TestApplication, needle: &str) -> anyhow::Result<()> {
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            keys(app, "").await.unwrap();
            let buffer = app.terminal_backend().buffer();
            let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
            if text.contains(needle) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    if result.is_err() {
        let buffer = app.terminal_backend().buffer();
        let screen = (buffer.area.y..buffer.area.bottom())
            .map(|y| {
                (buffer.area.x..buffer.area.right())
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        anyhow::bail!(
            "Timed out waiting for diff preview {needle:?}; editor status: {:?}\n{screen}",
            app.editor.get_status()
        );
    }
    Ok(())
}

#[cfg(feature = "jj")]
#[tokio::test(flavor = "multi_thread")]
async fn jujutsu_diff_command_compares_parent_with_unsaved_buffer() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let jj = |args: &[&str]| {
        std::process::Command::new("jj")
            .current_dir(dir.path())
            .args([
                "--config=user.name=Test",
                "--config=user.email=test@example.invalid",
            ])
            .args(args)
            .output()
    };
    let init = match jj(&["git", "init", "--no-colocate"]) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let path = dir.path().join("file.txt");
    std::fs::write(&path, "jj-parent\n")?;
    let commit = jj(&["commit", "-m", "parent"])?;
    assert!(
        commit.status.success(),
        "{}",
        String::from_utf8_lossy(&commit.stderr)
    );
    std::fs::write(&path, "jj-worktree\n")?;

    let mut app = AppBuilder::new().with_file(&path, None).build()?;
    assert!(current_ref!(app.editor).1.diff_handle().is_some());
    keys(&mut app, "0iunsaved-<esc>:vcs-diff<ret>").await?;
    ready(&mut app).await?;
    preview_contains(&mut app, "jj-parent").await?;
    preview_contains(&mut app, "unsaved-jj-worktree").await?;
    assert_eq!(std::fs::read_to_string(path)?, "jj-worktree\n");
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn alt_shift_a_opens_all_matching_git_changed_files() -> anyhow::Result<()> {
    let Some(root) =
        isolation::workspace("test::git_diff::alt_shift_a_opens_all_matching_git_changed_files")?
    else {
        return Ok(());
    };
    let workspace = root.join("workspace");
    git(&workspace, &["init"]);
    for name in ["first.txt", "second.txt"] {
        std::fs::write(workspace.join(name), name)?;
    }
    let mut app = AppBuilder::new().with_config(test_config()).build()?;
    keys(&mut app, "<space>gs").await?;
    preview_contains(&mut app, "2/2").await?;
    keys(&mut app, "<A-A>").await?;
    for name in ["first.txt", "second.txt"] {
        assert!(app
            .editor
            .document_id_by_path(&workspace.join(name))
            .is_some());
    }
    assert_eq!(app.editor.tree.views().count(), 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn native_review_reopens_picker_and_opens_another_diff_in_a_split() -> anyhow::Result<()> {
    let Some(root) = isolation::workspace(
        "test::git_diff::native_review_reopens_picker_and_opens_another_diff_in_a_split",
    )?
    else {
        return Ok(());
    };
    let workspace = root.join("workspace");
    git(&workspace, &["init"]);
    git(&workspace, &["config", "core.autocrlf", "false"]);
    for name in ["a.txt", "b.txt"] {
        std::fs::write(workspace.join(name), "original\n")?;
    }
    git(&workspace, &["add", "."]);
    git(&workspace, &["commit", "-m", "initial"]);
    std::fs::write(workspace.join("a.txt"), "changed-a\n")?;
    std::fs::write(workspace.join("b.txt"), "changed-b\n")?;
    let mut app = AppBuilder::new()
        .with_file(workspace.join("a.txt"), None)
        .build()?;
    let source = current_ref!(app.editor).1.id();
    keys(&mut app, "<space>gsa.txt").await?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while current_ref!(app.editor).1.review().is_none() {
            keys(&mut app, "<A-o>").await.unwrap();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    ready(&mut app).await?;
    let first = current_ref!(app.editor).1.id();
    let first_view = app.editor.tree.focus();
    assert_ne!(first, source);
    assert!(current_ref!(app.editor)
        .1
        .review()
        .unwrap()
        .path()
        .ends_with("a.txt"));

    // Keep the first review visible and open another diff in the new split.
    keys(&mut app, "<C-w>v<space>'<C-a><C-k>b.txt").await?;
    preview_contains(&mut app, "changed-b").await?;
    keys(&mut app, "<A-o>").await?;
    ready(&mut app).await?;
    let second = current_ref!(app.editor).1.id();
    assert_ne!(first, second);
    assert_eq!(app.editor.tree.views().count(), 2);
    assert_eq!(app.editor.tree.get(first_view).document_id(), first);
    assert!(current_ref!(app.editor)
        .1
        .review()
        .unwrap()
        .path()
        .ends_with("b.txt"));

    // Search, yank, split, and movement are normal editor commands in reviews.
    keys(&mut app, "/changed-b<ret>y").await?;
    assert!(app
        .editor
        .first_register_value('"')
        .unwrap()
        .contains("changed-b"));
    let original_view = app.editor.tree.focus();
    let original_line = current_ref!(app.editor).1.cursor_line(original_view);
    keys(&mut app, "<C-w>vgg").await?;
    assert_eq!(app.editor.tree.views().count(), 3);
    assert_eq!(current_ref!(app.editor).1.id(), second);
    assert_eq!(
        app.editor
            .document(second)
            .unwrap()
            .cursor_line(original_view),
        original_line
    );
    assert_ne!(
        current_ref!(app.editor)
            .1
            .cursor_line(app.editor.tree.focus()),
        original_line
    );
    let before = current_ref!(app.editor).1.text().clone();
    keys(&mut app, "i").await?;
    assert_eq!(app.editor.mode(), view::document::Mode::Normal);
    keys(&mut app, "d:write! forbidden.txt<ret>").await?;
    assert_eq!(current_ref!(app.editor).1.text(), &before);
    assert!(current_ref!(app.editor).1.path().is_none());
    assert!(!workspace.join("forbidden.txt").exists());
    keys(&mut app, ":reload-all<ret>").await?;
    assert!(app.editor.status_msg.is_none());
    assert_eq!(current_ref!(app.editor).1.text(), &before);
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn diff_command_creates_a_review_buffer_and_native_history_returns_to_source(
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("file.txt");
    std::fs::write(&path, "original\n")?;
    let mut app = AppBuilder::new().with_file(&path, None).build()?;
    let source = current_ref!(app.editor).1.id();
    keys(&mut app, ":vcs-diff<ret>").await?;
    ready(&mut app).await?;
    let review = current_ref!(app.editor).1.id();
    assert_ne!(review, source);
    assert!(current_ref!(app.editor).1.is_content_readonly());
    assert!(current_ref!(app.editor).1.path().is_none());
    keys(&mut app, "<C-o>").await?;
    assert_eq!(current_ref!(app.editor).1.id(), source);
    keys(&mut app, "iedited<esc>").await?;
    assert!(current_ref!(app.editor)
        .1
        .text()
        .to_string()
        .starts_with("edited"));
    assert!(app.editor.document(review).is_some());
    assert_eq!(std::fs::read_to_string(path)?, "original\n");
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn native_review_renderer_keeps_unicode_token_styles_and_wrapped_row_backgrounds(
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    git(dir.path(), &["init"]);
    git(dir.path(), &["config", "core.autocrlf", "false"]);
    let path = dir.path().join("sample.json");
    let before = format!("{{\"λ\": \"{}\", \"value\": 1}}\n", "longword ".repeat(20));
    std::fs::write(&path, &before)?;
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "initial"]);
    std::fs::write(&path, before.replace(": 1}", ": 2}"))?;
    let mut config = test_config();
    config.editor.soft_wrap.enable = Some(true);
    config.editor.cursor.highlight_line = false;
    let languages = language::Loader::new(
        toml::from_str(
            r#"
        [[language]]
        name = "json"
        scope = "source.json"
        file-types = ["json"]
        grammar = "json"
    "#,
        )?,
        Default::default(),
    )?;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_lang_loader(languages)
        .with_file(&path, None)
        .build()?;
    app.editor
        .set_theme(theme::Theme::from(toml::from_str::<toml::Value>(
            r##"
        "ui.text" = { fg = "white" }
        "ui.selection" = { bg = "blue" }
        "ui.cursor" = { fg = "black", bg = "yellow" }
        "ui.background" = { bg = "#101010" }
        "variable.other.member" = "cyan"
        "string" = "blue"
        "diff.plus" = "green"
        "diff.minus" = "red"
        "diff.plus.word" = { fg = "green", modifiers = ["bold"] }
        "diff.minus.word" = { fg = "red", modifiers = ["bold"] }
        "diff.plus.line" = { bg = "#103010" }
        "diff.minus.line" = { bg = "#301010" }
    "##,
        )?))?;
    keys(&mut app, ":vcs-diff<ret>").await?;
    ready(&mut app).await?;
    // Reset the idle timer and bound settling, even if the callback completed
    // during the preceding idle pass.
    keys(&mut app, "").await?;
    assert!(current_ref!(app.editor)
        .1
        .review()
        .unwrap()
        .review()
        .lines
        .iter()
        .any(|line| line.changes.is_some()));
    let buffer = app.terminal_backend().buffer();
    use tui::style::{Color, Modifier};
    assert!(buffer.content.iter().any(|cell| cell.symbol() == "2"
        && cell.fg == Color::Green
        && cell.modifier.contains(Modifier::BOLD)));
    assert!(buffer.content.iter().any(|cell| cell.symbol() == "λ"
        && cell.fg == Color::Cyan
        && !cell.modifier.contains(Modifier::BOLD)));
    let (view, doc) = current_ref!(app.editor);
    let area = view.content_area(doc);
    let gutter_text: Vec<_> = (area.y..area.bottom())
        .map(|y| {
            (area.x..area.x + view.gutter_offset(doc))
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect();
    assert!(
        gutter_text.iter().any(|row| row.contains("1   −")),
        "missing original line number and removal marker: {gutter_text:?}"
    );
    assert!(
        gutter_text.iter().any(|row| row.contains("  1 +")),
        "missing new line number and addition marker: {gutter_text:?}"
    );
    let inner = view.inner_area(doc);
    let added_rows = (inner.y..inner.bottom())
        .filter(|y| buffer[(inner.right() - 1, *y)].bg == Color::Rgb(16, 48, 16))
        .count();
    let removed_rows = (inner.y..inner.bottom())
        .filter(|y| buffer[(inner.right() - 1, *y)].bg == Color::Rgb(48, 16, 16))
        .count();
    assert!(
        added_rows > 1 && removed_rows > 1,
        "wrapped rows must retain diff backgrounds: added {added_rows}, removed {removed_rows}"
    );
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn history_diff_word_style_takes_precedence_over_whitespace_style() -> anyhow::Result<()> {
    use tui::style::Color;

    let dir = tempfile::tempdir()?;
    git(dir.path(), &["init"]);
    git(dir.path(), &["config", "core.autocrlf", "false"]);
    let path = dir.path().join("sample.json");
    std::fs::write(&path, r#"{"a":"λx y"}"#)?;
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "initial"]);
    std::fs::write(&path, r#"{"a":"λx  y"}"#)?;
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "change string spacing"]);

    let mut config = test_config();
    config.editor.cursor.highlight_line = false;
    let languages = language::Loader::new(
        toml::from_str(
            r#"
            [[language]]
            name = "json"
            scope = "source.json"
            file-types = ["json"]
            grammar = "json"
        "#,
        )?,
        Default::default(),
    )?;
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_lang_loader(languages)
        .with_file(&path, None)
        .build()?;
    app.editor
        .set_theme(theme::Theme::from(toml::from_str::<toml::Value>(
            r#"
            "ui.text" = "white"
            "ui.cursor" = "white"
            "ui.selection" = "white"
            "ui.virtual.whitespace" = { fg = "blue", bg = "blue" }
            "string" = "cyan"
            "diff.plus.word" = { fg = "green", bg = "green" }
        "#,
        )?))?;

    let assert_word_style = |app: &TestApplication| {
        let buffer = app.terminal_backend().buffer();
        let (x, y) = (0..buffer.area.height)
            .find_map(|y| {
                let text: String = (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect();
                let marker = text.find('+')?;
                text[marker..]
                    .find("x  y")
                    .map(|offset| (text[..marker + offset].chars().count() as u16, y))
            })
            .expect("changed string in review");
        let cell = &buffer[(x + 1, y)];
        let opened = current_ref!(app.editor).1.review().is_some();
        assert_eq!(cell.fg, Color::Green, "foreground with opened={opened}");
        assert_eq!(cell.bg, Color::Green, "background with opened={opened}");
    };

    keys(&mut app, ":vcs-history<ret>change string spacing").await?;
    preview_contains(&mut app, "change string spacing").await?;
    keys(&mut app, "<ret>sample.json").await?;
    preview_contains(&mut app, "λx  y").await?;
    assert_word_style(&app);

    keys(&mut app, "<A-o>").await?;
    ready(&mut app).await?;
    keys(&mut app, "").await?;
    assert_word_style(&app);
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn review_syntax_uses_each_source_context_and_follows_theme_changes() -> anyhow::Result<()> {
    use tui::style::Color;
    for extension in ["rs", "md"] {
        let dir = tempfile::tempdir()?;
        git(dir.path(), &["init"]);
        git(dir.path(), &["config", "core.autocrlf", "false"]);
        let path = dir.path().join(format!("source.{extension}"));
        // The opening comment is deliberately outside the displayed hunk. The
        // removed declaration is a comment; the added declaration is Rust code.
        let lead: String = (0..10).map(|i| format!("// lead {i}\n")).collect();
        let tail: String = (0..10).map(|i| format!("// tail {i}\n")).collect();
        let before = format!("fn main() {{\n/* opening\n{lead}let old = 1;\n{tail}*/\n}}\n");
        let after = format!("fn main() {{\n/* opening\n{lead}*/\nlet new = 2;\n{tail}}}\n");
        let (before, after) = if extension == "md" {
            (
                format!("```rust\n{before}```\n"),
                format!("```rust\n{after}```\n"),
            )
        } else {
            (before, after)
        };
        std::fs::write(&path, before)?;
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "initial"]);
        std::fs::write(&path, after)?;
        let mut config = test_config();
        config.editor.cursor.highlight_line = false;
        let mut app = AppBuilder::new()
            .with_config(config)
            .with_lang_loader(language::Loader::new(
                toml::from_str(
                    r#"
                [[language]]
                name = "rust"
                scope = "source.rust"
                file-types = ["rs"]
                [[language]]
                name = "markdown"
                scope = "text.markdown"
                file-types = ["md"]
                [[language]]
                name = "markdown.inline"
                scope = "text.markdown.inline"
                grammar = "markdown_inline"
                file-types = []
            "#,
                )?,
                Default::default(),
            )?)
            .with_file(&path, None)
            .build()?;
        let theme = |comment: &str, keyword: &str| -> anyhow::Result<theme::Theme> {
            Ok(theme::Theme::from(toml::from_str::<toml::Value>(
                &format!(
                    r##"
                "ui.text" = "white"
                "ui.selection" = {{ bg = "blue" }}
                "ui.cursor" = {{ fg = "black", bg = "yellow" }}
                "comment" = "{comment}"
                "keyword" = "{keyword}"
                "variable" = "cyan"
                "constant.numeric" = "yellow"
                "diff.plus" = "green"
                "diff.minus" = "red"
                "diff.plus.line" = {{ bg = "#103010" }}
                "diff.minus.line" = {{ bg = "#301010" }}
            "##
                ),
            )?))
        };
        app.editor.set_theme(theme("blue", "magenta")?)?;
        keys(&mut app, ":vcs-diff<ret>").await?;
        ready(&mut app).await?;
        keys(&mut app, "").await?;
        let assert_colors = |app: &TestApplication, comment: Color, keyword: Color| {
            let buffer = app.terminal_backend().buffer();
            for (contents, color, background) in [
                ("let old", comment, Color::Rgb(48, 16, 16)),
                ("let new", keyword, Color::Rgb(16, 48, 16)),
            ] {
                let row = (0..buffer.area.height)
                    .find_map(|y| {
                        let text: String = (0..buffer.area.width)
                            .map(|x| buffer[(x, y)].symbol())
                            .collect();
                        text.find(contents)
                            .map(|byte| (text[..byte].chars().count() as u16, y))
                    })
                    .unwrap_or_else(|| panic!("Missing {contents:?} in {extension:?} review"));
                let cell = &buffer[row];
                assert_eq!(cell.fg, color, "{contents:?}, {extension:?}");
                assert_eq!(cell.bg, background, "{contents:?}, {extension:?}");
                let identifier = &buffer[(row.0 + 4, row.1)];
                assert_eq!(
                    identifier.fg,
                    if contents == "let old" {
                        comment
                    } else {
                        Color::Cyan
                    }
                );
                assert!(identifier.modifier.contains(tui::style::Modifier::BOLD));
            }
        };
        assert_colors(&app, Color::Blue, Color::Magenta);
        let source = current_ref!(app.editor)
            .1
            .review()
            .unwrap()
            .source()
            .unwrap()
            .clone();
        assert!(source
            .syntax_for_row(
                source
                    .compute(&|| false)
                    .lines
                    .iter()
                    .find(|row| row.text.contains("let old"))
                    .unwrap()
            )
            .is_some());
        app.editor.set_theme(theme("red", "green")?)?;
        keys(&mut app, "").await?;
        assert_colors(&app, Color::Red, Color::Green);
        assert!(std::sync::Arc::ptr_eq(
            &source,
            current_ref!(app.editor)
                .1
                .review()
                .unwrap()
                .source()
                .unwrap()
        ));
        // Opening the same committed change from history must keep the
        // preview's source colors and changed-word emphasis.
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-m", "highlighting regression"]);
        let live_review = current_ref!(app.editor).1.id();
        keys(&mut app, ":vcs-history<ret>highlighting regression").await?;
        preview_contains(&mut app, "highlighting regression").await?;
        keys(&mut app, &format!("<ret>source.{extension}")).await?;
        preview_contains(&mut app, "let old").await?;
        assert_colors(&app, Color::Red, Color::Green);
        keys(&mut app, "<A-o>").await?;
        assert_ne!(current_ref!(app.editor).1.id(), live_review);
        ready(&mut app).await?;
        keys(&mut app, "").await?;
        assert_colors(&app, Color::Red, Color::Green);
        assert!(app.close().await.is_empty());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn review_names_stay_short_in_tabs_and_picker_with_live_details_in_statusline(
) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    git(dir.path(), &["init"]);
    git(dir.path(), &["config", "core.autocrlf", "false"]);
    let path = dir.path().join("note.txt");
    std::fs::write(&path, "before\n")?;
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "initial"]);
    std::fs::write(&path, "after\n")?;
    let mut config = test_config();
    config.editor.icons = false;
    config.editor.bufferline.show = editor_config::BufferLine::Always;
    config.editor.statusline.left = vec![editor_config::StatusLineElement::FileBaseName];
    config.editor.statusline.right = vec![];
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_lang_loader(language::Loader::default())
        .with_file(&path, None)
        .build()?;
    keys(&mut app, ":vcs-diff<ret>").await?;
    ready(&mut app).await?;
    keys(&mut app, "").await?;
    let first = current_ref!(app.editor).1.id();
    let name = current_ref!(app.editor).1.display_name().into_owned();
    assert_eq!(name, "note.txt [diff: HEAD]");
    let row = |app: &TestApplication, y: u16| -> String {
        let buffer = app.terminal_backend().buffer();
        (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect()
    };
    let tab = row(&app, 0);
    assert!(tab.contains("note.txt [diff: HEAD]"));
    assert!(!tab.contains("line") && !tab.contains("+1") && !tab.contains("loading"));
    let (view, doc) = current_ref!(app.editor);
    let status = row(&app, view.statusline_area(doc).y);
    assert!(status.contains("note.txt") && status.contains("DIFF HEAD"));
    assert!(status.contains("+1") && status.contains("−1"));
    keys(&mut app, ":vcs-diff-refresh<ret>").await?;
    ready(&mut app).await?;
    assert_eq!(current_ref!(app.editor).1.display_name(), name);
    keys(&mut app, ":vcs-diff-refresh<ret>").await?;
    ready(&mut app).await?;
    assert_eq!(current_ref!(app.editor).1.display_name(), name);
    keys(&mut app, ":vcs-diff<ret>").await?;
    ready(&mut app).await?;
    let second = current_ref!(app.editor).1.id();
    assert!(current_ref!(app.editor)
        .1
        .display_name()
        .ends_with("[diff: HEAD #2]"));
    keys(&mut app, "<C-o>").await?;
    assert_eq!(current_ref!(app.editor).1.id(), first);
    // The picker searches the comparison label and activates the document ID.
    keys(&mut app, "<space>bHEAD #2").await?;
    keys(&mut app, "<ret>").await?;
    assert_eq!(current_ref!(app.editor).1.id(), second);
    assert!(current_ref!(app.editor).1.path().is_none());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn file_history_restores_query_opens_splits_and_historical_syntax() -> anyhow::Result<()> {
    let Some(root) = isolation::workspace(
        "test::git_diff::file_history_restores_query_opens_splits_and_historical_syntax",
    )?
    else {
        return Ok(());
    };
    let workspace = root.join("workspace");
    git(&workspace, &["init"]);
    git(&workspace, &["config", "core.autocrlf", "false"]);
    let path = workspace.join("history.rs");
    std::fs::write(&path, "fn old_version() { let value = 1; }\n")?;
    git(&workspace, &["add", "."]);
    git(&workspace, &["commit", "-m", "initial history"]);
    std::fs::write(&path, "fn new_version() { let value = 2; }\n")?;
    git(&workspace, &["add", "."]);
    git(&workspace, &["commit", "-m", "changed history"]);
    let mut app = AppBuilder::new().with_file(&path, None).build()?;
    keys(&mut app, ":vcs-file-history<ret>changed history").await?;
    preview_contains(&mut app, "old_version").await?;
    assert!(
        current_ref!(app.editor).1.review().is_none(),
        "previewing does not open a document"
    );

    tokio::time::timeout(Duration::from_secs(10), async {
        while current_ref!(app.editor).1.review().is_none() {
            keys(&mut app, "<A-o>").await.unwrap();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    ready(&mut app).await?;
    let first = current_ref!(app.editor).1.id();
    let first_view = app.editor.tree.focus();
    assert!(current_ref!(app.editor)
        .1
        .text()
        .to_string()
        .contains("old_version"));
    keys(&mut app, "<space>'<C-v>").await?;
    preview_contains(&mut app, "fn new_version()").await?;
    let (_, doc) = current_ref!(app.editor);
    assert_ne!(doc.id(), first);
    assert_eq!(
        doc.text().to_string(),
        "fn new_version() { let value = 2; }\n"
    );
    assert!(doc.review().is_none() && doc.is_content_readonly());
    assert_eq!(app.editor.tree.views().count(), 2);
    assert_eq!(app.editor.tree.get(first_view).document_id(), first);
    keys(&mut app, "<space>'<A-o>").await?;
    ready(&mut app).await?;
    // Removed lines open the parent version rather than today's file.
    keys(&mut app, "/old_version<ret><ret>").await?;
    let (_, doc) = current_ref!(app.editor);
    assert!(doc.review().is_none() && doc.is_content_readonly());
    assert_eq!(
        doc.text().to_string(),
        "fn old_version() { let value = 1; }\n"
    );
    assert!(
        doc.syntax().is_some(),
        "historical source uses the ordinary language syntax tree"
    );
    assert!(doc.path().is_none());
    keys(&mut app, "<space>'<ret>").await?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while !current_ref!(app.editor)
            .1
            .text()
            .to_string()
            .contains("new_version")
        {
            keys(&mut app, "").await.unwrap();
            tokio::task::yield_now().await;
        }
    })
    .await?;
    let (_, doc) = current_ref!(app.editor);
    assert!(doc.review().is_none() && doc.is_content_readonly());
    assert!(doc.syntax().is_some());
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn repository_history_selects_merge_parents_and_retains_nested_browsers() -> anyhow::Result<()>
{
    let Some(root) = isolation::workspace(
        "test::git_diff::repository_history_selects_merge_parents_and_retains_nested_browsers",
    )?
    else {
        return Ok(());
    };
    let workspace = root.join("workspace");
    git(&workspace, &["init"]);
    git(&workspace, &["config", "core.autocrlf", "false"]);
    let path = workspace.join("main.rs");
    std::fs::write(&path, "fn original() {}\n")?;
    git(&workspace, &["add", "."]);
    git(&workspace, &["commit", "-m", "initial"]);
    git(&workspace, &["checkout", "-b", "side"]);
    std::fs::write(workspace.join("side.rs"), "fn side() {}\n")?;
    git(&workspace, &["add", "."]);
    git(&workspace, &["commit", "-m", "side commit"]);
    git(&workspace, &["checkout", "-"]);
    std::fs::write(&path, "fn main() {}\n")?;
    git(&workspace, &["add", "."]);
    git(&workspace, &["commit", "-m", "main commit"]);
    git(
        &workspace,
        &["merge", "--no-ff", "side", "-m", "merge review"],
    );
    let head = std::process::Command::new("git")
        .arg("-C")
        .arg(&workspace)
        .args(["rev-parse", "HEAD"])
        .output()?;
    assert!(head.status.success());
    let head = String::from_utf8(head.stdout)?;
    let index = std::fs::read(workspace.join(".git/index"))?;
    let mut app = AppBuilder::new().with_file(&path, None).build()?;
    keys(&mut app, ":vcs-history<ret>merge review").await?;
    assert!(
        app.editor.autoinfo.is_none(),
        "picker query keys must not start an editor key sequence"
    );
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            keys(&mut app, "").await.unwrap();
            let buffer = app.terminal_backend().buffer();
            let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
            if text.contains(&head[..12]) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    keys(&mut app, "<ret>side.rs").await?;
    preview_contains(&mut app, "fn side()").await?;
    assert!(current_ref!(app.editor).1.review().is_none());

    keys(&mut app, "<C-v>").await?;
    preview_contains(&mut app, "fn side()").await?;
    let (_, doc) = current_ref!(app.editor);
    assert_eq!(doc.text().to_string(), "fn side() {}\n");
    assert!(doc.review().is_none() && doc.is_content_readonly());
    // Restore the file browser, return to its commit browser, and choose the second parent.
    keys(&mut app, "<space>'<A-h>").await?;
    preview_contains(&mut app, &head[..12]).await?;
    keys(&mut app, "<A-a>parent 2").await?;
    // Let the asynchronous matcher select the requested parent before accepting it.
    preview_contains(&mut app, "Review against parent 2 (").await?;
    keys(&mut app, "<ret>main.rs").await?;
    preview_contains(&mut app, "fn original()").await?;
    keys(&mut app, "<A-o>").await?;
    ready(&mut app).await?;
    let (_, doc) = current_ref!(app.editor);
    assert!(doc.text().to_string().contains("fn original()"));
    assert!(doc.text().to_string().contains("fn main()"));
    assert_eq!(app.editor.tree.views().count(), 2);
    assert_eq!(std::fs::read(workspace.join(".git/index"))?, index);
    assert_eq!(std::fs::read_to_string(&path)?, "fn main() {}\n");
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn review_highlighting_follows_visible_rows_after_a_large_fold() -> anyhow::Result<()> {
    use stdx::rope::RopeExt as _;
    use tui::style::Color;

    let dir = tempfile::tempdir()?;
    git(dir.path(), &["init"]);
    git(dir.path(), &["config", "core.autocrlf", "false"]);
    let path = dir.path().join("source.rs");
    std::fs::write(&path, "fn visible() {}\n")?;
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "initial"]);
    std::fs::write(
        &path,
        format!(
            "fn folded() {{\n{}}}\nfn visible() {{}}\n",
            "    // hidden\n".repeat(200)
        ),
    )?;
    let mut app = AppBuilder::new()
        .with_config(test_config())
        .with_lang_loader(super::helpers::test_syntax_loader(None))
        .with_file(&path, None)
        .build()?;
    app.editor
        .set_theme(theme::Theme::from(toml::from_str::<toml::Value>(
            r#"
        "ui.text" = "white"
        "ui.selection" = { bg = "blue" }
        "ui.cursor" = { bg = "yellow" }
        "keyword" = "magenta"
        "comment" = "green"
        "function" = "cyan"
        "diff.plus.word" = { modifiers = ["bold"] }
        "diff.plus.line" = { bg = "black" }
        "diff.minus.line" = { bg = "black" }
        "#,
        )?))?;
    keys(&mut app, ":vcs-diff<ret>").await?;
    ready(&mut app).await?;
    let (view, doc) = current_ref!(app.editor);
    let text = doc.text();
    let lines: Vec<_> = text.lines(stdx::rope::LINE_TYPE).collect();
    let start = lines
        .iter()
        .position(|line| line.to_string().contains("fn folded"))
        .unwrap();
    let end = lines
        .iter()
        .position(|line| line.to_string().contains("fn visible"))
        .unwrap();
    let (id, view_id) = (doc.id(), view.id);
    let selection =
        editor_core::Selection::single(text.line_to_char_idx(start), text.line_to_char_idx(end));
    app.editor
        .document_mut(id)
        .unwrap()
        .set_selection(view_id, selection);
    keys(&mut app, "zf").await?;
    let (view, doc) = current_ref!(app.editor);
    assert_eq!(doc.folded_ranges(view.id).len(), 1);
    let area = view.inner_area(doc);
    let buffer = app.terminal_backend().buffer();
    let row = (area.y..area.bottom())
        .find_map(|y| {
            let rendered: String = (area.x..area.right())
                .map(|x| buffer[(x, y)].symbol())
                .collect();
            rendered
                .find("fn visible")
                .map(|byte| (area.x + rendered[..byte].chars().count() as u16, y))
        })
        .expect("source after the fold must remain visible");
    assert_eq!(buffer[row].fg, Color::Magenta);
    assert_eq!(buffer[(row.0 + 3, row.1)].fg, Color::Cyan);
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn changed_file_and_history_previews_share_scroll_keys_and_scrollbars() -> anyhow::Result<()>
{
    let Some(root) = isolation::workspace(
        "test::git_diff::changed_file_and_history_previews_share_scroll_keys_and_scrollbars",
    )?
    else {
        return Ok(());
    };
    let workspace = root.join("workspace");
    git(&workspace, &["init"]);
    git(&workspace, &["config", "core.autocrlf", "false"]);
    let path = workspace.join("scroll.txt");
    let text = |prefix: &str| {
        (0..100)
            .map(|i| format!("{prefix}-{i:03}\n"))
            .collect::<String>()
    };
    std::fs::write(&path, text("old"))?;
    git(&workspace, &["add", "."]);
    git(&workspace, &["commit", "-m", "initial"]);
    std::fs::write(&path, text("new"))?;
    let config = test_config();
    let mut app = AppBuilder::new()
        .with_config(config)
        .with_file(&path, None)
        .build()?;

    // Exercise the live changed-file preview, then the historical preview of the same diff.
    for historical in [false, true] {
        if historical {
            git(&workspace, &["add", "."]);
            git(&workspace, &["commit", "-m", "scrolling change"]);
            keys(&mut app, ":vcs-file-history<ret>scrolling change").await?;
        } else {
            keys(&mut app, "<space>gsscroll.txt").await?;
        }
        preview_contains(&mut app, "old-000").await?;
        let preview_text = |app: &TestApplication| {
            let buffer = app.terminal_backend().buffer();
            (buffer.area.y..buffer.area.bottom().saturating_sub(2))
                .map(|y| {
                    (buffer.area.width / 2..buffer.area.right())
                        .map(|x| buffer[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<String>()
        };
        assert!(preview_text(&app).contains('▐'));
        keys(&mut app, "<A-j>").await?;
        assert!(!preview_text(&app).contains("old-000"));
        keys(&mut app, "<A-k>").await?;
        assert!(preview_text(&app).contains("old-000"));
        keys(&mut app, "<A-down>").await?;
        assert!(!preview_text(&app).contains("old-000"));
        keys(&mut app, "<A-up>").await?;
        assert!(preview_text(&app).contains("old-000"));
        keys(&mut app, &"<A-j>".repeat(100)).await?;
        assert!(preview_text(&app).contains("new-099"));
        keys(&mut app, "<A-k>").await?;
        assert!(!preview_text(&app).contains("new-099"));
        keys(&mut app, "<esc>").await?;
    }
    assert!(app.close().await.is_empty());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn diff_context_commands_expand_and_collapse_without_losing_the_cursor() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    git(dir.path(), &["init"]);
    let path = dir.path().join("context.txt");
    let before: String = (0..150).map(|i| format!("line {i}\n")).collect();
    std::fs::write(&path, &before)?;
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "initial"]);
    std::fs::write(&path, before.replace("line 115\n", "edited\n"))?;
    let mut app = AppBuilder::new().with_file(&path, None).build()?;
    keys(&mut app, ":vcs-diff<ret>").await?;
    ready(&mut app).await?;
    keys(&mut app, "/edited<ret>").await?;
    for (command, hidden) in [
        (":vcs-diff-context expand<ret>", 109),
        (":vcs-diff-context 5<ret>", 110),
        (":vcs-diff-context -2<ret>", 112),
        (":vcs-diff-context +1<ret>", 111),
        ("z+", 110),
        ("z-", 111),
        ("2z+", 109),
        ("Z--<esc>", 111),
        ("zE", 0),
        (":vcs-diff-context full<ret>", 111),
    ] {
        keys(&mut app, command).await?;
        ready(&mut app).await?;
        let (view, doc) = current_ref!(app.editor);
        assert!(
            app.editor.cursor().0.is_some(),
            "cursor off screen after {command}"
        );
        let review = doc.review().unwrap().review();
        assert_eq!(
            review.hidden_lines(0).map_or(0, |range| range.len()),
            hidden,
            "{command}"
        );
        assert_eq!(
            review.lines[doc.cursor_line(view.id)].after,
            Some(115),
            "{command}"
        );
    }
    keys(&mut app, "ggze").await?;
    ready(&mut app).await?;
    assert!(!current_ref!(app.editor)
        .1
        .text()
        .to_string()
        .contains("⋯ 111 unchanged lines ⋯"));
    keys(&mut app, "ze").await?;
    ready(&mut app).await?;
    assert!(current_ref!(app.editor)
        .1
        .text()
        .to_string()
        .contains("⋯ 111 unchanged lines ⋯"));
    assert!(app.close().await.is_empty());
    Ok(())
}
