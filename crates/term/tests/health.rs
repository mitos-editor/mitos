use std::{fs, process::Command};

#[test]
fn language_health_warns_once_and_falls_back_to_builtins() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let languages = root.path().join("languages.toml");
    let health = |category: &str| {
        Command::new(env!("CARGO_BIN_EXE_ms"))
            .args(["--health", category])
            .current_dir(root.path())
            .env("MITOS_CONFIG_DIR", root.path())
            // Keep the capability probe independent of installed language servers.
            .env("PATH", root.path())
            .output()
    };
    fs::write(&languages, "use-grammars = { except = ['rust'] }")?;
    let selected = health("languages")?;
    let all = health("all-languages")?;
    let rust = health("rust")?;
    for result in [&selected, &all, &rust] {
        assert!(result.status.success(), "{result:?}");
        assert!(result.stderr.is_empty(), "{:?}", result.stderr);
    }
    assert!(!String::from_utf8_lossy(&selected.stdout)
        .lines()
        .any(|row| row.starts_with("rust ")));
    assert!(String::from_utf8_lossy(&all.stdout)
        .lines()
        .any(|row| row.starts_with("rust ")));
    assert!(String::from_utf8_lossy(&rust.stdout).contains("Language: rust"));

    fs::write(languages, "[[language]")?;
    // Invalid TOML also prevents reading the grammar filter.
    for (category, expected) in [
        ("languages", &all),
        ("all-languages", &all),
        ("rust", &rust),
    ] {
        let result = health(category)?;
        assert_eq!(result.status, expected.status);
        assert!(
            result.stdout == expected.stdout,
            "unexpected fallback for {category}"
        );
        let stderr = String::from_utf8(result.stderr)?;
        for warning in [
            "Error parsing user language config",
            "Using default language config",
        ] {
            assert_eq!(stderr.matches(warning).count(), 1, "{stderr}");
        }
    }
    Ok(())
}

#[test]
fn language_health_respects_workspace_trust() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let project = root.path().join("workspace");
    let config = root.path().join("config/mitos");
    fs::create_dir_all(project.join(".mitos"))?;
    fs::create_dir_all(&config)?;
    fs::write(
        project.join(".mitos/languages.toml"),
        "[[language]]\nname = 'health-trust-test'\nscope = 'source.test'\nfile-types = ['health-test']\n",
    )?;
    for (level, visible) in [("none", false), ("insecure", true)] {
        fs::write(
            config.join("config.toml"),
            format!("[editor.workspace-trust]\nlevel = '{level}'\n"),
        )?;
        for category in ["health-trust-test", "all-languages"] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_ms"));
            command
                .args(["--config", config.join("config.toml").to_str().unwrap()])
                .args(["--health", category])
                .current_dir(&project)
                .env_remove("MITOS_CONFIG_DIR")
                .env("XDG_CONFIG_HOME", root.path().join("config"))
                .env("XDG_DATA_HOME", root.path().join("data"))
                .env("XDG_CACHE_HOME", root.path().join("cache"))
                .env("XDG_STATE_HOME", root.path().join("state"))
                .env("APPDATA", root.path().join("config"))
                .env("LOCALAPPDATA", root.path().join("cache"));
            let output = command.output()?;
            assert!(output.status.success(), "{output:?}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr)
                    .contains("was skipped because the workspace is not trusted"),
                !visible
            );
            let stdout = String::from_utf8(output.stdout)?;
            assert!(!stdout.contains("was skipped because the workspace is not trusted"));
            if !visible {
                let (reader, writer) = std::io::pipe()?;
                drop(reader);
                let output = command.stdout(writer).output()?;
                assert!(output.status.success(), "closed pipe: {output:?}");
                assert!(!String::from_utf8_lossy(&output.stderr).contains("panicked"));
            }
            if category == "health-trust-test" {
                assert_eq!(
                    stdout.contains("Language 'health-trust-test' not found"),
                    !visible,
                    "{stdout}"
                );
            } else {
                assert!(
                    stdout.lines().next().unwrap().starts_with("Lang"),
                    "{stdout}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn language_health_includes_installed_plugin_defaults_and_queries() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let config = root.path().join("config/mitos");
    let package = config.join("plugins/demo");
    fs::create_dir_all(package.join("queries/contributed-json"))?;
    fs::write(config.join("config.toml"), "")?;
    fs::write(
        package.join("plugin.toml"),
        "manifest-version = 1\n[contributes]\nlanguages = true",
    )?;
    fs::write(
        package.join("languages.toml"),
        r#"
[[language]]
name = "contributed-json"
scope = "source.contributed-json"
file-types = ["contribjson"]
grammar = "json"
"#,
    )?;
    fs::write(
        package.join("queries/contributed-json/highlights.scm"),
        "; inherits: json\n",
    )?;
    for category in ["contributed-json", "all-languages"] {
        let output = Command::new(env!("CARGO_BIN_EXE_ms"))
            .arg("--config")
            .arg(config.join("config.toml"))
            .args(["--health", category])
            .current_dir(root.path())
            .env_remove("MITOS_CONFIG_DIR")
            .env("XDG_CONFIG_HOME", root.path().join("config"))
            .env("APPDATA", root.path().join("config"))
            .env("LOCALAPPDATA", root.path().join("cache"))
            .output()?;
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout)?;
        if category == "contributed-json" {
            assert!(stdout.contains("Language: contributed-json"), "{stdout}");
            assert!(stdout.contains("queries found"), "{stdout}");
        } else {
            assert!(stdout.contains("contributed-json"), "{stdout}");
        }
    }
    Ok(())
}
