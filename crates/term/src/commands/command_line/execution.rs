//! Submitted command sequences pause for asynchronous expansion and deferred commands.

use command_line::{Args, Signature, Tokenizer};
use editor_config::CustomCommand;
use futures_util::{future::BoxFuture, FutureExt};
use std::{borrow::Cow, collections::VecDeque};
use view::{expansion, features::request::CommandTarget, features::shell::ShellBehavior, Editor};

use super::super::{
    catalog::{Catalog, CommandAction, Entry, TypableCommand, SHELL_ARGS},
    mappable::MappableCommand,
    navigation::GotoLinePreview,
};
use crate::{
    compositor, job,
    ui::{editor::RemainingKeys, PromptEvent},
};

enum Invocation {
    Typable(&'static TypableCommand),
    Plugin(String),
    Shell(ShellBehavior),
}

struct Command {
    invocation: Invocation,
    input: String,
    positional: Vec<Cow<'static, str>>,
}

enum Step {
    Command(Command),
    Mappable(MappableCommand),
}

#[derive(Default)]
struct Sequence {
    steps: VecDeque<Step>,
    keys: RemainingKeys,
    preview: GotoLinePreview,
}

impl Command {
    fn arguments(
        &self,
        editor: &Editor,
        interactive_shell: expansion::InteractiveShell,
    ) -> BoxFuture<'static, anyhow::Result<Args<'static>>> {
        let context = expansion::Context::capture(editor, &self.input)
            .with_interactive_shell(interactive_shell);
        let input = self.input.clone();
        let positional = self.positional.clone();
        let (signature, name, flags) = match &self.invocation {
            Invocation::Typable(command) => (
                command.args.signature(),
                Some(Cow::Borrowed(command.name)),
                Vec::new(),
            ),
            Invocation::Plugin(name) => {
                let Some(spec) = editor.plugin_commands().get(name) else {
                    return futures_util::future::ready(Err(anyhow::anyhow!(
                        "no such command: '{name}'"
                    )))
                    .boxed();
                };
                (
                    Signature {
                        positionals: spec.positionals(),
                        ..Signature::DEFAULT
                    },
                    Some(Cow::Owned(name.clone())),
                    spec.flags.clone(),
                )
            }
            Invocation::Shell(_) => (SHELL_ARGS.signature(), None, Vec::new()),
        };
        async move {
            let mut parser = Tokenizer::new(&input, true);
            let mut args = Args::new(signature, true);
            while let Some(token) = args
                .read_token(&mut parser)
                .map_err(|error| anyhow::anyhow!("{error}"))?
            {
                let value = context.expand(token, &positional).await?;
                args.push_with_flags(Cow::Owned(value.into_owned()), &flags)
                    .map_err(|error| anyhow::anyhow!("{error}"))?;
            }
            args.finish().map_err(|error| anyhow::anyhow!("{error}"))?;
            Ok(args)
        }
        .map(move |result: anyhow::Result<Args<'static>>| {
            result.map_err(|error| match name {
                Some(name) => anyhow::anyhow!("'{name}': {error:#}"),
                None => error,
            })
        })
        .boxed()
    }

    fn apply(
        self,
        cx: &mut compositor::Context,
        args: Args,
        sequence: &mut Sequence,
    ) -> anyhow::Result<Option<compositor::Callback>> {
        match self.invocation {
            Invocation::Typable(command) => if command.name == "goto" {
                sequence
                    .preview
                    .handle(cx.editor, args, PromptEvent::Validate)
                    .map(|()| None)
            } else {
                sequence.preview.abort(cx.editor);
                match command.action {
                    CommandAction::Deferred(run) => {
                        run(cx, args, sequence.continuation()).map(Some)
                    }
                    action => action.execute(cx, args, PromptEvent::Validate),
                }
            }
            .map_err(|error| anyhow::anyhow!("'{}': {error}", command.name)),
            Invocation::Plugin(name) => {
                sequence.preview.abort(cx.editor);
                if let Some(motion) = cx
                    .editor
                    .plugin_commands()
                    .get(&name)
                    .and_then(|spec| spec.motion.as_ref())
                {
                    return Ok(Some(super::super::plugins::motion::start(
                        name,
                        motion.multi_selection,
                        sequence.keys.count,
                        sequence.continuation(),
                    )));
                }
                let options = plugins::CommandOptions {
                    flags: args
                        .flag_values()
                        .map(|(n, v)| (n.into(), v.map(str::to_owned)))
                        .collect(),
                    count: sequence
                        .keys
                        .count
                        .map(|n| u32::try_from(n.get()))
                        .transpose()?,
                    register: sequence.keys.register,
                };
                super::super::plugins::execute(cx, name, args, options, sequence.continuation())
            }
            Invocation::Shell(behavior) => {
                cx.editor
                    .request_shell_filter(cx.editor.tree.focus(), &args.join(" "), behavior);
                Ok(None)
            }
        }
    }
}

