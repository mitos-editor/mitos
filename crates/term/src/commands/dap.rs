use super::Context;
use crate::{
    compositor::{self, Compositor},
    job::{Callback, Jobs},
    ui::{self, overlay::overlaid, Picker, Prompt, PromptEvent},
};
use dap::{self as dap, Thread};
use editor_core::SmallVec;
use language_config::{DebugConfigCompletion, DebugTemplate};
use std::path::PathBuf;
use view::{
    debugger::{BreakpointProperty, ThreadStates},
    Editor,
};

fn debugger_query<T: Send + 'static>(
    jobs: &mut Jobs,
    task: view::debugger::DebuggerTask<T>,
    callback: impl FnOnce(&mut Editor, &mut Compositor, view::debugger::DebuggerContext, T)
        + Send
        + 'static,
) {
    jobs.callback(async move {
        let update = task.run().await;
        Ok(Callback::ui(move |compositor, cx| {
            let editor = &mut *cx.editor;
            let Some(update) = update else { return };
            let context = update.context();
            match update.into_result(editor) {
                Some(Ok(result)) => callback(editor, compositor, context, result),
                Some(Err(error)) => {
                    editor.set_error(|| format!("Debugger request failed: {error}"))
                }
                None => {}
            }
        }))
    });
}

fn thread_picker(
    cx: &mut Context,
    callback_fn: impl Fn(&mut Editor, &view::debugger::DebuggerContext, &dap::Thread) + Send + 'static,
) {
    let task = match cx.editor.debugger_threads() {
        Ok(task) => task,
        Err(error) => {
            cx.editor.set_error(|| error.to_string());
            return;
        }
    };
    debugger_query(
        cx.jobs,
        task,
        move |editor, compositor, context, threads| {
            if threads.len() == 1 {
                callback_fn(editor, &context, &threads[0]);
                return;
            }
            let thread_states = editor
                .debugger()
                .get_active_session()
                .unwrap()
                .thread_states()
                .clone();
            let columns = [
                ui::PickerColumn::new("name", |item: &Thread, _| item.name.as_str().into()),
                ui::PickerColumn::new("state", |item: &Thread, states: &ThreadStates| {
                    states
                        .get(&item.id)
                        .map(view::debugger::ThreadState::as_str)
                        .unwrap_or("unknown")
                        .into()
                }),
            ];
            let preview_context = context.clone();
            let picker = Picker::new(
                editor.redraw().clone(),
                columns,
                0,
                threads,
                thread_states,
                move |cx, thread, _action| {
                    if context.is_current(cx.editor) {
                        callback_fn(cx.editor, &context, thread);
                    }
                },
            )
            .with_preview(move |editor, thread| {
                if !preview_context.is_current(editor) {
                    return None;
                }
                let frames = editor
                    .debugger()
                    .get_active_session()?
                    .stack_frames()
                    .get(&thread.id)?;
                let frame = frames.frames().first()?;
                let path = view::debugger::source::local_path(frame)?;
                Some((
                    path.into(),
                    Some(view::debugger::source::frame_line_range(frame)?),
                ))
            });
            compositor.push(Box::new(picker));
        },
    );
}

// -- DAP

pub fn dap_start_impl(
    cx: &mut compositor::Context,
    name: Option<&str>,
    socket: Option<std::net::SocketAddr>,
    params: Option<Vec<std::borrow::Cow<str>>>,
) -> Result<(), anyhow::Error> {
    let document = doc!(cx.editor).id();
    start_for_document(cx, document, name, socket, params)
}

fn start_for_document(
    cx: &mut compositor::Context,
    document: view::DocumentId,
    name: Option<&str>,
    socket: Option<std::net::SocketAddr>,
    params: Option<Vec<std::borrow::Cow<str>>>,
) -> anyhow::Result<()> {
    let params = params.map(|params| {
        params
            .into_iter()
            .map(|value| value.into_owned())
            .collect::<Vec<_>>()
    });
    cx.editor
        .start_debugger(document, name, socket, params.as_deref())?;
    Ok(())
}

enum LaunchItem {
    Template(DebugTemplate),
    Plugin(view::features::plugins::DebugProvider, plugins::DebugTarget),
}

