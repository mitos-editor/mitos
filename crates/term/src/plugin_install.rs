//! Manage installed plugins without starting the editor.

use std::{io::Read, path::Path, time::Duration};

use anyhow::{ensure, Context as _, Result};
use plugins::{InstallMode, Release};
use reqwest::blocking::{Client, Response};
use serde::Deserialize;
use term::{
    args::PluginOperation,
    config::{Config, PluginSource},
};

pub(super) fn run(operation: PluginOperation) -> Result<()> {
    let root = &loader::config_dir().join("plugins");
    match operation {
        PluginOperation::Init { directory, sdk } => {
            let id = plugins::init_project(&directory, sdk.as_deref())?;
            println!(
                "Created {id} in {}. Open that directory in Mitos and run :plugin-dev .",
                directory.display()
            );
        }
        PluginOperation::Package { directory, output } => {
            plugins::build_archive(&directory, &output)?;
            println!("{}", output.display());
        }
        PluginOperation::Install { source } => {
            // A local file wins even if its path looks like a GitHub shorthand.
            let id = if let Some((repo, id)) = source.to_str().and_then(github_release)
                && !source.try_exists()?
            {
                download(root, repo, id, None, InstallMode::Replace)?
            } else {
                plugins::install_archive(&source, root)?
            };
            println!("Installed plugin {id}");
        }
        PluginOperation::Sync => sync(root, None)?,
        PluginOperation::List => {
            for id in plugins::installed_names(root)? {
                match describe(root, &id) {
                    Ok(description) => println!("{description}"),
                    Err(error) => println!("{id}\t{error:#}"),
                }
            }
        }
        PluginOperation::Inspect(id) => {
            println!("{}", describe(root, &id)?);
            let mut plugins = plugins::Plugins::default();
            if let Some(package) = plugins.package_loader()?.inspect(root, &id)? {
                plugins.replace_package(package);
                for provider in plugins.providers().values() {
                    println!("{provider}");
                }
                for (name, command) in plugins.commands().iter() {
                    println!(
                        ":{name}\t{}",
                        command.description.replace(char::is_control, " ")
                    );
                }
                for name in plugins.hooks().keys() {
                    println!("Hook {name}");
                }
            } else {
                println!("Assets only");
            }
        }
        PluginOperation::Update(id) => sync(root, Some(&id))?,
        PluginOperation::Uninstall(id) => {
            plugins::uninstall(root, &id)?;
            println!("Uninstalled plugin {id}");
        }
    }
    Ok(())
}

