use std::{fs, path::Path};

use editor_core::{Rope, Selection};

use super::{DocumentContext, ExecutionContext, Plugins, ToolContext};

const MANIFEST: &str = "api-version = 1\n";
const COMPONENT: &[u8] = include_bytes!("../tests/fixtures/text-tools.wasm");

fn context(text: &str) -> ExecutionContext {
    let text = Rope::from(text);
    ExecutionContext {
        document: Some(DocumentContext {
            selection: Some(Selection::single(0, text.len_chars())),
            text,
            language: None,
            file_name: None,
            binary: false,
        }),
        workspace: None,
        workspace_trusted: false,
        tools: ToolContext {
            find_runnable: Box::new(|_, _| None),
            run_process: Box::new(|_, _, _| anyhow::bail!("unexpected process")),
        },
    }
}

fn stage(root: &Path, id: &str) -> anyhow::Result<()> {
    let path = root.join(id);
    fs::create_dir(&path)?;
    fs::write(path.join("plugin.toml"), MANIFEST)?;
    fs::write(path.join("plugin.wasm"), COMPONENT)?;
    Ok(())
}

fn install(root: &Path, id: &str) -> anyhow::Result<()> {
    let source = tempfile::tempdir()?;
    stage(source.path(), id)?;
    let archive = source.path().join("plugin.tar.gz");
    super::build_archive(&source.path().join(id), &archive)?;
    super::install_archive(&archive, root)?;
    Ok(())
}

#[test]
fn invalid_diagnostic_batch_preserves_the_previous_batch() -> anyhow::Result<()> {
    use super::{
        context::Execution,
        runtime::editor_bindings::{Diagnostic, Location, Range},
        DiagnosticUpdate, Severity,
    };

    let mut execution = Execution::new(context("界"), None);
    let finding = |end, message: &str| Diagnostic {
        location: Location::Document(Range { start: 0, end }),
        severity: Severity::Warning,
        message: message.to_owned(),
    };
    execution.set_diagnostics(vec![finding(1, "previous batch")])?;
    assert!(execution
        .set_diagnostics(vec![finding(1, "valid range"), finding(2, "out of bounds")])
        .is_err());

    let Some(DiagnosticUpdate::Buffer(findings)) = execution.finish().diagnostics else {
        anyhow::bail!("expected a buffer diagnostic batch");
    };
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].message, "previous batch");
    Ok(())
}

#[test]
fn discovery_stays_lazy_and_package_failures_are_independent() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    install(temp.path(), "broken")?;
    fs::write(temp.path().join("broken/plugin.wasm"), b"invalid WASM")?;
    install(temp.path(), "text-tools")?;
    let (plugins, errors) = Plugins::discover(temp.path())?;
    assert!(errors.is_empty());
    assert!(plugins.commands().contains_key("broken.wrap"));
    assert!(plugins.commands().contains_key("text-tools.wrap"));

    let invalid = plugins.prepare("broken.wrap", vec![])?.run(context(""));
    assert!(plugins
        .finish(invalid)
        .unwrap()
        .err()
        .expect("expected stale component error")
        .to_string()
        .contains("component has changed"));

    let completed = plugins
        .prepare("text-tools.wrap", vec!["x y".to_owned()])?
        .run(context("界"));
    let output = plugins.finish(completed).unwrap()?;
    assert_eq!(output.replace_selections.unwrap(), ["x y界]"]);
    Ok(())
}

#[test]
fn reload_invalidates_results_and_keeps_the_worker_budget() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    for id in ["one", "two", "three"] {
        install(temp.path(), id)?;
    }
    let (mut plugins, errors) = Plugins::discover(temp.path())?;
    assert!(errors.is_empty());
    let first = plugins.prepare("one.wrap", vec![])?;
    assert!(plugins.prepare("one.wrap", vec![]).is_err());
    let second = plugins.prepare("two.wrap", vec![])?;

    plugins.replace_with(Plugins::discover(temp.path())?.0);
    assert!(plugins.prepare("three.wrap", vec![]).is_err());
    assert!(plugins.finish(first.run(context(""))).is_none());
    assert!(plugins.prepare("three.wrap", vec![]).is_ok());
    drop(second);
    assert!(!plugins.is_running());
    Ok(())
}