pub fn dap_launch(cx: &mut Context) {
    let doc = doc!(cx.editor);

    let config = match doc
        .language_config()
        .and_then(|config| config.debugger.as_ref())
    {
        Some(c) => c,
        None => {
            cx.editor
                .set_error(|| "No debug adapter available for language");
            return;
        }
    };

    let templates = config.templates.clone();
    let document = doc.id();

    let columns = [
        ui::PickerColumn::new("target", |item: &LaunchItem, _| match item {
            LaunchItem::Template(template) => template.name.as_str().into(),
            LaunchItem::Plugin(_, target) => target.label.as_str().into(),
        }),
        ui::PickerColumn::new("source", |item: &LaunchItem, _| match item {
            LaunchItem::Template(_) => "template".into(),
            LaunchItem::Plugin(provider, _) => provider.package().into(),
        }),
    ];

    let mut picker = Picker::new(
        cx.editor.redraw().clone(),
        columns,
        0,
        templates.into_iter().map(LaunchItem::Template),
        (),
        move |cx, item, _action| {
            let template = match item {
                LaunchItem::Template(template) => template,
                LaunchItem::Plugin(provider, target) => {
                    let resolve = provider.resolve(cx.editor, target.id.clone());
                    let provider = provider.clone();
                    let label = target.label.clone();
                    cx.jobs.callback(async move {
                        let args = resolve.await?;
                        Ok(Callback::editor(move |editor| {
                            if let Err(error) =
                                editor.start_plugin_debugger(&provider, &label, args)
                            {
                                editor.set_error(|| error.to_string());
                            }
                        }))
                    });
                    return;
                }
            };
            if template.completion.is_empty() {
                if let Err(err) = start_for_document(cx, document, Some(&template.name), None, None)
                {
                    cx.editor.set_error(|| err.to_string());
                }
            } else {
                let completions = template.completion.clone();
                let name = template.name.clone();
                cx.jobs
                    .sender()
                    .enqueue(Callback::ui(move |compositor, _cx| {
                        let prompt =
                            debug_parameter_prompt(document, completions, name, Vec::new());
                        compositor.push(Box::new(prompt));
                    }));
            }
        },
    );
    let providers = cx.editor.plugin_debug_providers();
    if !providers.is_empty() {
        let cancel = picker.start_source_task();
        for provider in providers {
            let discover = provider.discover(cx.editor);
            let cancel = cancel.clone();
            let injector = picker.injector();
            cx.jobs.spawn(async move {
                if let Some(result) = event::cancelable_future(discover, &cancel).await {
                    let targets = result.inspect_err(|_| injector.fail())?;
                    for target in targets {
                        if injector
                            .push(LaunchItem::Plugin(provider.clone(), target))
                            .is_err()
                        {
                            break;
                        }
                    }
                    injector.complete();
                }
                Ok(())
            });
        }
    }
    cx.push_layer(Box::new(overlaid(picker)));
}

pub fn dap_restart(cx: &mut Context) {
    debugger_command(cx, view::debugger::DebuggerCommand::Restart);
}

fn debug_parameter_prompt(
    document: view::DocumentId,
    completions: Vec<DebugConfigCompletion>,
    config_name: String,
    mut params: Vec<String>,
) -> Prompt {
    let completion = completions.get(params.len()).unwrap();
    let field_type = completion.kind().unwrap_or("");
    let name = completion.label();

    let completer = match field_type {
        "filename" => |editor: &Editor, input: &str| {
            ui::completers::filename_with_git_ignore(editor, input, false)
        },
        "directory" => |editor: &Editor, input: &str| {
            ui::completers::directory_with_git_ignore(editor, input, false)
        },
        _ => ui::completers::none,
    };

    Prompt::new(
        format!("{}: ", name).into(),
        None,
        completer,
        move |cx, input: &str, event: PromptEvent| {
            if event != PromptEvent::Validate {
                return;
            }

            params.push(input.to_owned());

            if params.len() < completions.len() {
                let completions = completions.clone();
                let config_name = config_name.clone();
                let params = params.clone();
                cx.jobs
                    .sender()
                    .enqueue(Callback::ui(move |compositor, _cx| {
                        let prompt =
                            debug_parameter_prompt(document, completions, config_name, params);
                        compositor.push(Box::new(prompt));
                    }));
            } else {
                if let Err(err) = start_for_document(
                    cx,
                    document,
                    Some(&config_name),
                    None,
                    Some(params.iter().map(|x| x.into()).collect()),
                ) {
                    cx.editor.set_error(|| err.to_string());
                }
            }
        },
    )
}

