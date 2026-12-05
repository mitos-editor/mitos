use std::{fs, path::Path};

use wasm_encoder::{ComponentSection as _, CustomSection};

use super::{Plugins, COMPONENT_API_SECTION};

const LEGACY_MANIFEST: &str = r#"
api-version = 1
[commands.wrap]
description = "Wrap each selection in delimiters."
selections = true
"#;
const MANIFEST: &str = r#"
schema-version = 1
version = "7.4.3"
[commands.wrap]
description = "Wrap each selection in delimiters."
selections = true
"#;
const COMPONENT: &[u8] = include_bytes!("../tests/fixtures/text-tools.wasm");

fn install(root: &Path, id: &str, manifest: &str, component: &[u8]) -> anyhow::Result<()> {
    let path = root.join(id);
    fs::create_dir(&path)?;
    fs::write(path.join("plugin.toml"), manifest)?;
    fs::write(path.join("plugin.wasm"), component)?;
    Ok(())
}

fn with_version(data: &[u8]) -> Vec<u8> {
    let mut component = COMPONENT.to_vec();
    CustomSection {
        name: COMPONENT_API_SECTION.into(),
        data: data.into(),
    }
    .append_to_component(&mut component);
    component
}

#[test]
fn discovery_stays_lazy_and_package_failures_are_independent() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    install(temp.path(), "broken", LEGACY_MANIFEST, b"invalid WASM")?;
    install(temp.path(), "text-tools", LEGACY_MANIFEST, COMPONENT)?;
    let future = MANIFEST.replace("schema-version = 1", "schema-version = 2");
    install(temp.path(), "future", &future, COMPONENT)?;
    let (plugins, errors) = Plugins::discover(temp.path())?;
    assert_eq!(errors.len(), 1);
    assert!(format!("{:#}", errors[0]).contains("unsupported plugin manifest schema version 2"));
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
fn component_api_version_is_independent_of_the_package_version() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    install(temp.path(), "current", MANIFEST, &with_version(b"0.1.0"))?;
    install(temp.path(), "untagged", MANIFEST, COMPONENT)?;
    install(
        temp.path(),
        "unsupported",
        MANIFEST,
        &with_version(b"9.0.0"),
    )?;
    install(
        temp.path(),
        "malformed-legacy",
        LEGACY_MANIFEST,
        &with_version(b"invalid"),
    )?;
    let mut duplicate = with_version(b"0.1.0");
    CustomSection {
        name: COMPONENT_API_SECTION.into(),
        data: b"0.1.0".as_slice().into(),
    }
    .append_to_component(&mut duplicate);
    install(temp.path(), "duplicate", MANIFEST, &duplicate)?;
    let (plugins, errors) = Plugins::discover(temp.path())?;
    assert!(errors.is_empty());
    let run = |package| -> anyhow::Result<_> {
        let completed = plugins
            .prepare(&format!("{package}.wrap"), vec![], Some(vec!["abc".into()]))?
            .run();
        plugins.finish(completed).unwrap()
    };

    assert_eq!(run("current")?.replace_selections.unwrap(), ["[abc]"]);
    for (package, expected) in [
        ("untagged", "missing its `mitos:api-version` section"),
        (
            "unsupported",
            "unsupported plugin component API version 9.0.0",
        ),
        ("malformed-legacy", "invalid component API version"),
        ("duplicate", "duplicate `mitos:api-version` section"),
    ] {
        let Err(error) = run(package) else {
            panic!("{package} unexpectedly ran");
        };
        assert!(format!("{error:#}").contains(expected), "{error:#}");
    }
    Ok(())
}

#[test]
fn reload_invalidates_results_and_keeps_the_worker_budget() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    for id in ["one", "two", "three"] {
        install(temp.path(), id, LEGACY_MANIFEST, COMPONENT)?;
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