impl Sequence {
    /// Move the remaining steps and the enclosing keybinding into one continuation.
    fn continuation(&mut self) -> super::Continuation {
        let remaining = std::mem::take(self);
        Box::new(move |compositor, cx| remaining.resume(compositor, cx))
    }

    fn resume(mut self, compositor: &mut compositor::Compositor, cx: &mut compositor::Context) {
        match self.run(cx) {
            Ok(callbacks) => {
                for callback in callbacks {
                    callback(compositor, cx);
                }
                self.keys.resume(compositor, cx);
            }
            Err(error) => cx.editor.set_error(|| error.to_string()),
        }
    }

    fn run(&mut self, cx: &mut compositor::Context) -> anyhow::Result<Vec<compositor::Callback>> {
        let mut callbacks = Vec::new();
        while let Some(step) = self.steps.pop_front() {
            match step {
                Step::Mappable(command) => {
                    let mut context = super::super::Context::from_ui(cx);
                    command.execute(&mut context);
                    if !context.callback.is_empty() {
                        callbacks.extend(context.callback);
                        callbacks.push(self.continuation());
                        return Ok(callbacks);
                    }
                }
                Step::Command(command) => {
                    // Resolve arguments against the new command signature after a reload.
                    if let Invocation::Plugin(name) = &command.invocation
                        && let Some(reload) = &mut cx.jobs.plugin_reload
                        && reload.affects(name)
                    {
                        let target =
                            CommandTarget::capture(cx.editor, cx.jobs.command_expansion.restart());
                        self.steps.push_front(Step::Command(command));
                        let resume = self.continuation();
                        reload.resume = Some(Box::new(move |compositor, cx| {
                            if target.is_current(cx.editor) {
                                resume(compositor, cx);
                            }
                        }));
                        return Ok(callbacks);
                    }
                    let mut args = command.arguments(cx.editor, cx.jobs.interactive_shell());
                    if let Some(result) = args.as_mut().now_or_never() {
                        match result.and_then(|args| command.apply(cx, args, self)) {
                            Ok(callback) => callbacks.extend(callback),
                            Err(error) => {
                                self.preview.abort(cx.editor);
                                return Err(error);
                            }
                        }
                        continue;
                    }
                    let cancel = cx.jobs.command_expansion.restart();
                    let target = CommandTarget::capture(cx.editor, cancel.clone());
                    let activity = cx
                        .editor
                        .start_activity("Expanding command", Some(target.document_id()));
                    let mut remaining = std::mem::take(self);
                    cx.jobs.callback(async move {
                        let result = event::cancelable_future(args, &cancel).await;
                        Ok(job::Callback::ui(move |compositor, cx| {
                            let _activity = activity;
                            if !target.is_current(cx.editor) {
                                return;
                            }
                            let Some(result) = result else {
                                return;
                            };
                            match result.and_then(|args| command.apply(cx, args, &mut remaining)) {
                                Ok(callback) => {
                                    if let Some(callback) = callback {
                                        callback(compositor, cx);
                                    }
                                    remaining.resume(compositor, cx);
                                }
                                Err(error) => {
                                    remaining.preview.abort(cx.editor);
                                    cx.editor.set_error(|| error.to_string());
                                }
                            }
                        }))
                    });
                    return Ok(callbacks);
                }
            }
        }
        self.preview.abort(cx.editor);
        Ok(callbacks)
    }
}