pub fn dap_toggle_breakpoints(cx: &mut Context) {
    let (view, doc) = current_ref!(cx.editor);

    let Some(source) = cx.editor.debugger_source(doc.id()) else {
        cx.editor
            .set_error(|| "Can't set breakpoint: document has no live debugger source");
        return;
    };

    let text = doc.text().slice(..);
    let lines: SmallVec<[usize; 1]> = doc
        .selection(view.id)
        .ranges()
        .iter()
        .map(|range| range.cursor_line(text))
        .collect();
    if let Err(error) = cx.editor.toggle_source_breakpoints(&source, &lines) {
        cx.editor
            .set_error(|| format!("Failed to set breakpoints: {error}"));
    }
}

pub fn dap_toggle_breakpoints_impl(cx: &mut Context, path: PathBuf, lines: &[usize]) {
    if let Err(error) = cx.editor.toggle_breakpoints(path, lines) {
        cx.editor
            .set_error(|| format!("Failed to set breakpoints: {error}"));
    }
}

fn debugger_command(cx: &mut Context, command: view::debugger::DebuggerCommand) {
    if let Err(error) = cx.editor.debugger_command(command) {
        cx.editor.set_error(|| error.to_string());
    }
}

pub fn dap_continue(cx: &mut Context) {
    debugger_command(cx, view::debugger::DebuggerCommand::Continue);
}
pub fn dap_step_in(cx: &mut Context) {
    debugger_command(cx, view::debugger::DebuggerCommand::StepIn);
}
pub fn dap_step_out(cx: &mut Context) {
    debugger_command(cx, view::debugger::DebuggerCommand::StepOut);
}
pub fn dap_next(cx: &mut Context) {
    debugger_command(cx, view::debugger::DebuggerCommand::Next);
}
pub fn dap_pause(cx: &mut Context) {
    thread_picker(cx, |editor, context, thread| {
        if let Err(error) = editor.pause_debugger_thread(context, thread.id) {
            editor.set_error(|| error.to_string());
        }
    });
}
pub fn dap_terminate(cx: &mut Context) {
    debugger_command(cx, view::debugger::DebuggerCommand::Terminate);
}
pub fn dap_enable_exceptions(cx: &mut Context) {
    debugger_command(cx, view::debugger::DebuggerCommand::Exceptions(true));
}
pub fn dap_disable_exceptions(cx: &mut Context) {
    debugger_command(cx, view::debugger::DebuggerCommand::Exceptions(false));
}

pub fn dap_variables(cx: &mut Context) {
    let task = match cx.editor.debugger_variables() {
        Ok(task) => task,
        Err(error) => {
            cx.editor.set_error(|| error.to_string());
            return;
        }
    };
    debugger_query(cx.jobs, task, |editor, compositor, _context, variables| {
        compositor.replace_or_push(
            "dap-variables",
            ui::debugger_variables::Variables::new(editor, variables),
        );
    });
}

pub fn dap_edit_condition(cx: &mut Context) {
    edit_breakpoint(cx, BreakpointProperty::Condition);
}

pub fn dap_edit_log(cx: &mut Context) {
    edit_breakpoint(cx, BreakpointProperty::LogMessage);
}

fn edit_breakpoint(cx: &mut Context, property: BreakpointProperty) {
    let (view, doc) = current_ref!(cx.editor);
    let Some(source) = cx.editor.debugger_source(doc.id()) else {
        return;
    };
    let line = doc
        .selection(view.id)
        .primary()
        .cursor_line(doc.text().slice(..));
    let Some(breakpoint) = cx.editor.debugger_breakpoint_at_line(&source, line) else {
        return;
    };
    let identity = breakpoint.identity();
    let (label, initial) = match property {
        BreakpointProperty::Condition => ("condition:", breakpoint.condition),
        BreakpointProperty::LogMessage => ("log-message:", breakpoint.log_message),
    };
    cx.jobs
        .sender()
        .enqueue(Callback::ui(move |compositor, cx| {
            let mut prompt = Prompt::new(
                label.into(),
                None,
                ui::completers::none,
                move |cx, input: &str, event: PromptEvent| {
                    if event != PromptEvent::Validate {
                        return;
                    }
                    let value = (!input.is_empty()).then(|| input.to_owned());
                    if let Err(error) = cx
                        .editor
                        .set_source_breakpoint_property(&source, identity, property, value)
                    {
                        cx.editor
                            .set_error(|| format!("Failed to set breakpoints: {error}"));
                    }
                },
            );
            if let Some(value) = initial {
                prompt.insert_str(&value, cx.editor);
            }
            compositor.push(Box::new(prompt));
        }));
}