fn sync(root: &Path, update: Option<&str>) -> Result<()> {
    let path = loader::config_file();
    let config = match std::fs::read_to_string(&path) {
        Ok(config) => config,
        // Plugins installed from the command line can be updated without a user config.
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && update.is_some()
                && path == loader::config_dir().join("config.toml") =>
        {
            String::new()
        }
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    let pending = plan(root, &config, update)?;
    if pending.is_empty() {
        match update {
            Some(id) => println!("Plugin {id} is already at the configured version"),
            None => println!("All configured plugins are installed"),
        }
    }
    for Download { id, source, mode } in pending {
        let action = if mode == InstallMode::Missing {
            "Installed"
        } else {
            "Updated"
        };
        download(root, &source.repository, &id, source.version, mode)?;
        println!("{action} plugin {id}");
    }
    Ok(())
}

struct Download {
    id: String,
    source: PluginSource,
    mode: InstallMode,
}

// Check all declarations before downloading anything. A matching name alone
// is not evidence that an existing package came from a trusted source.
fn plan(root: &Path, config: &str, update: Option<&str>) -> Result<Vec<Download>> {
    let sources = Config::plugin_sources(config).map_err(|error| anyhow::anyhow!("{error}"))?;
    let ids = match update {
        Some(id) => vec![id],
        None => sources.keys().map(String::as_str).collect(),
    };
    let mut pending = Vec::new();
    for id in ids {
        let installed = plugins::installed_release(root, id)?;
        let source = match sources.get(id) {
            Some(source) => source.clone(),
            None => {
                let release = installed.as_ref().with_context(|| {
                    format!("no recorded source for '{id}', use --install-plugin with a repository or archive")
                })?;
                PluginSource {
                    repository: release.repository.clone(),
                    version: None,
                }
            }
        };
        let repo = &source.repository;
        ensure!(
            github_release(repo) == Some((repo, id)),
            "plugins.{id}.source must be a GitHub repository named OWNER/{id}.ms"
        );
        if let Some(tag) = &source.version {
            ensure!(
                valid_tag(tag),
                "plugins.{id}.version must be an exact GitHub release tag"
            );
        }
        let directory = root.join(id);
        let mode = if directory.try_exists()? {
            let previous = installed
                .filter(|release| {
                    release.repository.eq_ignore_ascii_case(repo)
                        && directory.join("plugin.toml").is_file()
                })
                .with_context(|| format!(
                    "'{id}' already exists with a different or unknown source. Check it with --inspect-plugin {id} before using --install-plugin {repo}"
                ))?;
            match &source.version {
                Some(tag) if tag == &previous.tag => continue,
                None if update.is_none() => continue,
                _ => InstallMode::Update(previous),
            }
        } else {
            ensure!(
                update.is_none(),
                "plugin '{id}' is not installed, run --sync-plugins first"
            );
            InstallMode::Missing
        };
        pending.push(Download {
            id: id.to_owned(),
            source,
            mode,
        });
    }
    Ok(pending)
}

fn describe(root: &Path, id: &str) -> Result<String> {
    Ok(match plugins::installed_release(root, id)? {
        Some(release) => format!(
            "{id}\t{}\t{}",
            release.tag.escape_default(),
            release.repository.escape_default()
        ),
        None => format!("{id}\tunknown source"),
    })
}

fn get(client: &Client, url: &str) -> Result<Response> {
    client
        .get(url)
        .send()
        .and_then(Response::error_for_status)
        .map_err(reqwest::Error::without_url)
        .map_err(Into::into)
}

fn valid_tag(tag: &str) -> bool {
    !matches!(tag, "" | "." | "..")
        && tag.len() <= 256
        && !tag.contains(['^', '~', '*', '?', ':', '[', '\\'])
        && !tag.contains(char::is_whitespace)
        && !tag.contains(char::is_control)
}

fn download(
    root: &Path,
    repo: &str,
    id: &str,
    version: Option<String>,
    mode: InstallMode,
) -> Result<String> {
    #[derive(Deserialize)]
    struct Latest {
        tag_name: String,
    }

    let client = Client::builder()
        .https_only(true)
        .user_agent("mitos")
        .timeout(Duration::from_secs(60))
        .build()?;
    let tag = if let Some(tag) = version {
        tag
    } else {
        let latest = format!("https://api.github.com/repos/{repo}/releases/latest");
        let response = get(&client, &latest)
            .with_context(|| format!("could not find the latest release of {repo}"))?;
        let Latest { tag_name } = serde_json::from_reader(response.take(1024 * 1024))?;
        ensure!(valid_tag(&tag_name), "invalid release tag for {repo}");
        tag_name
    };
    let mut url = reqwest::Url::parse(&format!("https://github.com/{repo}/releases/download"))?;
    url.path_segments_mut()
        .unwrap()
        .push(&tag)
        .push(&format!("{id}.tar.gz"));
    let response = get(&client, url.as_str())
        .with_context(|| format!("could not download {id}.tar.gz from {repo} release {tag}"))?;
    plugins::install_release(
        response,
        root,
        id,
        Release {
            repository: repo.to_owned(),
            tag,
        },
        mode,
    )
}

fn github_release(source: &str) -> Option<(&str, &str)> {
    let (owner, repo) = source.split_once('/')?;
    if owner.is_empty()
        || !owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return None;
    }
    let id = repo.strip_suffix(".ms")?;
    plugins::is_package_name(id).then_some((source, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GO: &str = "[plugins.go]\nsource = 'owner/go.ms'";

    #[test]
    fn sync_checks_every_source_before_downloading() -> Result<()> {
        let root = tempfile::tempdir()?;
        let sync = |config: &str| plan(root.path(), config, None);
        let pending = sync(GO)?;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, "go");
        assert_eq!(pending[0].source.repository, "owner/go.ms");
        assert_eq!(pending[0].source.version, None);
        assert_eq!(pending[0].mode, InstallMode::Missing);
        for invalid in ["other/name.ms", "../go.ms", "./go.ms", "go.tar.gz"] {
            assert!(sync(&format!("{GO}\n[plugins.z]\nsource = '{invalid}'")).is_err());
        }
        for invalid in ["", ".", "..", "v1.*", "^1", "v1 v2"] {
            assert!(sync(&format!("{GO}\nversion = '{invalid}'")).is_err());
        }
        assert!(sync(&format!("{GO}\n[editor]\nbogus = true")).is_err());
        std::fs::create_dir(root.path().join("go"))?;
        assert!(sync(GO).is_err());
        assert!(sync(&format!("{GO}\nversion = 'v1'")).is_err());
        assert!(sync("")?.is_empty());
        assert!(root.path().join("go").exists());
        Ok(())
    }

    #[test]
    fn sync_and_update_honor_exact_release_tags() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("plugins");
        let pinned = format!("{GO}\nversion = 'v2'");
        let pending = plan(&root, &pinned, None)?;
        assert_eq!(pending[0].source.version.as_deref(), Some("v2"));
        assert_eq!(pending[0].mode, InstallMode::Missing);
        assert!(plan(&root, &pinned, Some("go")).is_err());

        let package = tmp.path().join("go.ms");
        std::fs::create_dir_all(package.join("themes"))?;
        std::fs::write(
            package.join("plugin.toml"),
            "manifest-version = 1\n[contributes]\nthemes = true",
        )?;
        std::fs::write(package.join("themes/go.toml"), "inherits = 'default'")?;
        let archive = tmp.path().join("go.tar.gz");
        plugins::build_archive(&package, &archive)?;
        let installed = Release {
            repository: "owner/go.ms".into(),
            tag: "v2".into(),
        };
        plugins::install_release(
            std::fs::File::open(archive)?,
            &root,
            "go",
            installed.clone(),
            InstallMode::Missing,
        )?;

        assert!(plan(&root, GO, None)?.is_empty());
        for config in [GO, ""] {
            let pending = plan(&root, config, Some("go"))?;
            assert_eq!(pending[0].source.version, None);
            assert_eq!(pending[0].mode, InstallMode::Update(installed.clone()));
        }
        for update in [None, Some("go")] {
            assert!(plan(&root, &pinned, update)?.is_empty());
            assert!(plan(&root, &pinned.replace("owner", "other"), update).is_err());
            for tag in ["v1", "v3", "V2", "release/v2"] {
                let pending = plan(&root, &format!("{GO}\nversion = '{tag}'"), update)?;
                assert_eq!(pending[0].source.version.as_deref(), Some(tag));
                assert_eq!(pending[0].mode, InstallMode::Update(installed.clone()));
            }
        }
        Ok(())
    }

    #[test]
    fn only_bare_github_plugin_names_trigger_a_download() {
        assert_eq!(
            github_release("mitos-editor/go.ms"),
            Some(("mitos-editor/go.ms", "go"))
        );
        for path in [
            "go.ms",
            "go.tar.gz",
            "dist/go.tar.gz",
            "./go.ms",
            "../go.ms",
            "/go.ms",
            "org/sub/go.ms",
            "org/.ms",
            "org/bad.name.ms",
            "org/../go.ms",
            "org?query/go.ms",
            "https://github.com/org/go.ms",
        ] {
            assert_eq!(github_release(path), None, "{path}");
        }
    }
}
