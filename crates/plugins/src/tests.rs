use std::{fs, path::Path};

use editor_core::{Rope, Selection};

use super::context::Callback;
use super::{DocumentContext, ExecutionContext, Plugins};

const MANIFEST: &str = "manifest-version = 1\n";
const COMPONENT: &[u8] = include_bytes!("../tests/fixtures/text-tools.wasm");

fn replacements(output: crate::CommandOutput) -> Vec<String> {
    let Some(crate::DocumentEffect::ReplaceSelections(values)) = output.document else {
        panic!("expected selection replacements")
    };
    values
}

fn context(text: &str) -> ExecutionContext {
    let text = Rope::from(text);
    ExecutionContext {
        settings: None,
        document: Some(DocumentContext {
            mode: None,
            selection: Some(Selection::single(0, text.len_chars())),
            text,
            language: None,
            file_name: None,
            path: None,
            modified: false,
            binary: false,
            syntax: None,
        }),
        workspace: None,
        workspace_trusted: false,
        jobs: None,
        run_process: Box::new(|_, _, _| anyhow::bail!("unexpected process")),
    }
}

fn stage(root: &Path, id: &str) -> anyhow::Result<()> {
    let path = root.join(id);
    fs::create_dir(&path)?;
    fs::write(path.join("plugin.toml"), MANIFEST)?;
    fs::write(path.join("plugin.wasm"), COMPONENT)?;
    Ok(())
}

fn load(root: &Path) -> anyhow::Result<Plugins> {
    let mut plugins = Plugins::default();
    let prepared = plugins.package_loader()?.all(root)?;
    plugins.replace_with(prepared);
    Ok(plugins)
}

#[test]
fn rust_sdk_version_matches_the_wit_package() -> anyhow::Result<()> {
    let sdk: toml::Table = toml::from_str(include_str!("../../plugin-sdk/Cargo.toml"))?;
    assert_eq!(sdk["package"]["version"].as_str(), Some(crate::API_VERSION));
    Ok(())
}

#[test]
fn manifest_format_is_independent_of_the_component_api() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let manifest = root.path().join("plugin.toml");
    let read = || crate::manifest::read_package(root.path(), "example");
    fs::write(&manifest, "api-version = 1")?;
    assert!(read()?.is_some());

    fs::write(&manifest, "manifest-version = 2")?;
    let error = read().err().unwrap().to_string();
    assert!(error.contains("manifest version 2"), "{error}");
    assert!(error.contains("manifest-version = 1"), "{error}");

    fs::write(&manifest, "api-version = 1\n[commands.wrap]")?;
    let error = read().err().unwrap().to_string();
    assert!(
        error.contains("register commands and hooks in setup"),
        "{error}"
    );
    Ok(())
}

#[test]
fn packaging_requires_versioned_plugin_bindings() -> anyhow::Result<()> {
    let source = tempfile::NamedTempFile::new()?;
    fs::write(source.path(), b"\0asm\x01\0\0\0")?;
    let error = crate::pack_core_module(source.path())
        .unwrap_err()
        .to_string();
    assert!(error.contains("missing plugin callbacks"), "{error}");
    assert!(error.contains(crate::API_VERSION), "{error}");
    Ok(())
}

#[test]
fn component_versions_are_checked_before_setup() -> anyhow::Result<()> {
    // Change the version in the fixture's interface names without changing their encoded lengths.
    fn targeting(version: &[u8; 5]) -> Vec<u8> {
        let mut bytes = COMPONENT.to_vec();
        for (i, name) in COMPONENT.windows(6).enumerate() {
            if name == b"@0.5.0" {
                bytes[i + 1..i + 6].copy_from_slice(version);
            }
        }
        bytes
    }

    let engine = crate::runtime::engine()?;
    let load = |version| crate::runtime::Runtime::compile(&engine, &targeting(version));
    load(b"0.5.1")?;
    for version in [b"0.0.1", b"0.1.0", b"0.2.0", b"0.3.0", b"0.4.0"] {
        let error = load(version)
            .expect_err("incompatible component")
            .to_string();
        assert!(error.contains(std::str::from_utf8(version)?), "{error}");
        assert!(error.contains(crate::API_VERSION), "{error}");
        assert!(error.contains("rebuild"), "{error}");
    }
    Ok(())
}

#[test]
fn setup_caps_registration_text_across_commands_and_hooks() -> anyhow::Result<()> {
    use crate::{registrations::Registrations, runtime::catalog_bindings as api};

    let mut registrations = Registrations::default();
    registrations.register(api::Command {
        name: "test".into(),
        description: "x".repeat(32 * 1024),
        required: vec![],
        optional: vec![],
        flags: vec![],
        variadic: false,
        confirm: None,
        aliases: vec![],
        action: None,
        language: None,
        filename: None,
        inside: None,
        key: None,
        selection: false,
    })?;
    let error = registrations
        .register_hook(api::Hook {
            files: None,
            name: "opened".into(),
            events: vec![api::Event::DocumentOpen],
            language: Some("y".repeat(32 * 1024)),
        })
        .unwrap_err();
    assert!(error.to_string().contains("exceed"), "{error}");
    Ok(())
}

