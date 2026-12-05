use std::{fs, path::Path};

use super::Plugins;

const MANIFEST: &str = r#"
api-version = 1

[commands.wrap]
description = "Wrap each selection in delimiters."
selections = true
"#;
const COMPONENT: &[u8] = include_bytes!("../tests/fixtures/text-tools.wasm");

fn install(root: &Path, id: &str, component: &[u8]) -> anyhow::Result<()> {
    let path = root.join(id);
    fs::create_dir(&path)?;
    fs::write(path.join("plugin.toml"), MANIFEST)?;
    fs::write(path.join("plugin.wasm"), component)?;
    Ok(())
}

#[test]
fn discovery_stays_lazy_and_package_failures_are_independent() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    install(temp.path(), "broken", b"invalid WASM")?;
    install(temp.path(), "text-tools", COMPONENT)?;
    let (plugins, errors) = Plugins::discover(temp.path())?;
    assert!(errors.is_empty());
    assert_eq!(plugins.commands().len(), 2);

    let invalid = plugins.prepare("broken.wrap", vec![], Some(vec![]))?.run();
    assert!(plugins.finish(invalid).unwrap().is_err());

    let completed = plugins
        .prepare(
            "text-tools.wrap",
            vec!["x y".to_owned()],
            Some(vec!["界".to_owned()]),
        )?
        .run();
    let output = plugins.finish(completed).unwrap()?;
    assert_eq!(output.replace_selections.unwrap(), ["x y界]"]);
    Ok(())
}

#[test]
fn reload_invalidates_results_and_keeps_the_worker_budget() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    for id in ["one", "two", "three"] {
        install(temp.path(), id, COMPONENT)?;
    }
    let (mut plugins, errors) = Plugins::discover(temp.path())?;
    assert!(errors.is_empty());
    let first = plugins.prepare("one.wrap", vec![], Some(vec![]))?;
    assert!(plugins.prepare("one.wrap", vec![], Some(vec![])).is_err());
    let second = plugins.prepare("two.wrap", vec![], Some(vec![]))?;

    plugins.replace_with(Plugins::discover(temp.path())?.0);
    assert!(plugins.prepare("three.wrap", vec![], Some(vec![])).is_err());
    assert!(plugins.finish(first.run()).is_none());
    assert!(plugins.prepare("three.wrap", vec![], Some(vec![])).is_ok());
    drop(second);
    assert!(!plugins.is_running());
    Ok(())
}

#[test]
fn targeted_reload_validates_before_replacing_only_one_package() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    for id in ["one", "two"] {
        install(temp.path(), id, COMPONENT)?;
    }
    let (mut plugins, errors) = Plugins::discover(temp.path())?;
    assert!(errors.is_empty());

    let one = plugins
        .prepare("one.wrap", vec![], Some(vec!["old".into()]))?
        .run();
    let two = plugins
        .prepare("two.wrap", vec![], Some(vec!["other".into()]))?
        .run();
    let path = temp.path().join("one/plugin.wasm");
    fs::write(&path, b"broken")?;
    assert!(plugins
        .package_loader()?
        .installed(temp.path(), "one")
        .is_err());
    assert!(plugins.commands().contains_key("one.wrap"));

    fs::write(path, COMPONENT)?;
    let replacement = plugins.package_loader()?.installed(temp.path(), "one")?;
    assert!(plugins.package_loader().is_err());
    plugins.replace_package(replacement);

    assert!(plugins.finish(one).is_none());
    assert_eq!(
        plugins.finish(two).unwrap()?.replace_selections.unwrap(),
        ["[other]"]
    );
    let restarted = plugins
        .prepare("one.wrap", vec![], Some(vec!["new".into()]))?
        .run();
    assert_eq!(
        plugins
            .finish(restarted)
            .unwrap()?
            .replace_selections
            .unwrap(),
        ["[new]"]
    );
    Ok(())
}
