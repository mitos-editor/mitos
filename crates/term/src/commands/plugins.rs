//! User plugin discovery and its explicit reload command.

use std::path::PathBuf;

use plugins::Plugins;
use view::Editor;

fn plugin_dir() -> PathBuf {
    loader::config_dir().join("plugins")
}

pub(crate) fn load_user_plugins(editor: &mut Editor) {
    match Plugins::discover(&plugin_dir()) {
        Ok((plugins, errors)) => {
            editor.set_plugins(plugins);
            if let Some(error) = errors.first() {
                editor.set_error(|| format!("WASM plugins: {error:#}"));
            }
            for error in errors {
                log::warn!("WASM plugins: {error:#}");
            }
        }
        Err(error) => editor.set_error(|| format!("WASM plugins: {error:#}")),
    }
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