#[test]
fn file_diagnostics_keep_the_reporting_tools_directory() -> anyhow::Result<()> {
    use crate::{context::Execution, runtime::editor_bindings as api, WorkingDirectory};

    let mut ctx = context("");
    ctx.workspace_trusted = true;
    ctx.run_process = Box::new(|_, _, _| {
        Ok(crate::ProcessOutput {
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        })
    });
    let mut execution = Execution::new(ctx, Callback::Command);
    let options = |directory| crate::ProcessOptions {
        directory,
        stdin: None,
        stdout: crate::OutputMode::Discard,
        stderr: crate::OutputMode::Discard,
    };
    execution.run_process("check".into(), vec![], options(WorkingDirectory::Workspace))?;
    execution.set_diagnostics(
        Some(15),
        vec![api::Diagnostic {
            location: api::Location::File(api::FilePosition {
                file: "main.rs".into(),
                line: 1,
                column: None,
            }),
            severity: api::Severity::Warning,
            message: "problem".into(),
        }],
    )?;
    execution.run_process("summary".into(), vec![], options(WorkingDirectory::Current))?;
    assert!(matches!(
        execution.finish().document,
        Some(crate::DocumentEffect::Diagnostics {
            group: Some(15),
            update: crate::DiagnosticUpdate::Files {
                directory: WorkingDirectory::Workspace,
                ..
            }
        })
    ));
    Ok(())
}

#[test]
fn invalid_diagnostic_batch_stages_nothing() -> anyhow::Result<()> {
    use super::{
        context::Execution,
        runtime::editor_bindings::{Diagnostic, Location, Range},
        DiagnosticUpdate, Severity,
    };

    let mut execution = Execution::new(context("界"), Callback::Command);
    let finding = |end, message: &str| Diagnostic {
        location: Location::Document(Range { start: 0, end }),
        severity: Severity::Warning,
        message: message.to_owned(),
    };
    assert!(execution.set_diagnostics(Some(16), vec![]).is_err());
    assert!(execution
        .set_diagnostics(
            Some(1),
            vec![finding(1, "valid range"), finding(2, "out of bounds")]
        )
        .is_err());

    execution.set_diagnostics(None, vec![finding(1, "good batch")])?;
    let Some(crate::DocumentEffect::Diagnostics {
        group: None,
        update: DiagnosticUpdate::Buffer(findings),
    }) = execution.finish().document
    else {
        anyhow::bail!("expected a buffer diagnostic batch");
    };
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].message, "good batch");
    Ok(())
}

#[test]
fn reload_validates_all_components_before_replacing_the_live_plugins() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    stage(temp.path(), "text-tools")?;
    let plugins = load(temp.path())?;
    fs::write(temp.path().join("text-tools/plugin.wasm"), b"invalid WASM")?;
    let error = plugins
        .package_loader()?
        .all(temp.path())
        .err()
        .expect("broken component");
    assert!(error.to_string().contains("plugin.wasm"), "{error:#}");

    // The live plugin still uses the code prepared before the on-disk change.
    let completed = plugins
        .prepare("text-tools.wrap", vec!["x y".to_owned()])?
        .run(context("界"));
    let output = plugins.finish(completed).unwrap()?;
    assert_eq!(replacements(output), ["x y界]"]);
    Ok(())
}

#[test]
fn reload_invalidates_results_and_keeps_the_worker_budget() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    for id in ["one", "two", "three"] {
        stage(temp.path(), id)?;
    }
    let mut plugins = load(temp.path())?;
    let first = plugins.prepare("one.wrap", vec![])?;
    assert!(plugins.prepare("one.wrap", vec![]).is_err());
    let second = plugins.prepare("two.wrap", vec![])?;

    plugins.replace_with(plugins.package_loader()?.all(temp.path())?);
    assert!(plugins.prepare("three.wrap", vec![]).is_err());
    assert!(plugins.finish(first.run(context(""))).is_none());
    assert!(plugins.prepare("three.wrap", vec![]).is_ok());
    drop(second);
    assert!(!plugins.is_running());
    Ok(())
}

#[test]
fn repository_suffix_is_only_removed_from_source_directory_names() -> anyhow::Result<()> {
    for name in ["go", "go.ms"] {
        assert_eq!(super::package_name(Path::new(name))?, "go");
    }
    for name in ["go.ms.ms", ".ms", "Go.ms", "go.other"] {
        assert!(super::package_name(Path::new(name)).is_err(), "{name}");
    }
    assert!(!super::is_package_name("go.ms"));
    Ok(())
}

fn release() -> super::Release {
    super::Release {
        repository: "owner/example.ms".into(),
        tag: "v1".into(),
    }
}

#[test]
fn release_update_only_replaces_the_expected_installation() -> anyhow::Result<()> {
    use super::InstallMode::{Missing, Update};

    let source = tempfile::tempdir()?;
    let installed = tempfile::tempdir()?;
    stage(source.path(), "example.ms")?;
    let archive = source.path().join("example.tar.gz");
    super::build_archive(&source.path().join("example.ms"), &archive)?;
    let root = installed.path();
    let install = |release, mode| {
        super::install_release(fs::File::open(&archive)?, root, "example", release, mode)
    };
    let next = super::Release {
        tag: "v2".into(),
        ..release()
    };
    install(release(), Missing)?;
    install(next.clone(), Update(release()))?;
    assert!(install(release(), Update(release())).is_err());
    assert_eq!(
        super::installed_release(root, "example")?,
        Some(next.clone())
    );
    super::uninstall(root, "example")?;
    assert!(install(release(), Update(next)).is_err());
    assert!(!root.join("example").exists());
    Ok(())
}