pub fn dap_switch_session(cx: &mut Context) {
    struct SessionItem {
        id: dap::DebugAdapterId,
        label: String,
        state: String,
        parent: String,
    }

    let debugger = cx.editor.debugger();
    let active = debugger.get_active_session().map(|session| session.id());
    let sessions: Vec<_> = debugger
        .sessions()
        .map(|session| SessionItem {
            id: session.id(),
            label: format!(
                "{} #{} {}",
                if active == Some(session.id()) {
                    "*"
                } else {
                    " "
                },
                session.number(),
                session.name()
            ),
            state: session.status().to_string(),
            parent: session
                .parent()
                .and_then(|id| debugger.get_session(id))
                .map(|parent| format!("#{} {}", parent.number(), parent.name()))
                .unwrap_or_default(),
        })
        .collect();
    if sessions.is_empty() {
        cx.editor.set_status("No debugging sessions");
        return;
    }
    let columns = [
        ui::PickerColumn::new("session", |item: &SessionItem, _| {
            item.label.as_str().into()
        }),
        ui::PickerColumn::new("state", |item: &SessionItem, _| item.state.as_str().into()),
        ui::PickerColumn::new("parent", |item: &SessionItem, _| {
            item.parent.as_str().into()
        }),
    ];
    cx.push_layer(Box::new(overlaid(Picker::new(
        cx.editor.redraw().clone(),
        columns,
        0,
        sessions,
        (),
        |cx, session, _action| {
            if let Err(error) = cx.editor.select_debugger_session(session.id) {
                cx.editor.set_error(|| error.to_string());
            }
        },
    ))));
}

pub fn dap_switch_thread(cx: &mut Context) {
    thread_picker(cx, |editor, context, thread| {
        if let Err(error) = editor.select_debugger_thread(context, thread.id) {
            editor.set_error(|| error.to_string());
        }
    });
}

pub fn dap_switch_stack_frame(cx: &mut Context) {
    match cx.editor.debugger_stack_frames() {
        Ok(frames) => cx.push_layer(Box::new(ui::debugger_stack::Frames::new(cx.editor, frames))),
        Err(error) => cx.editor.set_error(|| error.to_string()),
    }
}

pub(super) mod typed {
    //! Typable dap commands.

    use crate::{commands::dap::dap_start_impl, compositor};
    use ::command_line::Args;

    #[cold]
    pub(in crate::commands) fn debug_eval(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        let task = cx.editor.debugger_evaluate(args.join(" "))?;
        super::debugger_query(cx.jobs, task, |editor, compositor, _context, response| {
            if !response.is_current(editor) {
                return;
            }
            if response.is_expandable() {
                if let Some(values) = response.into_variables(editor) {
                    compositor.remove("dap-variables");
                    compositor.push(Box::new(crate::ui::debugger_variables::Variables::new(
                        editor, values,
                    )));
                }
                return;
            }

            editor.set_status(response.result);
        });
        Ok(())
    }

    #[cold]
    pub(in crate::commands) fn debug_start(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        let mut args: Vec<_> = args.into_iter().collect();
        let name = match args.len() {
            0 => None,
            _ => Some(args.remove(0)),
        };
        dap_start_impl(cx, name.as_deref(), None, Some(args))
    }

    #[cold]
    pub(in crate::commands) fn debug_remote(
        cx: &mut compositor::Context,
        args: Args,
    ) -> anyhow::Result<()> {
        let mut args: Vec<_> = args.into_iter().collect();
        let address = match args.len() {
            0 => None,
            _ => Some(args.remove(0).parse()?),
        };
        let name = match args.len() {
            0 => None,
            _ => Some(args.remove(0)),
        };
        dap_start_impl(cx, name.as_deref(), address, Some(args))
    }
}
