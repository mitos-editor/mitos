//! Manage installed plugins without starting the editor.

use std::{io::Read, path::Path, time::Duration};

use anyhow::{ensure, Context as _, Result};
use plugins::Release;
use reqwest::blocking::{Client, Response};
use serde::Deserialize;
use term::args::PluginOperation;

pub(super) fn run(operation: PluginOperation) -> Result<()> {
    let root = &loader::config_dir().join("plugins");
    match operation {
        PluginOperation::Package { directory, output } => {
            plugins::build_archive(&directory, &output)?;
            println!("{}", output.display());
        }
        PluginOperation::Install { source } => {
            // A local file wins even if its path looks like a GitHub shorthand.
            let id = if let Some((repo, id)) = source.to_str().and_then(github_release)
                && !source.try_exists()?
            {
                download(root, repo, id)?
            } else {
                plugins::install_archive(&source, root)?
            };
            println!("Installed plugin {id}");
        }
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
                for (name, command) in plugins.commands().iter() {
                    println!(":{name}\t{}", command.description.escape_default());
                }
                for name in plugins.hooks().keys() {
                    println!("Hook {name}");
                }
            } else {
                println!("Assets only");
            }
        }
        PluginOperation::Update(id) => {
            let release = plugins::installed_release(root, &id)?.with_context(||
                format!("no recorded source for '{id}'; use --install-plugin with a repository or archive"))?;
            let repo = &release.repository;
            ensure!(
                github_release(repo) == Some((repo, &id)),
                "invalid source for '{id}'"
            );
            download(root, repo, &id)?;
            println!("Updated plugin {id}");
        }
        PluginOperation::Uninstall(id) => {
            plugins::uninstall(root, &id)?;
            println!("Uninstalled plugin {id}");
        }
    }
    Ok(())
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

fn download(root: &Path, repo: &str, id: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Latest {
        tag_name: String,
    }

    let client = Client::builder()
        .https_only(true)
        .user_agent("mitos")
        .timeout(Duration::from_secs(60))
        .build()?;
    let latest = format!("https://api.github.com/repos/{repo}/releases/latest");
    let response = get(&client, &latest)
        .with_context(|| format!("could not find the latest release of {repo}"))?;
    let Latest { tag_name: tag } = serde_json::from_reader(response.take(1024 * 1024))?;
    ensure!(
        !matches!(tag.as_str(), "" | "." | "..") && tag.len() <= 256,
        "invalid release tag"
    );
    let mut url = reqwest::Url::parse(&format!("https://github.com/{repo}/releases/download"))?;
    url.path_segments_mut()
        .unwrap()
        .push(&tag)
        .push(&format!("{id}.tar.gz"));
    let response = get(&client, url.as_str()).with_context(|| {
        format!("could not download {id}.tar.gz from the latest release of {repo}")
    })?;
    plugins::install_release(
        response,
        root,
        id,
        Release {
            repository: repo.to_owned(),
            tag,
        },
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