#[test]
fn release_must_match_the_repository_before_replacing_a_plugin() -> anyhow::Result<()> {
    let source = tempfile::tempdir()?;
    let installed = tempfile::tempdir()?;
    stage(source.path(), "example.ms")?;
    let archive = source.path().join("example.tar.gz");
    super::build_archive(&source.path().join("example.ms"), &archive)?;
    let download = || fs::File::open(&archive);
    assert_eq!(
        super::install_release(
            download()?,
            installed.path(),
            "example",
            release(),
            super::InstallMode::Replace
        )?,
        "example"
    );
    assert_eq!(
        super::installed_release(installed.path(), "example")?,
        Some(release())
    );
    let error = super::install_release(
        download()?,
        installed.path(),
        "example",
        release(),
        super::InstallMode::Missing,
    )
    .unwrap_err();
    assert!(error.to_string().contains("already exists"));
    let existing = installed.path().join("example/plugin.toml");
    fs::write(&existing, "previous")?;
    let error = super::install_release(
        download()?,
        installed.path(),
        "other",
        release(),
        super::InstallMode::Replace,
    )
    .unwrap_err();
    assert!(error.to_string().contains("expected plugin 'other'"));
    assert_eq!(fs::read_to_string(existing)?, "previous");
    assert!(!installed.path().join("other").exists());
    assert_eq!(
        super::installed_release(installed.path(), "example")?,
        Some(release())
    );
    assert_eq!(super::installed_names(installed.path())?, ["example"]);
    super::install_archive(&archive, installed.path())?;
    assert_eq!(super::installed_release(installed.path(), "example")?, None);
    super::uninstall(installed.path(), "example")?;
    assert!(super::installed_names(installed.path())?.is_empty());
    Ok(())
}

#[test]
fn plugin_management_preserves_source_trees_and_extra_files() -> anyhow::Result<()> {
    let source = tempfile::tempdir()?;
    let installed = tempfile::tempdir()?;
    stage(source.path(), "example")?;
    let archive = source.path().join("example.tar.gz");
    super::build_archive(&source.path().join("example"), &archive)?;
    stage(installed.path(), "example")?;
    let extra = installed.path().join("example/Cargo.toml");
    for _ in 0..2 {
        fs::write(&extra, "local changes")?;
        assert!(super::install_archive(&archive, installed.path()).is_err());
        assert!(super::uninstall(installed.path(), "example").is_err());
        assert_eq!(fs::read_to_string(&extra)?, "local changes");
        fs::remove_file(&extra)?;
        super::install_archive(&archive, installed.path())?;
    }
    assert!(super::uninstall(installed.path(), "../example").is_err());
    let _lock = fs::File::open(installed.path().join(".install-locks/example"))?;
    _lock.lock()?;
    assert!(super::uninstall(installed.path(), "example").is_err());
    assert!(installed.path().join("example/plugin.toml").exists());
    Ok(())
}

#[test]
fn release_download_size_includes_data_after_the_archive() -> anyhow::Result<()> {
    use std::io::Read as _;

    let source = tempfile::tempdir()?;
    let installed = tempfile::tempdir()?;
    stage(source.path(), "example")?;
    stage(installed.path(), "example")?;
    let previous = installed.path().join("example/plugin.toml");
    fs::write(&previous, "previous")?;
    let archive = source.path().join("example.tar.gz");
    super::build_archive(&source.path().join("example"), &archive)?;
    let oversized = fs::File::open(archive)?.chain(std::io::repeat(0).take(18 * 1024 * 1024));
    let error = super::install_release(
        oversized,
        installed.path(),
        "example",
        release(),
        super::InstallMode::Replace,
    )
    .unwrap_err();
    assert!(error.to_string().contains("too large"));
    assert_eq!(fs::read_to_string(previous)?, "previous");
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
    let discovered = crate::discover(installed.path())?;
    assert!(discovered.errors.is_empty());
    assert_eq!(discovered.assets.len(), 1);
    let plugins = load(installed.path())?;
    assert!(plugins.commands().contains_key("example.wrap"));
    let destination = installed.path().join("example");
    assert!(!destination.join("README.md").exists());
    assert!(!destination.join("registrations.toml").exists());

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
        stage(temp.path(), id)?;
    }
    let mut plugins = load(temp.path())?;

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
    assert_eq!(replacements(plugins.finish(two).unwrap()?), ["[other]"]);
    let restarted = plugins.prepare("one.wrap", vec![])?.run(context("new"));
    assert_eq!(replacements(plugins.finish(restarted).unwrap()?), ["[new]"]);
    Ok(())
}

#[test]
fn development_registers_commands_in_memory() -> anyhow::Result<()> {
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
    assert!(!workspace.path().join("registrations.toml").exists());
    Ok(())
}

#[test]
fn commands_cannot_register_more_commands_during_execution() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    stage(temp.path(), "text-tools")?;
    let plugins = load(temp.path())?;

    let result = plugins.prepare("text-tools.late", vec![])?.run(context(""));
    let error = plugins
        .finish(result)
        .unwrap()
        .err()
        .expect("registration outside preparation must fail");
    assert!(format!("{error:#}").contains("only be registered during setup"));
    assert!(!plugins.commands().contains_key("text-tools.unexpected"));
    // Recover from the trap using the already compiled component.
    fs::write(temp.path().join("text-tools/plugin.wasm"), b"invalid WASM")?;
    let completed = plugins
        .prepare("text-tools.wrap", vec![])?
        .run(context("text"));
    assert_eq!(
        replacements(plugins.finish(completed).unwrap()?),
        ["[text]"],
    );
    Ok(())
}

