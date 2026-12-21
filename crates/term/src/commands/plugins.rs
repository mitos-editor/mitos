//! Terminal commands for running, reloading and developing plugins.

use std::path::{Path, PathBuf};

use view::Editor;

pub(super) mod picker;

/// The user configuration directory is the source of installed packages.
pub(crate) fn plugin_dir() -> PathBuf {
    loader::config_dir().join("plugins")
}

/// A submitted command for a reloading plugin waits for its new registrations.
pub(crate) struct Reload {
    id: Option<String>,
    pub(super) resume: Option<super::command_line::Continuation>,
}

impl Reload {
    pub(super) fn affects(&self, name: &str) -> bool {
        self.id
            .as_deref()
            .is_none_or(|id| plugins::belongs_to_package(name, id))
    }
}

/// Keep the current packages available if any replacement fails to load.
pub(super) fn reload(
    cx: &mut crate::compositor::Context,
    args: command_line::Args,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        cx.jobs.plugin_reload.is_none(),
        "a plugin is already being loaded"
    );
    let loader = cx.editor.plugin_package_loader()?;
    let directory = plugin_dir();
    let id = args.first().map(ToString::to_string);
    cx.jobs.plugin_reload = Some(Reload {
        id: id.clone(),
        resume: None,
    });
    cx.jobs.callback(async move {
        let result = tokio::task::spawn_blocking(move || match id {
            Some(id) => loader.installed(&directory, &id).map(Replacement::One),
            None => loader.all(&directory).map(Replacement::All),
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|result| result);
        Ok(crate::job::Callback::ui(move |compositor, cx| {
            let reload = cx.jobs.plugin_reload.take();
            match result {
                Ok(replacement) => {
                    replacement.apply(cx.editor);
                    if let Some(resume) = reload.and_then(|reload| reload.resume) {
                        resume(compositor, cx);
                    }
                }
                Err(error) => report_error(cx.editor, error),
            }
        }))
    });
    Ok(())
}

enum Replacement {
    One(plugins::PreparedPackage),
    All(plugins::PreparedPlugins),
}

impl Replacement {
    fn apply(self, editor: &mut Editor) {
        match self {
            Self::One(package) => {
                editor.set_status(format!("Loaded WASM plugin {}", package.id()));
                editor.set_plugin_package(package);
            }
            Self::All(plugins) => {
                editor.set_plugins(plugins);
                let count = editor.plugin_commands().len();
                editor.set_status(format!("Reloaded {count} WASM plugin commands"));
            }
        }
    }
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
        let result = build.await;
        Ok(crate::job::Callback::editor(move |editor| {
            let _activity = activity;
            match result {
                Ok(package) => Replacement::One(package).apply(editor),
                Err(error) => report_error(editor, error),
            }
        }))
    });
    Ok(())
}

fn report_error(editor: &mut Editor, error: anyhow::Error) {
    log::warn!("WASM plugin: {error:#}");
    editor.set_error(|| format!("WASM plugin: {error:#}"));
}

/// Continue the command sequence after the editor accepts the worker result.
pub(super) fn execute(
    cx: &mut crate::compositor::Context,
    name: String,
    args: command_line::Args,
    options: plugins::CommandOptions,
    complete: super::command_line::Continuation,
) -> anyhow::Result<()> {
    let args = args.into_iter().map(std::borrow::Cow::into_owned).collect();
    let invocation = cx
        .editor
        .prepare_plugin_command_with(name.clone(), args, options)
        .map_err(|error| anyhow::anyhow!("'{name}': {error:#}"))?;
    let document = view::current_ref!(cx.editor).1.id();
    let activity = cx.editor.start_activity("Plugin command", Some(document));
    cx.jobs.callback(async move {
        let finished = invocation.run().await;
        Ok(crate::job::Callback::ui(move |compositor, cx| {
            let _activity = activity;
            match cx.editor.finish_plugin_command(finished) {
                Ok(Some(outcome)) => {
                    if let Some(picker) = outcome.picker {
                        picker::open(compositor, cx, picker);
                    }
                    complete(compositor, cx);
                }
                Ok(None) => (),
                Err(error) => cx.editor.set_error(|| format!("'{name}': {error:#}")),
            }
        }))
    });
    Ok(())
}
