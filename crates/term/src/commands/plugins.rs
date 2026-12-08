//! User plugin discovery and its explicit reload command.

use std::path::PathBuf;

use plugins::Plugins;

pub(crate) fn plugin_dir() -> PathBuf {
    loader::config_dir().join("plugins")
}

pub(super) fn reload(
    cx: &mut crate::compositor::Context,
    _: command_line::Args,
) -> anyhow::Result<()> {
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