#[test]
fn tool_command_requests_a_process_at_runtime() -> anyhow::Result<()> {
    use crate::{OutputMode, ProcessOutput};

    let temp = tempfile::tempdir()?;
    stage(temp.path(), "text-tools")?;
    let plugins = load(temp.path())?;

    for discard_stderr in [false, true] {
        let mut context = context("");
        struct Syntax;
        impl crate::SyntaxProvider for Syntax {
            fn nodes(
                &self,
                _: editor_core::RopeSlice<'_>,
                _: &str,
                _: std::ops::Range<usize>,
            ) -> anyhow::Result<Vec<crate::SyntaxNode>> {
                Ok(vec![])
            }

            fn syntax_path(
                &self,
                _: editor_core::RopeSlice<'_>,
                _: usize,
            ) -> Vec<crate::SyntaxNode> {
                vec![]
            }
            fn tag_at_cursor(
                &self,
                _: editor_core::RopeSlice<'_>,
                _: usize,
                kind: &str,
                pattern: &regex::Regex,
            ) -> Option<crate::SyntaxTag> {
                assert_eq!(kind, "function");
                assert!(pattern.is_match("TestOne"));
                Some(crate::SyntaxTag {
                    name: "TestOne".into(),
                    kind: kind.into(),
                    range: crate::TextRange { start: 0, end: 7 },
                })
            }
        }
        context.document.as_mut().unwrap().syntax = Some(Box::new(Syntax));
        context.workspace_trusted = true;
        context.run_process = Box::new(move |program, args, options| {
            assert_eq!(program, "go");
            assert_eq!(args, ["test", "-run=^TestOne$"]);
            assert!(options.stdin.is_none());
            assert!(matches!(
                options.directory,
                crate::WorkingDirectory::Current
            ));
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
        });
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
fn commands_keep_the_first_interaction_and_can_also_update_the_quicklist() -> anyhow::Result<()> {
    use crate::{context::Execution, runtime::ui, Interaction};

    let prompt = || ui::PromptRequest {
        label: "Project".into(),
        handler: 1,
        value: None,
    };
    let picker = || ui::PickerSpec {
        title: "Projects".into(),
        columns: vec![],
        preview: None,
        source: ui::PickerSource::Items(vec![]),
        select: None,
        actions: vec![],
    };
    let expected = "a command can open one picker or prompt";
    let root = tempfile::tempdir()?;
    let mut ctx = context("");
    ctx.workspace = Some(root.path().to_str().unwrap().into());
    ctx.workspace_trusted = true;
    let mut command = Execution::new(ctx, Callback::Command);
    command.request_prompt(prompt())?;
    command.set_quicklist(vec![])?;
    assert_eq!(
        command.open_picker(picker()).unwrap_err().to_string(),
        expected
    );
    let output = command.finish();
    assert!(matches!(output.interaction, Some(Interaction::Prompt(_))));
    assert_eq!(output.quicklist, Some(vec![]));

    let mut command = Execution::new(context(""), Callback::Command);
    command.open_picker(picker())?;
    assert_eq!(
        command.request_prompt(prompt()).unwrap_err().to_string(),
        expected
    );
    assert!(matches!(
        command.finish().interaction,
        Some(Interaction::Picker(_))
    ));
    Ok(())
}

#[test]
fn quicklist_checks_the_whole_batch_before_replacing_it() -> anyhow::Result<()> {
    use crate::{context::Execution, runtime::ui::FileTarget};
    let root = tempfile::tempdir()?;
    fs::write(root.path().join("a.rs"), "a\nb")?;
    let item = |path: &str, line| FileTarget {
        path: path.into(),
        line: Some(line),
    };
    let mut ctx = context("");
    ctx.workspace = Some(root.path().to_str().unwrap().into());
    assert!(Execution::new(ctx, Callback::Command)
        .set_quicklist(vec![])
        .is_err());
    let mut ctx = context("");
    ctx.workspace = Some(root.path().to_str().unwrap().into());
    ctx.workspace_trusted = true;
    let mut command = Execution::new(ctx, Callback::Command);
    assert!(command
        .set_quicklist(vec![item("a.rs", 1), item("../a.rs", 1)])
        .is_err());
    assert!(command.set_quicklist(vec![item("a.rs", 0)]).is_err());
    command.set_quicklist(vec![item("a.rs", 2)])?;
    assert!(command.set_quicklist(vec![]).is_err());
    assert_eq!(
        command.finish().quicklist.unwrap(),
        [(root.path().join("a.rs").canonicalize()?, 1)]
    );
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

    let mut other_hook = Execution::new(workspace(true), Callback::Hook(PluginEvent::PostSave));
    assert!(other_hook
        .spawn("tool".into(), vec![])
        .unwrap_err()
        .to_string()
        .contains("workspace-open"));
    assert!(other_hook.finish().background_processes.is_empty());

    let mut untrusted =
        Execution::new(workspace(false), Callback::Hook(PluginEvent::WorkspaceOpen));
    assert!(untrusted
        .spawn("tool".into(), vec![])
        .unwrap_err()
        .to_string()
        .contains("trust this workspace"));
    assert!(untrusted.finish().background_processes.is_empty());

    let mut trusted = Execution::new(workspace(true), Callback::Hook(PluginEvent::WorkspaceOpen));
    trusted.spawn("tool".into(), vec![])?;
    assert_eq!(trusted.finish().background_processes[0].program, "tool");
    Ok(())
}

#[test]
fn file_previews_check_workspace_and_keep_the_original_action() -> anyhow::Result<()> {
    use crate::{context::Execution, runtime::ui::*};
    let root = tempfile::tempdir()?;
    fs::write(root.path().join("source.rs"), "source")?;
    let picker = |path: &str| PickerSpec {
        title: "Files".into(),
        columns: vec![],
        preview: Some(Preview::Files),
        select: None,
        actions: vec![],
        source: PickerSource::Items(vec![Choice {
            item: PickerItem {
                id: "1".into(),
                label: "Source".into(),
                details: vec![],
                cells: vec![],
                preview: None,
                actions: vec![],
                location: None,
            },
            action: PickerAction::OpenFile(FileTarget {
                path: path.into(),
                line: Some(1),
            }),
        }]),
    };
    let mut ctx = context("");
    ctx.workspace = Some(root.path().to_str().unwrap().into());
    ctx.workspace_trusted = true;
    let mut command = Execution::new(ctx, Callback::Command);
    assert!(command.open_picker(picker("../source.rs")).is_err());
    #[cfg(unix)]
    {
        let outside = tempfile::NamedTempFile::new()?;
        std::os::unix::fs::symlink(outside.path(), root.path().join("link.rs"))?;
        assert!(command.open_picker(picker("link.rs")).is_err());
    }
    command.open_picker(picker("source.rs"))?;
    let Some(crate::Interaction::Picker(picker)) = command.finish().interaction else {
        panic!("expected a picker")
    };
    let PickerSource::Items(rows) = picker.source else {
        panic!()
    };
    assert!(Path::new(&rows[0].item.location.as_ref().unwrap().path).is_absolute());
    assert!(matches!(&rows[0].action,PickerAction::OpenFile(f) if f.path=="source.rs"));
    Ok(())
}

#[test]
fn fixed_rows_with_text_open_a_plain_preview() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    stage(dir.path(), "demo")?;
    fs::write(
        dir.path().join("demo/plugin.wasm"),
        include_bytes!("../tests/fixtures/interactions.wasm"),
    )?;
    let plugins = load(dir.path())?;
    let completed = plugins.prepare("demo.actions", vec![])?.run(context(""));
    let mut output = plugins.finish(completed).unwrap()?;
    let Some(crate::Interaction::Picker(picker)) =
        plugins.take_interaction("demo.actions", &mut output)
    else {
        panic!("expected a picker")
    };
    assert!(matches!(picker.preview(), Some(crate::PreviewMode::Text)));
    assert_eq!(
        picker.items().unwrap()[0].preview.as_deref(),
        Some("Details")
    );
    Ok(())
}

#[test]
fn lazy_previews_load_one_selected_row_through_wasm() -> anyhow::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(async {
            let dir = tempfile::tempdir()?;
            stage(dir.path(), "demo")?;
            fs::write(
                dir.path().join("demo/plugin.wasm"),
                include_bytes!("../tests/fixtures/interactions.wasm"),
            )?;
            let plugins = load(dir.path())?;
            let completed = plugins.prepare("demo.details", vec![])?.run(context(""));
            let mut output = plugins.finish(completed).unwrap()?;
            let Some(crate::Interaction::Picker(session)) =
                plugins.take_interaction("demo.details", &mut output)
            else {
                panic!("expected a picker")
            };
            let (rows, _) = session.search(String::new(), 0, context("")).await?;
            assert_eq!(rows[0].preview.as_deref(), Some("Body 0"));
            assert_eq!(
                session
                    .load_preview(rows[0].id.clone(), context(""))
                    .await?,
                "Full description for 0 in project"
            );
            Ok(())
        })
}