fn command(invocation: Invocation, input: &str, positional: &[Cow<'_, str>]) -> Step {
    Step::Command(Command {
        invocation,
        input: input.to_owned(),
        positional: positional
            .iter()
            .map(|value| Cow::Owned(value.to_string()))
            .collect(),
    })
}

#[derive(Default)]
pub(super) struct Session {
    preview: GotoLinePreview,
}

impl Session {
    pub fn execute(
        &mut self,
        cx: &mut compositor::Context,
        input: &str,
        event: PromptEvent,
    ) -> anyhow::Result<Vec<compositor::Callback>> {
        let result = self.execute_inner(cx, input, event);
        if result.is_err() {
            self.preview.abort(cx.editor);
        }
        result
    }

    fn execute_inner(
        &mut self,
        cx: &mut compositor::Context,
        input: &str,
        event: PromptEvent,
    ) -> anyhow::Result<Vec<compositor::Callback>> {
        let steps = resolve(cx.editor, input, event == PromptEvent::Validate)?;
        if event == PromptEvent::Validate {
            cx.jobs.command_expansion.cancel();
            return Sequence {
                steps,
                keys: Default::default(),
                preview: std::mem::take(&mut self.preview),
            }
            .run(cx);
        }
        let mut preview_updated = false;
        for step in steps {
            let Step::Command(command) = step else {
                continue;
            };
            let Invocation::Typable(cmd) = command.invocation else {
                continue;
            };
            let args = preview_arguments(cmd, &command.input, &command.positional)?;
            if cmd.name == "goto" {
                preview_updated = true;
                self.preview.handle(cx.editor, args, event)?;
            } else {
                cmd.action
                    .execute(cx, args, event)
                    .map_err(|error| anyhow::anyhow!("'{}': {error}", cmd.name))?;
            }
        }
        if !preview_updated {
            self.preview.abort(cx.editor);
        }
        Ok(Vec::new())
    }
}

fn preview_arguments<'a>(
    cmd: &TypableCommand,
    input: &'a str,
    positional: &[Cow<'a, str>],
) -> anyhow::Result<Args<'a>> {
    Args::parse(input, cmd.args.signature(), false, |token| {
        expansion::expand_only_arg(token, positional).map_err(Into::into)
    })
    .map_err(|error| anyhow::anyhow!("'{}': {error}", cmd.name))
}

fn resolve(editor: &Editor, input: &str, validate: bool) -> anyhow::Result<VecDeque<Step>> {
    let (name, args, _) = command_line::split(input);
    if name.is_empty() {
        return Ok(VecDeque::new());
    }
    let catalog = Catalog::new(editor);
    let mut steps = VecDeque::new();
    if let Some(custom) = catalog.custom(name) {
        let positional = Args::parse(args, Signature::DEFAULT, false, |token| Ok(token.content))
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        for configured in &custom.commands {
            if let Some(typable) = configured.strip_prefix(':') {
                let (name, args, _) = command_line::split(typable);
                let cmd = catalog
                    .provider(name)
                    .map(Invocation::from)
                    .ok_or_else(|| anyhow::anyhow!("no such command: '{name}'"))?;
                steps.push_back(command(cmd, args, positional.as_slice()));
            } else {
                steps.push_back(Step::Mappable(configured.parse()?));
            }
        }
    } else {
        let line = name.strip_prefix(CustomCommand::ESCAPE).unwrap_or(name);
        let (name, args) = if line.parse::<usize>().is_ok() && args.trim().is_empty() {
            ("goto", line)
        } else {
            (name, args)
        };
        let Some(cmd) = catalog.provider(name).map(Invocation::from) else {
            if validate {
                anyhow::bail!("no such command: '{name}'");
            }
            return Ok(VecDeque::new());
        };
        steps.push_back(command(cmd, args, &[]));
    }
    Ok(steps)
}

impl From<Entry<'_>> for Invocation {
    fn from(entry: Entry<'_>) -> Self {
        match entry {
            Entry::Builtin(command) => Self::Typable(command),
            Entry::Plugin(name, _) => Self::Plugin(name.to_owned()),
        }
    }
}

pub(in crate::commands) fn execute_keybinding(
    cx: &mut super::super::Context,
    name: &str,
    args: &str,
    keys: &mut std::vec::IntoIter<MappableCommand>,
) -> anyhow::Result<Vec<compositor::Callback>> {
    let commands = std::mem::take(keys);
    let steps = resolve(cx.editor, &format!("{name} {args}"), true)?;
    cx.jobs.command_expansion.cancel();
    let mut sequence = Sequence {
        steps,
        keys: RemainingKeys {
            commands,
            count: cx.count,
            register: cx.register,
        },
        ..Default::default()
    };
    let callbacks = sequence.run(&mut cx.as_ui())?;
    // Synchronous commands return the unconsumed actions to the active key handler.
    *keys = sequence.keys.commands;
    Ok(callbacks)
}

pub(in crate::commands) fn execute_shell(
    cx: &mut compositor::Context,
    input: &str,
    behavior: ShellBehavior,
) -> anyhow::Result<()> {
    cx.jobs.command_expansion.cancel();
    Sequence {
        steps: VecDeque::from([Step::Command(Command {
            invocation: Invocation::Shell(behavior),
            input: input.to_owned(),
            positional: Vec::new(),
        })]),
        ..Default::default()
    }
    .run(cx)?;
    Ok(())
}
