//! Terminal commands for reloading installed packages and trying local builds.

use std::path::{Path, PathBuf};

use plugins::Plugins;
use view::Editor;

pub(super) mod picker;

/// The user configuration directory is the source of installed packages.
pub(crate) fn plugin_dir() -> PathBuf {
    loader::config_dir().join("plugins")
}

/// Replace one validated package or rediscover the full catalog. A failed
/// reload keeps the current packages available.
pub(super) fn reload(
    cx: &mut crate::compositor::Context,
    args: command_line::Args,
) -> anyhow::Result<()> {
    let loader = cx.editor.plugin_package_loader()?;
    if let Some(id) = args.first() {
        let id = id.to_string();
        let directory = plugin_dir();
        cx.jobs.callback(async move {
            let result =
                tokio::task::spawn_blocking(move || loader.installed(&directory, &id)).await?;
            Ok(crate::job::Callback::editor(move |editor| {
                finish_package(editor, result)
            }))
        });
        return Ok(());
    }
    let (plugins, errors) =
        Plugins::discover(&plugin_dir()).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    if let Some(error) = errors.into_iter().next() {
        anyhow::bail!("{error:#}");
    }
    let count = plugins.commands().len();
    cx.editor.set_plugins(plugins);
    cx.editor
        .set_status(format!("Reloaded {count} WASM plugin commands"));
    Ok(())
}

/// Build and validate a trusted source package before loading it for this session.
pub(super) fn develop(
    cx: &mut crate::compositor::Context,
    args: command_line::Args,
) -> anyhow::Result<()> {
    let source = stdx::path::expand_tilde(Path::new(&args[0]));
    let build = cx.editor.prepare_plugin_development(&source, args.get(1))?;
    let activity = cx.editor.start_activity("Building plugin", None);
    cx.jobs.callback(async move {
        let result = build.run().await;
        Ok(crate::job::Callback::editor(move |editor| {
            let _activity = activity;
            finish_package(editor, result);
        }))
    });
    Ok(())
}

fn finish_package(editor: &mut Editor, result: anyhow::Result<plugins::PreparedPackage>) {
    match result {
        Ok(package) => {
            editor.set_status(format!("Loaded WASM plugin {}", package.id()));
            editor.set_plugin_package(package);
        }
        Err(error) => {
            log::warn!("WASM plugin: {error:#}");
            editor.set_error(|| format!("WASM plugin: {error:#}"));
        }
    }
}
