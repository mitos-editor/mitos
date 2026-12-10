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

    let invalid = plugins
        .prepare("broken.wrap", vec![], Some(vec![]), None)?
        .run();
    assert!(plugins.finish(invalid).unwrap().is_err());

    let completed = plugins
        .prepare(
            "text-tools.wrap",
            vec!["x y".to_owned()],
            Some(vec!["界".to_owned()]),
            None,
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
    let first = plugins.prepare("one.wrap", vec![], Some(vec![]), None)?;
    assert!(plugins
        .prepare("one.wrap", vec![], Some(vec![]), None)
        .is_err());
    let second = plugins.prepare("two.wrap", vec![], Some(vec![]), None)?;

    plugins.replace_with(Plugins::discover(temp.path())?.0);
    assert!(plugins
        .prepare("three.wrap", vec![], Some(vec![]), None)
        .is_err());
    assert!(plugins.finish(first.run()).is_none());
    assert!(plugins
        .prepare("three.wrap", vec![], Some(vec![]), None)
        .is_ok());
    drop(second);
    assert!(!plugins.is_running());
    Ok(())
}

#[test]
fn release_archive_validates_and_replaces_packages() -> anyhow::Result<()> {
    let source = tempfile::tempdir()?;
    let installed = tempfile::tempdir()?;
    install(source.path(), "example", COMPONENT)?;
    let package = source.path().join("example");
    fs::create_dir(package.join("themes"))?;
    fs::write(package.join("themes/example.toml"), "inherits = 'default'")?;
    fs::write(package.join("README.md"), "Author documentation")?;
    fs::write(
        package.join("plugin.toml"),
        format!("{MANIFEST}\n[contributes]\nthemes = true\n"),
    )?;
    let archive = source.path().join("example.tar.gz");
    super::build_archive(&package, &archive)?;
    assert_eq!(
        super::install_archive(&archive, installed.path())?,
        "example"
    );
    let (plugins, errors) = Plugins::discover(installed.path())?;
    assert!(errors.is_empty());
    assert_eq!(plugins.assets().len(), 1);
    assert!(plugins.commands().contains_key("example.wrap"));
    let destination = installed.path().join("example");
    assert!(!destination.join("README.md").exists());

    // A malformed replacement leaves the complete installed package available.
    let broken = source.path().join("broken.tar.gz");
    fs::write(&broken, b"not a gzip archive")?;
    assert!(super::install_archive(&broken, installed.path()).is_err());
    assert!(destination.join("themes/example.toml").is_file());

    fs::write(package.join("plugin.toml"), MANIFEST)?;
    let update = source.path().join("update.tar.gz");
    super::build_archive(&package, &update)?;
    super::install_archive(&update, installed.path())?;
    assert!(destination.join("plugin.wasm").is_file());
    assert!(!destination.join("themes").exists());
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
        .prepare("one.wrap", vec![], Some(vec!["old".into()]), None)?
        .run();
    let two = plugins
        .prepare("two.wrap", vec![], Some(vec!["other".into()]), None)?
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
        .prepare("one.wrap", vec![], Some(vec!["new".into()]), None)?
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
