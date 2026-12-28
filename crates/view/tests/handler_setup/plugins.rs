//! Plugin callbacks and package replacement with no terminal event loop.
use super::Fixture;
use editor_core::Selection;
use view::{current, current_ref, editor::Action, Editor};

fn load(editor: &mut Editor, root: &std::path::Path, id: &str) -> anyhow::Result<()> {
    let dir = root.join(id);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("plugin.toml"), "manifest-version = 1")?;
    std::fs::write(
        dir.join("plugin.wasm"),
        include_bytes!("../../../plugins/tests/fixtures/text-tools.wasm"),
    )?;
    let package = editor.plugin_package_loader()?.installed(root, id)?;
    editor.set_plugin_package(package);
    Ok(())
}

#[tokio::test]
async fn edits_and_selection_changes_use_the_original_snapshot() -> anyhow::Result<()> {
    use editor_core::{smallvec, Range};

    let mut fixture = Fixture::new("éab\n")?;
    let editor = &mut fixture.editor;
    load(editor, fixture.dir.path(), "demo")?;
    let (view, doc) = current!(editor);
    doc.set_selection(
        view.id,
        Selection::new(smallvec![Range::new(1, 0), Range::new(1, 3)], 1),
    );
    let result = editor
        .prepare_plugin_command("demo.flip".into(), vec![])?
        .run()
        .await;
    editor.finish_plugin_command(result)?;
    let (view, doc) = current_ref!(editor);
    let selection = doc.selection(view.id);
    assert_eq!(selection.ranges(), &[Range::new(0, 1), Range::new(3, 1)]);
    assert_eq!(selection.primary_index(), 1);

    let result = editor
        .prepare_plugin_command("demo.conflict".into(), vec![])?
        .run()
        .await;
    let error = editor
        .finish_plugin_command(result)
        .err()
        .expect("two transforms must fail");
    assert!(error.to_string().contains("only one edit"), "{error:#}");
    assert_eq!(current_ref!(editor).1.text(), "éab\n");

    let result = editor
        .prepare_plugin_command("demo.edit".into(), vec![])?
        .run()
        .await;
    editor.finish_plugin_command(result)?;
    let (view, doc) = current!(editor);
    assert_eq!(doc.text(), "[é界]\n");
    assert!(view::editing::undo(doc, view.id));
    assert_eq!(doc.text(), "éab\n");
    Ok(())
}

#[tokio::test]
async fn stale_command_results_are_discarded() -> anyhow::Result<()> {
    let mut fixture = Fixture::new("abc\n")?;
    let editor = &mut fixture.editor;
    load(editor, fixture.dir.path(), "demo")?;
    let (view, doc) = current!(editor);
    doc.set_selection(view.id, Selection::single(0, 1));
    let original = doc.id();
    let result = editor
        .prepare_plugin_command("demo.wrap".into(), vec![])?
        .run()
        .await;
    editor.new_file(Action::Replace);
    editor.switch(original, Action::Replace);
    assert!(editor.finish_plugin_command(result)?.is_none());

    let result = editor
        .prepare_plugin_command("demo.wrap".into(), vec![])?
        .run()
        .await;
    let (view, doc) = current!(editor);
    doc.set_selection(view.id, Selection::single(1, 2));
    assert!(editor.finish_plugin_command(result)?.is_none());
    assert_eq!(current_ref!(editor).1.text(), "abc\n");
    Ok(())
}

#[tokio::test]
async fn reload_discards_late_results_but_keeps_other_packages_running() -> anyhow::Result<()> {
    let mut fixture = Fixture::new("abc\n")?;
    let editor = &mut fixture.editor;
    let root = fixture.dir.path();
    load(editor, root, "demo")?;
    load(editor, root, "other")?;
    let (view, doc) = current!(editor);
    doc.set_selection(view.id, Selection::single(0, 1));
    let old = editor
        .prepare_plugin_command("demo.wrap".into(), vec![])?
        .run()
        .await;
    let other = editor.prepare_plugin_command("other.wrap".into(), vec![])?;

    load(editor, root, "demo")?;
    assert!(editor.finish_plugin_command(old)?.is_none());
    assert_eq!(current_ref!(editor).1.text(), "abc\n");
    assert!(editor.finish_plugin_command(other.run().await)?.is_some());
    assert_eq!(current_ref!(editor).1.text(), "[a]bc\n");
    Ok(())
}

#[tokio::test]
async fn targeted_reload_only_cancels_the_owning_picker() -> anyhow::Result<()> {
    let mut fixture = Fixture::new("")?;
    let editor = &mut fixture.editor;
    let root = fixture.dir.path();
    load(editor, root, "demo")?;
    load(editor, root, "other")?;
    let result = editor
        .prepare_plugin_command("demo.browse".into(), vec![])?
        .run()
        .await;
    let Some(view::features::plugins::PluginOutcome::Picker(picker)) =
        editor.finish_plugin_command(result)?
    else {
        anyhow::bail!("expected a picker");
    };
    load(editor, root, "other")?;
    assert!(picker.is_active());
    assert_eq!(
        picker.search(String::new(), 0).await?.0[0].label,
        "Initial row"
    );
    std::fs::write(root.join("demo/plugin.wasm"), b"broken")?;
    assert!(editor
        .plugin_package_loader()?
        .installed(root, "demo")
        .is_err());
    assert!(picker.is_active());

    load(editor, root, "demo")?;
    assert!(!picker.is_active());
    Ok(())
}