#[test]
fn rejected_picker_actions_leave_the_command_free_to_open_another_picker() -> anyhow::Result<()> {
    use crate::{
        context::Execution,
        runtime::ui::{PickerSource, PickerSpec, Preview},
    };
    let mut command = Execution::new(context(""), Callback::Command);
    let picker = || PickerSpec {
        title: "Issues".into(),
        columns: vec![],
        preview: None,
        source: PickerSource::Items(vec![]),
        select: None,
        actions: vec![],
    };
    let invalid = PickerSpec {
        preview: Some(Preview::Syntax("markdown".into())),
        select: Some(1),
        actions: vec![("Reply".into(), 2), ("Reply".into(), 3)],
        ..picker()
    };
    assert!(command.open_picker(invalid).is_err());
    command.open_picker(picker())?;
    let Some(crate::Interaction::Picker(spec)) = command.finish().interaction else {
        panic!("expected a picker")
    };
    assert!(spec.preview.is_none());
    assert!(spec.select.is_none());
    assert!(spec.actions.is_empty());
    Ok(())
}

#[test]
fn preview_mode_checks_the_language_and_enables_the_pane() -> anyhow::Result<()> {
    use crate::{
        context::Execution,
        runtime::ui::{PickerSource, PickerSpec, Preview},
    };
    let mut command = Execution::new(context(""), Callback::Command);
    let picker = |mode| PickerSpec {
        title: "Issues".into(),
        columns: vec![],
        preview: Some(mode),
        source: PickerSource::Items(vec![]),
        select: None,
        actions: vec![],
    };
    assert!(command
        .open_picker(picker(Preview::Syntax("bad\nname".into())))
        .is_err());
    command.open_picker(picker(Preview::Syntax("markdown".into())))?;
    let Some(crate::Interaction::Picker(spec)) = command.finish().interaction else {
        panic!("expected a picker")
    };
    assert!(matches!(spec.preview, Some(Preview::Syntax(_))));
    Ok(())
}

