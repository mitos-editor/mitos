//! User plugin discovery and its explicit reload command.

pub(in crate::commands) mod motion;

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

pub(in crate::commands) fn run_tool(
    cx: &mut crate::compositor::Context,
    name: String,
) -> anyhow::Result<()> {
    let task = cx.editor.prepare_plugin_tool(name.clone())?;
    let activity = cx.editor.start_activity("Plugin tool", None);
    cx.jobs.callback(async move {
        let finished = task.run().await;
        Ok(crate::job::Callback::editor(move |editor| {
            let _activity = activity;
            if let Err(error) = editor.finish_plugin_tool(finished) {
                editor.set_error(|| format!("'{name}': {error:#}"));
            }
        }))
    });
    Ok(())
}
