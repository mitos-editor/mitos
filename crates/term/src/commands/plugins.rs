//! Terminal commands for running, reloading and developing plugins.

use std::path::{Path, PathBuf};

use view::Editor;

pub(super) mod picker;

mod installed;
pub(super) use installed::browse;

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
    reload_installed(cx, args.first().map(ToString::to_string))
}

fn reload_installed(cx: &mut crate::compositor::Context, id: Option<String>) -> anyhow::Result<()> {
    anyhow::ensure!(
        cx.jobs.plugin_reload.is_none(),
        "a plugin is already being loaded"
    );
    let loader = cx.editor.plugin_package_loader()?;
    let directory = plugin_dir();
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
                Err(error) => cx.editor.report_plugin_load_error(error),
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
                Err(error) => editor.report_plugin_load_error(error),
            }
        }))
    });
    Ok(())
}

/// Run a registered command chosen from a menu.
pub(super) fn invoke(
    compositor: &mut crate::compositor::Compositor,
    cx: &mut crate::compositor::Context,
    name: String,
) {
    match execute(
        cx,
        name,
        command_line::Args::empty(),
        plugins::CommandOptions::EMPTY,
        Box::new(|_, _| {}),
    ) {
        Ok(Some(callback)) => callback(compositor, cx),
        Ok(None) => (),
        Err(error) => cx.editor.set_error(|| error.to_string()),
    }
}

/// Continue the command sequence after the editor accepts the worker result.
pub(super) fn execute(
    cx: &mut crate::compositor::Context,
    name: String,
    args: command_line::Args,
    options: plugins::CommandOptions,
    complete: super::command_line::Continuation,
) -> anyhow::Result<Option<crate::compositor::Callback>> {
    let args: Vec<_> = args.into_iter().map(std::borrow::Cow::into_owned).collect();
    dispatch(cx, name, args, options, complete, None)
}

fn dispatch(
    cx: &mut crate::compositor::Context,
    name: String,
    args: Vec<String>,
    options: plugins::CommandOptions,
    complete: super::command_line::Continuation,
    request: Option<plugins::PromptRequest>,
) -> anyhow::Result<Option<crate::compositor::Callback>> {
    let command = cx
        .editor
        .plugin_commands()
        .get(&name)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("unknown command '{name}'"))?;
    anyhow::ensure!(
        cx.editor.plugin_command_available(&command),
        "'{name}' is unavailable here"
    );
    let prompt = request
        .as_ref()
        .map(|r| {
            let (label, confirm) = r.current();
            (label.to_owned(), confirm)
        })
        .or_else(|| {
            let confirm = command.rules.confirm;
            let label = command.rules.prompt.as_ref()?;
            (confirm || args.len() == command.required.len()).then(|| (label.clone(), confirm))
        });
    if let Some((label, confirm)) = prompt {
        use crate::ui::{completers, Prompt, PromptEvent};
        // A prompt waits for input. It must not keep command expansion busy.
        let mut controller = event::TaskController::new();
        let target =
            view::features::request::CommandTarget::capture(cx.editor, controller.restart());
        let history = (!confirm && !matches!(request, Some(plugins::PromptRequest::Form { .. })))
            .then_some('@');
        let mut pending = Some((controller, name, args, options, complete, request));
        let suffix = if confirm { " [y/N] " } else { ": " };
        let prompt = Prompt::new_with_callback(
            format!("{label}{suffix}").into(),
            history,
            completers::none,
            move |cx, answer, event| {
                if event != PromptEvent::Validate
                    || (confirm
                        && !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
                {
                    return None;
                }
                let (_controller, name, mut args, options, complete, request) = pending.take()?;
                let command = command.clone();
                if !target.is_current(cx.editor)
                    || !cx
                        .editor
                        .plugin_commands()
                        .get(&name)
                        .is_some_and(|live| std::sync::Arc::ptr_eq(live, &command))
                {
                    return None;
                }
                let answer = answer.to_owned();
                Some(Box::new(move |compositor, cx| {
                    use std::ops::ControlFlow;
                    let response = match request.map(|r| r.submit(&answer)).transpose() {
                        Ok(Some(ControlFlow::Continue(next))) => {
                            match dispatch(cx, name, args, options, complete, Some(next)) {
                                Ok(Some(callback)) => callback(compositor, cx),
                                Ok(None) => (),
                                Err(error) => cx.editor.set_error(|| error.to_string()),
                            }
                            return;
                        }
                        Ok(Some(ControlFlow::Break(response))) => Some(response),
                        Ok(None) => {
                            if !confirm {
                                args.push(answer);
                            }
                            None
                        }
                        Err(error) => {
                            cx.editor.set_error(|| error.to_string());
                            return;
                        }
                    };
                    if let Err(error) = run(cx, name, args, options, complete, response) {
                        cx.editor.set_error(|| error.to_string());
                    }
                }))
            },
        );
        return Ok(Some(Box::new(move |compositor, _| {
            compositor.push(Box::new(prompt))
        })));
    }
    run(cx, name, args, options, complete, None)?;
    Ok(None)
}

fn run(
    cx: &mut crate::compositor::Context,
    name: String,
    args: Vec<String>,
    options: plugins::CommandOptions,
    complete: super::command_line::Continuation,
    response: Option<(u32, String)>,
) -> anyhow::Result<()> {
    let invocation = match response {
        Some((handler, value)) => cx
            .editor
            .prepare_plugin_response(name.clone(), handler, value),
        None => cx
            .editor
            .prepare_plugin_command_with(name.clone(), args, options),
    }
    .map_err(|error| anyhow::anyhow!("'{name}': {error:#}"))?;
    let document = view::current_ref!(cx.editor).1.id();
    let activity = cx
        .editor
        .start_cancellable_activity("Plugin command", Some(document));
    cx.jobs.callback(async move {
        let finished = activity.run(invocation.run()).await;
        Ok(crate::job::Callback::ui(move |compositor, cx| {
            if activity.is_canceled() {
                return;
            }
            let Some(finished) = finished else {
                return;
            };
            match cx.editor.finish_plugin_command(finished) {
                Ok(Some(outcome)) => {
                    if let Some(request) = outcome.prompt {
                        match dispatch(
                            cx,
                            name,
                            Vec::new(),
                            plugins::CommandOptions::EMPTY,
                            complete,
                            Some(request),
                        ) {
                            Ok(Some(callback)) => callback(compositor, cx),
                            Ok(None) => (),
                            Err(error) => cx.editor.set_error(|| error.to_string()),
                        }
                        return;
                    }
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
