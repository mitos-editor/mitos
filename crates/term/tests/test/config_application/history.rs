use std::{fs, path::Path};

use super::super::helpers::{isolation, keys, test_config, AppBuilder};
use term::application::TestApplication;
use view::{current, editor::Action};

fn with_history(directory: &Path) -> anyhow::Result<TestApplication> {
    let mut config = test_config();
    config.editor.history.commands = true;
    config.editor.files.persistent_undo = true;
    let mut app = AppBuilder::new().with_config(config).build()?;
    app.editor.set_history_directory(directory);
    Ok(app)
}

fn replace_and_save(app: &mut TestApplication, text: &str) -> anyhow::Result<()> {
    let (view, doc) = current!(app.editor);
    let change = editor_core::Transaction::change(
        doc.text(),
        [(0, doc.text().len_chars(), Some(text.into()))].into_iter(),
    );
    view::editing::apply(doc, &change, view.id)?;
    doc.commit_changes();
    let id = doc.id();
    app.editor.save(id, None::<&Path>, false)
}

async fn set_history(app: &mut TestApplication, reload: bool, enabled: bool) -> anyhow::Result<()> {
    if reload {
        fs::write(
            loader::config_file(),
            format!(
                r#"
            [editor.history]
            commands = {enabled}
            search = {enabled}
            [editor.files]
            history = {enabled}
            persistent-undo = {enabled}
            [editor.files.watch]
            enable = false
            watch-vcs = false
            [editor.files.reload]
            enable = false
            [editor.lsp]
            enable = false
        "#
            ),
        )?;
        keys(app, ":config-reload<ret>").await?;
    } else {
        for setting in [
            "history.commands",
            "history.search",
            "files.history",
            "files.persistent-undo",
        ] {
            keys(app, &format!(":set {setting} {enabled}<ret>")).await?;
        }
    }
    let config = app.editor.config();
    assert_eq!(config.history.commands, enabled);
    assert_eq!(config.history.search, enabled);
    assert_eq!(config.files.history, enabled);
    assert_eq!(config.files.persistent_undo, enabled);
    Ok(())
}

async fn check_history_changes(reload: bool) -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let private = dir.path().join("private.txt");
    let public = dir.path().join("public.txt");
    fs::write(&private, "private text\n")?;
    fs::write(&public, "public text\n")?;
    let mut app = with_history(dir.path())?;
    let mut other = with_history(dir.path())?;
    keys(&mut app, ":echo before-change<ret>").await?;
    set_history(&mut app, reload, false).await?;
    keys(&mut app, ":echo hidden-command<ret>/hidden-search<ret>").await?;
    keys(&mut other, ":echo other-editor<ret>").await?;
    other.editor.registers.flush_prompt_history();

    app.editor.open(&private, Action::Replace)?;
    replace_and_save(&mut app, "public base\n")?;
    app.editor.flush_writes().await?;
    assert_eq!(fs::read_to_string(&private)?, "public base\n");
    let id = other.editor.open(&private, Action::Replace)?;
    assert!(!other.editor.document_mut(id).unwrap().undo());

    set_history(&mut app, reload, true).await?;
    keys(&mut app, ":echo visible-command<ret>/visible-search<ret>").await?;
    replace_and_save(&mut app, "public update\n")?;
    app.editor.flush_writes().await?;
    let (_, doc) = current!(app.editor);
    assert!(doc.undo() && doc.undo());
    assert_eq!(doc.text().to_string(), "private text\n");

    app.editor.open(&public, Action::Replace)?;
    app.editor.flush_file_history();
    app.editor.registers.flush_prompt_history();
    let prompts = fs::read_to_string(dir.path().join("prompts-v1.json"))?;
    for expected in [
        "before-change",
        "other-editor",
        "visible-command",
        "visible-search",
    ] {
        assert!(prompts.contains(expected), "missing {expected}");
    }
    assert!(!prompts.contains("hidden-command"));
    assert!(!prompts.contains("hidden-search"));

    let mut next = with_history(dir.path())?;
    let recent = next.editor.recent_files();
    assert!(recent
        .iter()
        .any(|(path, _)| path.file_name() == public.file_name()));
    assert!(recent
        .iter()
        .all(|(path, _)| path.file_name() != private.file_name()));
    let id = next.editor.open(&private, Action::Replace)?;
    let doc = next.editor.document_mut(id).unwrap();
    assert!(doc.undo());
    assert_eq!(doc.text().to_string(), "public base\n");
    assert!(!doc.undo(), "private edit survived a restart");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn history_follows_set_in_both_directions() -> anyhow::Result<()> {
    check_history_changes(false).await
}

#[tokio::test(flavor = "multi_thread")]
async fn history_follows_config_reload_in_both_directions() -> anyhow::Result<()> {
    let Some(_root) = isolation::workspace(
        "test::config_application::history::history_follows_config_reload_in_both_directions",
    )?
    else {
        return Ok(());
    };
    check_history_changes(true).await
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_writes_keep_the_undo_policy_at_capture() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut app = with_history(dir.path())?;
    let allowed = dir.path().join("first.txt");
    let private = dir.path().join("second.txt");
    for (path, enabled_after) in [(&allowed, false), (&private, true)] {
        fs::write(path, "old\n")?;
        app.editor.open(path, Action::Replace)?;
        replace_and_save(&mut app, "new\n")?;
        let mut config = app.editor.config().clone();
        config.files.persistent_undo = enabled_after;
        app.apply_config_update(term::config::ConfigEvent::UpdateEditor(Box::new(config)));
        app.editor.flush_writes().await?;
        let mut next = with_history(dir.path())?;
        let id = next.editor.open(path, Action::Replace)?;
        assert_eq!(next.editor.document_mut(id).unwrap().undo(), !enabled_after);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn history_requires_a_host_storage_directory() -> anyhow::Result<()> {
    let Some(_root) = isolation::workspace(
        "test::config_application::history::history_requires_a_host_storage_directory",
    )?
    else {
        return Ok(());
    };
    let mut app = AppBuilder::new().build()?;
    set_history(&mut app, false, true).await?;
    keys(&mut app, ":echo no-storage<ret>/no-storage<ret>").await?;
    let path = std::env::current_dir()?.join("notes.txt");
    fs::write(&path, "old\n")?;
    app.editor.open(&path, Action::Replace)?;
    replace_and_save(&mut app, "new\n")?;
    app.editor.flush_writes().await?;
    app.editor.flush_file_history();
    app.editor.registers.flush_prompt_history();
    for file in ["recent-files-v1.json", "prompts-v1.json", "undo-v1"] {
        assert!(!loader::state_dir().join(file).exists());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn disabled_at_startup_can_opt_in_to_one_history() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut config = test_config();
    config.editor.history.search = false;
    config.editor.files.history = false;
    let mut app = AppBuilder::new().with_config(config).build()?;
    app.editor.set_history_directory(dir.path());
    keys(&mut app, ":echo before-opt-in<ret>/first-search<ret>").await?;
    keys(&mut app, ":set history.commands true<ret>").await?;
    keys(&mut app, ":echo after-opt-in<ret>/second-search<ret>").await?;
    app.editor.registers.flush_prompt_history();
    let prompts = fs::read_to_string(dir.path().join("prompts-v1.json"))?;
    assert!(prompts.contains("after-opt-in"));
    assert!(!prompts.contains("before-opt-in"));
    assert!(!prompts.contains("first-search") && !prompts.contains("second-search"));
    Ok(())
}