#[test]
fn document_effects_exclude_each_other_in_either_order() -> anyhow::Result<()> {
    use crate::{context::Execution, runtime::editor_bindings as api};

    let mut command = Execution::new(context("abc"), Callback::Command);
    command.replace_selections(vec!["ABC".into()])?;
    assert!(command.set_diagnostics(None, vec![]).is_err());
    assert!(command.set_selection(command.selection()?).is_err());
    assert!(command.replace_selections(vec!["[abc]".into()]).is_err());
    command.message("first".into())?;
    command.message("last".into())?;
    let output = command.finish();
    assert_eq!(output.status.as_deref(), Some("last"));
    assert_eq!(replacements(output), ["ABC"]);

    let mut command = Execution::new(context("abc"), Callback::Command);
    command.set_diagnostics(None, vec![])?;
    assert!(command.set_diagnostics(None, vec![]).is_err());
    assert!(command.replace_selections(vec!["ABC".into()]).is_err());
    assert!(command
        .edit(vec![api::TextEdit {
            range: api::Range { start: 0, end: 1 },
            text: String::new(),
        }])
        .is_err());

    let mut picker = context("");
    picker.document = None;
    picker.workspace_trusted = true;
    picker.run_process = Box::new(|_, _, _| {
        Ok(crate::ProcessOutput {
            stdout: String::new(),
            stderr: String::new(),
            exit_code: Some(0),
        })
    });
    let mut picker = Execution::new(picker, Callback::Picker);
    assert!(picker.set_diagnostics(None, vec![]).is_err());
    picker.run_process(
        "check".into(),
        vec![],
        crate::ProcessOptions {
            directory: crate::WorkingDirectory::Current,
            stdin: None,
            stdout: crate::OutputMode::Capture,
            stderr: crate::OutputMode::Capture,
        },
    )?;
    assert!(picker
        .set_diagnostics(
            None,
            vec![api::Diagnostic {
                location: api::Location::File(api::FilePosition {
                    file: "a".into(),
                    line: 1,
                    column: None
                }),
                severity: api::Severity::Warning,
                message: "problem".into(),
            }]
        )
        .is_err());
    Ok(())
}

#[test]
fn selections_include_empty_ranges_and_respect_graphemes() -> anyhow::Result<()> {
    use crate::{context::Execution, runtime::editor_bindings as api};
    use editor_core::{smallvec, Range};

    let mut ctx = context("e\u{301}界");
    ctx.document.as_mut().unwrap().selection = Some(Selection::new(
        smallvec![Range::new(0, 2), Range::new(3, 2), Range::point(3),],
        0,
    ));
    let mut command = Execution::new(ctx, Callback::Command);
    assert_eq!(command.cursor()?, 0);
    assert_eq!(command.selected_texts()?, ["e\u{301}", "界"]);
    let mut value = command.selection()?;
    assert_eq!(value.primary, 0);
    assert_eq!(
        value
            .ranges
            .iter()
            .map(|r| (r.anchor, r.head))
            .collect::<Vec<_>>(),
        [(0, 2), (3, 2), (3, 3)]
    );
    let range = |anchor, head| api::SelectionRange { anchor, head };
    for ranges in [
        vec![],
        vec![range(1, 2)],
        vec![range(0, 4)],
        vec![range(0, 3), range(2, 3)],
        vec![range(3, 2), range(0, 2)],
    ] {
        assert!(command
            .set_selection(api::Selection { ranges, primary: 0 })
            .is_err());
    }
    value.primary = 3;
    assert!(command.set_selection(value).is_err());
    command.set_selection(command.selection()?)?;
    Ok(())
}

#[test]
fn invalid_edit_batches_stage_nothing() {
    use crate::{context::Execution, runtime::editor_bindings as api};
    let mut command = Execution::new(context("界ab"), Callback::Command);
    let edit = |start, end| api::TextEdit {
        range: api::Range { start, end },
        text: "x".into(),
    };
    for edits in [
        vec![],
        vec![edit(2, 1)],
        vec![edit(0, 4)],
        vec![edit(0, 2), edit(1, 3)],
        vec![edit(2, 3), edit(0, 1)],
        vec![edit(0, 0); crate::MAX_SELECTIONS + 1],
        vec![api::TextEdit {
            text: "x".repeat(crate::MAX_TEXT_BYTES + 1),
            ..edit(0, 0)
        }],
    ] {
        assert!(command.edit(edits).is_err());
    }
    assert!(command.finish().document.is_none());
}

#[test]
fn binary_snapshots_have_metadata_but_no_text_coordinates() {
    use crate::{
        context::Execution,
        runtime::editor_bindings::{Diagnostic, Location, Position, Range},
        Severity,
    };

    let mut snapshot = context("");
    snapshot.document.as_mut().unwrap().binary = true;
    let mut command = Execution::new(snapshot, Callback::Command);
    assert!(command.document_metadata().is_some());
    assert!(!command.has_selection());
    assert!(command.position_at(0).is_err());
    assert!(command.offset_at(Position { line: 0, column: 0 }).is_err());
    assert!(command.syntax_path(0).is_err());
    assert!(command.nodes("name", Range { start: 0, end: 0 }).is_err());
    let finding = Diagnostic {
        location: Location::Document(Range { start: 0, end: 0 }),
        severity: Severity::Warning,
        message: "no text here".into(),
    };
    assert!(command.set_diagnostics(None, vec![finding]).is_err());
    assert!(command.finish().document.is_none());
}

