use std::{fs, path::Path};

use super::{CommandInput, Plugins};

fn package(root: &Path, id: &str, source: &str) -> anyhow::Result<()> {
    let path = root.join(id);
    fs::create_dir(&path)?;
    fs::write(
        path.join("plugin.toml"),
        "api-version = 1\n[commands.run]\ndescription = 'Run'",
    )?;
    fs::write(path.join("init.lua"), source)?;
    Ok(())
}

fn input() -> CommandInput<'static> {
    CommandInput {
        args: &[],
        selections: None,
    }
}

#[test]
fn discovers_without_running_lua_and_keeps_each_package_state_private() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let counter = "counter = 0; return { run = function() counter = counter + 1; return { status = tostring(counter) } end }";
    package(root, "broken", "this is not valid Lua")?;
    package(root, "first", counter)?;
    package(root, "second", counter)?;
    let (mut plugins, errors) = Plugins::discover(root)?;
    assert!(errors.is_empty());
    assert_eq!(plugins.commands().len(), 3);
    assert!(plugins.invoke("broken.run", input()).is_err());
    for (name, status) in [("first.run", "1"), ("first.run", "2"), ("second.run", "1")] {
        assert_eq!(
            plugins.invoke(name, input())?.status.as_deref(),
            Some(status)
        );
    }
    Ok(())
}

#[test]
fn limits_running_lua_and_keeps_ambient_libraries_out_of_scope() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    package(root, "init-loop", "while true do end")?;
    package(
        root,
        "command-loop",
        "return { run = function() while true do end end }",
    )?;
    package(
        root,
        "memory",
        "return { run = function() return { status = string.rep('x', 16 * 1024 * 1024) } end }",
    )?;
    package(root, "restricted", "return { run = function() assert(not (io or os or debug or require or loadfile or pcall or coroutine)); return { status = _VERSION } end }")?;
    let (mut plugins, errors) = Plugins::discover(root)?;
    assert!(errors.is_empty());
    for name in ["init-loop.run", "command-loop.run"] {
        let Err(error) = plugins.invoke(name, input()) else {
            panic!("expected a limit error");
        };
        assert!(format!("{error:#}").contains("execution limit"));
    }
    let Err(error) = plugins.invoke("memory.run", input()) else {
        panic!("expected an allocation error");
    };
    assert!(format!("{error:#}").contains("memory"));
    assert_eq!(
        plugins.invoke("restricted.run", input())?.status.as_deref(),
        Some("Lua 5.4")
    );
    Ok(())
}
