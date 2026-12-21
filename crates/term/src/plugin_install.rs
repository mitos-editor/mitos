//! Resolve a GitHub shorthand only when there is no local archive at that path.

use std::{path::Path, time::Duration};

use anyhow::{Context as _, Result};

pub(super) fn install(source: &Path, root: &Path) -> Result<String> {
    let Some((repo, id)) = source.to_str().and_then(github_release) else {
        return plugins::install_archive(source, root);
    };
    if source.try_exists()? {
        return plugins::install_archive(source, root);
    }

    let url = format!("https://github.com/{repo}/releases/latest/download/{id}.tar.gz");
    let response = reqwest::blocking::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(60))
        .build()?
        .get(&url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(reqwest::Error::without_url)
        .with_context(|| {
            format!("could not download {id}.tar.gz from the latest release of {repo}")
        })?;
    plugins::install_release(response, root, id)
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