#[test]
fn snapshot_reads_are_bounded_and_use_character_offsets() -> anyhow::Result<()> {
    use crate::{
        context::Execution,
        runtime::editor_bindings::{Position, Range},
    };
    let mut snapshot = context("aé\r\n猫猫\n");
    snapshot.document.as_mut().unwrap().selection = Some(Selection::point(4));
    let execution = Execution::new(snapshot, Callback::Command);
    let full = execution.document_range()?;
    assert_eq!((full.start, full.end), (0, 7));
    assert_eq!(execution.line_count()?, 3);
    for (line, expected) in [(0, (0, 2)), (1, (4, 6)), (2, (7, 7))] {
        let span = execution.line_range(line)?;
        assert_eq!((span.start, span.end), expected);
        assert_eq!(execution.text(span)?, execution.line(line)?);
    }
    assert!(execution.line_range(3).is_err());
    assert_eq!(execution.line(0)?, "aé");
    assert_eq!(execution.line(2)?, "");
    assert_eq!(execution.text(Range { start: 1, end: 5 })?, "é\r\n猫");
    assert_eq!(execution.word_at_cursor()?, "猫猫");
    for i in 0..=7 {
        assert_eq!(execution.offset_at(execution.position_at(i)?)?, i);
    }
    assert!(execution
        .offset_at(Position { line: 0, column: 4 })
        .is_err());
    assert!(execution.line(3).is_err());
    assert!(execution.text(Range { start: 2, end: 1 }).is_err());
    let large = Execution::new(
        context(&"a".repeat(super::MAX_TEXT_BYTES + 1)),
        Callback::Command,
    );
    assert!(large.line(0).is_err());
    let end = (super::MAX_TEXT_BYTES + 1) as u32;
    assert_eq!(large.document_range()?.end, end);
    assert_eq!(large.line_range(0)?.end, end);
    assert_eq!(large.text(Range { start: 0, end: 3 })?, "aaa");
    Ok(())
}

#[test]
fn command_rules_apply_before_acquiring_a_worker() -> anyhow::Result<()> {
    use crate::{Argument, ArgumentCompletion, CommandOptions};
    use std::sync::Arc;
    let temp = tempfile::tempdir()?;
    stage(temp.path(), "example")?;
    let mut plugins = load(temp.path())?;
    fn spec(plugins: &mut Plugins) -> &mut crate::Command {
        Arc::make_mut(
            Arc::make_mut(&mut plugins.commands)
                .get_mut("example.wrap")
                .unwrap(),
        )
    }
    let command = spec(&mut plugins);
    command.required.clear();
    command.optional.clear();
    command.variadic = false;
    command.flags = vec![("limit".into(), true)];
    let flags = |s: &str| CommandOptions {
        flags: vec![s
            .split_once('=')
            .map_or((s.into(), None), |(n, v)| (n.into(), Some(v.into())))],
        ..CommandOptions::EMPTY
    };
    assert!(plugins.prepare("example.wrap", vec!["a".into()]).is_err());
    for flag in ["limit", "limit=", "other=2"] {
        assert!(plugins
            .prepare_command("example.wrap", vec![], flags(flag))
            .is_err());
    }
    plugins.prepare_command("example.wrap", vec![], flags("limit=2"))?;
    let command = spec(&mut plugins);
    command.required.push(Argument {
        name: "count".into(),
        integer: true,
        prompt: None,
        completion: ArgumentCompletion::Choices(vec!["2".into(), "3".into()]),
    });
    for invalid in ["x", "4"] {
        assert!(plugins
            .prepare("example.wrap", vec![invalid.into()])
            .is_err());
    }
    plugins.prepare("example.wrap", vec!["2".into()])?;
    Ok(())
}

#[test]
fn document_hooks_distinguish_an_empty_cursor_from_no_selection() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    stage(root.path(), "events")?;
    fs::write(
        root.path().join("events/plugin.wasm"),
        include_bytes!("../tests/fixtures/interactions.wasm"),
    )?;
    let plugins = load(root.path())?;
    for (selection, expected) in [(None, None), (Some(Selection::point(3)), Some("1:1"))] {
        let mut ctx = context("a\n界b");
        ctx.document.as_mut().unwrap().selection = selection;
        let hook = plugins.prepare_hook("events.observe", crate::PluginEvent::Idle)?;
        let output = plugins.finish(hook.run(ctx)).unwrap()?;
        assert_eq!(output.statusline.as_deref(), expected);
    }
    Ok(())
}

#[test]
fn streaming_plugin_job_reports_progress_and_exit_status() -> anyhow::Result<()> {
    use crate::{JobEvent, JobHost};
    let root = tempfile::tempdir()?;
    stage(root.path(), "jobs")?;
    fs::write(
        root.path().join("jobs/plugin.wasm"),
        include_bytes!("../tests/fixtures/interactions.wasm"),
    )?;
    let plugins = load(root.path())?;
    let mut ctx = context("test");
    ctx.workspace_trusted = true;
    let (progress, messages) = std::sync::mpsc::channel();
    ctx.jobs = Some(JobHost {
        progress: Box::new(move |message| progress.send(message).unwrap()),
        start: Box::new(|program, args| {
            assert_eq!(program, "go");
            assert_eq!(args, ["test", "./..."]);
            let mut chunks = [
                JobEvent::Stdout(b"test".to_vec()),
                JobEvent::Stderr(b"skip".to_vec()),
                JobEvent::Exited(Some(0)),
            ]
            .into_iter();
            Ok(Box::new(move || Ok(chunks.next().unwrap())))
        }),
    });
    let completed = plugins.prepare("jobs.test", vec![])?.run(ctx);
    let output = plugins.finish(completed).unwrap()?;
    assert_eq!(messages.try_recv()?, "Testing");
    assert_eq!(output.status.as_deref(), Some("Exit Some(0): 4 bytes"));
    Ok(())
}

#[test]
fn document_providers_must_return_the_registered_kind() {
    use crate::{context::Execution, runtime::Contribution, ProviderKind};

    let query = Execution::new(context("abc"), Callback::Query);
    for (kind, result) in [
        (ProviderKind::Symbols, Contribution::Symbols(vec![])),
        (ProviderKind::Highlights, Contribution::Highlights(vec![])),
        (ProviderKind::CodeActions, Contribution::CodeActions(vec![])),
    ] {
        assert!(query.validate_provider(kind, result).is_ok());
        assert!(query
            .validate_provider(kind, Contribution::Links(vec![]))
            .is_err());
    }
}