#[test]
fn release_archive_validates_and_replaces_packages() -> anyhow::Result<()> {
    let source = tempfile::tempdir()?;
    let installed = tempfile::tempdir()?;
    stage(source.path(), "example")?;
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
    let catalog = super::catalog::Catalog::read(&destination)?;
    assert_eq!(catalog.digest, super::catalog::digest(COMPONENT));
    assert!(catalog.registrations.commands.contains_key("wrap"));
    assert!(!package.join(super::catalog::FILE_NAME).exists());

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
        install(temp.path(), id)?;
    }
    let (mut plugins, errors) = Plugins::discover(temp.path())?;
    assert!(errors.is_empty());

    let one = plugins.prepare("one.wrap", vec![])?.run(context("old"));
    let two = plugins.prepare("two.wrap", vec![])?.run(context("other"));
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
    let restarted = plugins.prepare("one.wrap", vec![])?.run(context("new"));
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

#[test]
fn development_registers_commands_without_an_installed_catalog() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    fs::write(workspace.path().join("plugin.toml"), MANIFEST)?;
    let mut plugins = Plugins::default();
    let prepared = plugins.package_loader()?.development(
        workspace.path(),
        "text-tools",
        COMPONENT.to_vec(),
    )?;
    plugins.replace_package(prepared);
    assert!(plugins.commands().contains_key("text-tools.wrap"));
    assert!(!workspace.path().join(super::catalog::FILE_NAME).exists());
    Ok(())
}

#[test]
fn commands_cannot_register_more_commands_during_execution() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    install(temp.path(), "text-tools")?;
    let (plugins, errors) = Plugins::discover(temp.path())?;
    assert!(errors.is_empty());

    let result = plugins.prepare("text-tools.late", vec![])?.run(context(""));
    let error = plugins
        .finish(result)
        .unwrap()
        .err()
        .expect("registration outside preparation must fail");
    assert!(format!("{error:#}").contains("only be registered during setup"));
    assert!(!plugins.commands().contains_key("text-tools.unexpected"));
    let completed = plugins
        .prepare("text-tools.wrap", vec![])?
        .run(context("text"));
    assert_eq!(
        plugins
            .finish(completed)
            .unwrap()?
            .replace_selections
            .unwrap(),
        ["[text]"],
    );
    Ok(())
}

#[test]
fn tool_command_requests_a_process_at_runtime() -> anyhow::Result<()> {
    use crate::{OutputMode, ProcessOutput};

    let temp = tempfile::tempdir()?;
    install(temp.path(), "text-tools")?;
    let (plugins, errors) = Plugins::discover(temp.path())?;
    assert!(errors.is_empty());

    for discard_stderr in [false, true] {
        let mut context = context("");
        context.tools = ToolContext {
            find_runnable: Box::new(|kind, pattern| {
                assert_eq!(kind, "function");
                assert!(pattern.is_match("TestOne"));
                Some("TestOne".into())
            }),
            run_process: Box::new(move |program, args, options| {
                assert_eq!(program, "go");
                assert_eq!(args, ["test", "-run=^TestOne$"]);
                assert!(matches!(options.stdout, OutputMode::Capture));
                assert_eq!(
                    matches!(options.stderr, OutputMode::Discard),
                    discard_stderr
                );
                Ok(ProcessOutput {
                    exit_code: Some(0),
                    stdout: "tool output".into(),
                    stderr: String::new(),
                })
            }),
        };
        let args = if discard_stderr {
            vec!["discard-stderr".into()]
        } else {
            vec![]
        };
        let completed = plugins.prepare("text-tools.run", args)?.run(context);
        assert_eq!(
            plugins.finish(completed).unwrap()?.status.as_deref(),
            Some("tool output")
        );
    }
    Ok(())
}

#[test]
fn background_processes_require_workspace_open_and_trust() -> anyhow::Result<()> {
    use crate::{context::Execution, PluginEvent};

    let workspace = |trusted| {
        let mut context = context("");
        context.document = None;
        context.workspace_trusted = trusted;
        context
    };

    let mut other_hook = Execution::new(workspace(true), Some(PluginEvent::PostSave));
    assert!(other_hook
        .spawn("tool".into(), vec![])
        .unwrap_err()
        .to_string()
        .contains("workspace-open"));
    assert!(other_hook.finish().background_processes.is_empty());

    let mut untrusted = Execution::new(workspace(false), Some(PluginEvent::WorkspaceOpen));
    assert!(untrusted
        .spawn("tool".into(), vec![])
        .unwrap_err()
        .to_string()
        .contains("trust this workspace"));
    assert!(untrusted.finish().background_processes.is_empty());

    let mut trusted = Execution::new(workspace(true), Some(PluginEvent::WorkspaceOpen));
    trusted.spawn("tool".into(), vec![])?;
    assert_eq!(trusted.finish().background_processes[0].program, "tool");
    Ok(())
}