#[test]
fn completions_reject_unsafe_text_and_oversized_responses() {
    use crate::{context::Execution, runtime::Contribution, CompletionItem, ProviderKind};
    let execution = Execution::new(context("abc"), Callback::Query);
    let valid = |items| {
        execution
            .validate_provider(ProviderKind::Completions, Contribution::Completions(items))
            .is_ok()
    };
    let item = CompletionItem {
        label: "planet".into(),
        insert_text: None,
        kind: None,
        documentation: Some("first\nsecond".into()),
    };
    assert!(valid(vec![item.clone()]));
    assert!(!valid(vec![item.clone(); 257]));
    assert!(!valid(vec![CompletionItem {
        insert_text: Some("a\nb".into()),
        ..item.clone()
    }]));
    assert!(!valid(vec![CompletionItem {
        label: "\x1b[0m".into(),
        ..item.clone()
    }]));
    assert!(!valid(vec![CompletionItem {
        documentation: Some("x".repeat(crate::MAX_TEXT_BYTES)),
        ..item
    }]));
}

#[test]
fn language_providers_run_independently_and_expire_on_reload() -> anyhow::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(async {
            use crate::{ProviderKind, ProviderOutput};
            let root = tempfile::tempdir()?;
            stage(root.path(), "lang")?;
            fs::write(
                root.path().join("lang/plugin.wasm"),
                include_bytes!("../tests/fixtures/interactions.wasm"),
            )?;
            let mut plugins = load(root.path())?;
            let request = |kind, at| {
                let name = plugins
                    .providers()
                    .iter()
                    .find(|(_, p)| p.kind == kind)
                    .unwrap()
                    .0;
                plugins
                    .request_provider(name, context("a界b"), at)
                    .unwrap()
            };
            let formatter = request(ProviderKind::Formatter, None);
            let mut input = context("Mixed Case");
            input.settings = Some(r#"{"lowercase":true}"#.into());
            let configured = plugins.request_provider(&formatter.name, input, None).unwrap();
            assert!(matches!(configured.run().await?, ProviderOutput::Formatted(text) if text == "mixed case"));

            let suggestions = request(ProviderKind::Completions, Some(2));
            assert!(matches!(suggestions.run().await?, ProviderOutput::Completions(items)
                if items[0].label == "planet" && items[0].documentation.as_deref() == Some("Character 2")));
            let hover = request(ProviderKind::Hover, Some(2));
            let links = request(ProviderKind::Links, None);
            let lenses = request(ProviderKind::CodeLenses, None);
            let stale = request(ProviderKind::Hover, Some(2));
            assert!(
                matches!(hover.run().await?, ProviderOutput::Hover(Some(text)) if text == "example 2")
            );
            assert!(
                matches!(links.run().await?, ProviderOutput::Document(crate::DocumentFeatures::Links(rows)) if rows.is_empty())
            );
            let name = lenses.name.clone();
            assert!(matches!(lenses.run().await?, ProviderOutput::Document(crate::DocumentFeatures::Lenses(rows)) if rows[0].command == "lang.ask"));
            std::sync::Arc::make_mut(&mut plugins.commands).remove("lang.ask");
            let missing = plugins.request_provider(&name, context("abc"), None).unwrap();
            assert!(missing.run().await.is_err());
            plugins.replace_package(plugins.package_loader()?.installed(root.path(), "lang")?);
            assert!(stale.run().await.is_err());
            Ok(())
        })
}

#[test]
fn queries_stay_read_only_even_with_a_selection() {
    let mut query = super::context::Execution::new(context("abc"), Callback::Query);
    assert!(query.check_write().is_err());
    assert!(query.set_decorations(0, vec![]).is_err());
    assert!(query.set_diagnostics(None, vec![]).is_err());
    assert!(query.message("status".into()).is_err());
    assert!(query.replace_selections(vec!["def".into()]).is_err());
    assert!(query
        .run_process(
            "test".into(),
            vec![],
            crate::ProcessOptions {
                directory: crate::WorkingDirectory::Current,
                stdin: None,
                stdout: crate::OutputMode::Discard,
                stderr: crate::OutputMode::Discard,
            }
        )
        .is_err());
}

#[test]
fn inline_decorations_require_whole_graphemes_on_one_line() -> anyhow::Result<()> {
    use crate::{context::Execution, Decoration, DecorationKind as Kind, TextRange};
    let mut command = Execution::new(context("e\u{301}x\r\ny"), Callback::Command);
    let item = |kind, start, end, text: &str| Decoration {
        kind,
        span: TextRange { start, end },
        text: text.into(),
        scope: String::new(),
    };
    command.set_decorations(
        0,
        vec![
            item(Kind::Conceal, 0, 2, ""),
            item(Kind::Replace, 2, 3, "☑"),
        ],
    )?;
    for bad in [
        item(Kind::Conceal, 0, 1, ""),
        item(Kind::Conceal, 2, 2, ""),
        item(Kind::Conceal, 2, 5, ""),
        item(Kind::Conceal, 2, 3, "x"),
        item(Kind::Replace, 0, 2, ""),
        item(Kind::Replace, 0, 2, "x\u{2028}"),
    ] {
        assert!(command.set_decorations(0, vec![bad]).is_err());
    }
    assert_eq!(command.finish().decorations[&0].len(), 2);
    Ok(())
}
