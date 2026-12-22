use std::collections::BTreeMap;

use crate::{
    __private::bindings::mitos::plugin::registry, picker::PickerCallbacks, CommandContext,
    DocumentContext, Picker, PickerAction, PickerContext, PickerItem, Result, WorkspaceContext,
};

pub use registry::{Argument, Completion};

/// The event delivered to a listener.
pub use registry::Trigger as Event;

impl From<&str> for Argument {
    fn from(name: &str) -> Self {
        (name, Completion::None).into()
    }
}

impl From<(&str, Completion)> for Argument {
    fn from((name, completion): (&str, Completion)) -> Self {
        Self {
            name: name.into(),
            completion,
        }
    }
}

/// A registered command. Without positional metadata it accepts any number of arguments.
pub struct Command {
    spec: registry::Command,
    rules: registry::CommandRules,
    completers: Vec<(String, String)>,
}

/// A named source of suggestions for one or more arguments.
pub struct Completer(Picker);

impl Command {
    /// Suggest values while the user types. Any value can still be submitted.
    pub fn complete(&mut self, argument: &str, provider: &Completer) -> &mut Self {
        self.completers
            .push((argument.to_owned(), provider.0.provider.clone()));
        self
    }

    /// Offer this command in the native code action menu when it is available.
    pub fn code_action(&mut self, title: &str) -> &mut Self {
        self.rules.action = Some(title.to_owned());
        self
    }

    /// Ask for the last argument when omitted. Declare that argument as optional.
    pub fn prompt(&mut self, label: &str) -> &mut Self {
        self.rules.prompt = Some(label.to_owned());
        self.rules.confirm = false;
        self
    }

    /// Ask for confirmation before the command runs.
    pub fn confirm(&mut self, question: &str) -> &mut Self {
        self.rules.prompt = Some(question.to_owned());
        self.rules.confirm = true;
        self
    }

    /// Reject positional arguments. Long flags are still allowed.
    pub fn no_args(&mut self) -> &mut Self {
        self.rules.no_args = true;
        self
    }

    /// Add another name within the same plugin.
    pub fn alias(&mut self, alias: &str) -> &mut Self {
        self.rules.aliases.push(alias.into());
        self
    }

    /// Require the active document to use this language.
    pub fn language(&mut self, language: &str) -> &mut Self {
        self.rules.language = Some(language.into());
        self
    }

    /// Match a file name glob such as `*_test.go`.
    pub fn filename(&mut self, glob: &str) -> &mut Self {
        self.rules.filename = Some(glob.into());
        self
    }

    /// Require at least one nonempty selection.
    pub fn requires_selection(&mut self) -> &mut Self {
        self.rules.selection = true;
        self
    }

    /// Suggest one unbound normal mode key. User and native bindings win.
    pub fn default_key(&mut self, key: &str) -> &mut Self {
        self.rules.key = Some(key.into());
        self
    }

    /// Declare a long flag that takes a value, for example `--limit=10`.
    pub fn value_flag(&mut self, name: &str) -> &mut Self {
        self.spec.flags.push(format!("{name}="));
        self
    }

    /// Validate a positional argument as a signed integer before calling the handler.
    pub fn integer(&mut self, name: &str) -> &mut Self {
        self.rules.integers.push(name.into());
        self
    }

    /// Offer these values for completion and reject other values.
    pub fn choices(&mut self, name: &str, choices: &[&str]) -> &mut Self {
        self.rules
            .choices
            .push((name.into(), choices.iter().map(|s| s.to_string()).collect()));
        self
    }

    /// Declare a required positional by name, optionally paired with a native completer.
    pub fn required(&mut self, argument: impl Into<Argument>) -> &mut Self {
        self.spec.required.push(argument.into());
        self
    }

    /// Declare an optional positional after the required arguments.
    pub fn optional(&mut self, argument: impl Into<Argument>) -> &mut Self {
        self.spec.optional.push(argument.into());
        self
    }

    /// Declare a boolean long flag without its leading hyphens.
    pub fn flag(&mut self, name: &str) -> &mut Self {
        self.spec.flags.push(name.into());
        self
    }
}

/// A document hook. By default it receives events for every language.
pub struct Hook(registry::Listener);

impl Hook {
    /// Give diagnostics a stable source independent of registration order.
    pub fn name(&mut self, name: &str) -> &mut Self {
        self.0.name = name.into();
        self
    }

    /// Only run for documents with the given language name.
    pub fn language(&mut self, language: &str) -> &mut Self {
        self.0.language = Some(language.into());
        self
    }
}

/// Events delivered to one handler. Pass an event or an array of events to `Plugin::on`.
pub struct Events(Vec<Event>);

impl From<Event> for Events {
    fn from(event: Event) -> Self {
        Self(vec![event])
    }
}

impl<const N: usize> From<[Event; N]> for Events {
    fn from(events: [Event; N]) -> Self {
        Self(Vec::from(events))
    }
}

type CommandHandler = Box<dyn FnMut(&CommandContext, &[String]) -> Result>;
type HookHandler = Box<dyn FnMut(registry::Event) -> Result>;

/// Register commands, hooks, and picker callbacks in your plugin's setup function.
#[derive(Default)]
pub struct Plugin {
    commands: Vec<(Command, CommandHandler)>,
    hooks: Vec<(Hook, HookHandler)>,
    pickers: BTreeMap<String, PickerCallbacks>,
}

impl Plugin {
    /// Register a command by its unqualified name. A command named `wrap` in
    /// the package `text-tools` is available to users as `text-tools.wrap`.
    pub fn command(
        &mut self,
        name: &str,
        description: &str,
        handler: impl FnMut(&CommandContext, &[String]) -> Result + 'static,
    ) -> &mut Command {
        self.commands.push((
            Command {
                spec: registry::Command {
                    name: name.into(),
                    description: description.into(),
                    required: vec![],
                    optional: vec![],
                    flags: vec![],
                },
                rules: registry::CommandRules {
                    no_args: false,
                    formatter: false,
                    action: None,
                    prompt: None,
                    confirm: false,
                    aliases: vec![],
                    language: None,
                    filename: None,
                    selection: false,
                    key: None,
                    integers: vec![],
                    choices: vec![],
                },
                completers: Vec::new(),
            },
            Box::new(handler),
        ));
        &mut self.commands.last_mut().unwrap().0
    }

    /// Register a formatting command for both explicit formatting and format on save.
    pub fn formatter(
        &mut self,
        name: &str,
        language: &str,
        mut format: impl FnMut(&str) -> Result<String> + 'static,
    ) -> &mut Command {
        let command = self
            .command(name, &format!("Format {language}"), move |ctx, _| {
                let text = ctx.buffer_text()?;
                let formatted = format(&text)?;
                ctx.edit(&[crate::TextEdit::new(
                    0..text.chars().count() as u32,
                    formatted,
                )])
            })
            .no_args()
            .language(language);
        command.rules.formatter = true;
        command
    }

    /// Refresh language features on open and edit. Mitos drops stale results.
    pub fn language_features(
        &mut self,
        language: &str,
        mut provide: impl FnMut(&DocumentContext) -> Result<Vec<crate::LanguageFeature>> + 'static,
    ) -> &mut Hook {
        self.on(
            [Event::DocumentOpen, Event::DocumentChange],
            move |ctx, _| ctx.set_language_features(&provide(ctx)?),
        )
        .language(language)
    }

    /// Subscribe one callback to one or more events. It receives the triggering event.
    pub fn on(
        &mut self,
        events: impl Into<Events>,
        mut handler: impl FnMut(&DocumentContext, Event) -> Result + 'static,
    ) -> &mut Hook {
        let events = events.into().0;
        self.hooks.push((
            Hook(registry::Listener {
                name: String::new(),
                events,
                language: None,
            }),
            Box::new(move |_| {
                let event = registry::current_trigger().ok_or("missing hook trigger")?;
                handler(&DocumentContext, event)
            }),
        ));
        &mut self.hooks.last_mut().unwrap().0
    }

    /// Register a named callback for workspace activation and execution trust changes.
    pub fn on_workspace_open(
        &mut self,
        name: &str,
        handler: impl FnMut(&WorkspaceContext) -> Result + 'static,
    ) {
        self.workspace_listener(name, Event::WorkspaceOpen, handler);
    }

    /// Run once when switching away from a workspace.
    pub fn on_workspace_close(
        &mut self,
        name: &str,
        handler: impl FnMut(&WorkspaceContext) -> Result + 'static,
    ) {
        self.workspace_listener(name, Event::WorkspaceClose, handler);
    }

    /// Run after the editor applies new settings.
    pub fn on_config_change(
        &mut self,
        name: &str,
        handler: impl FnMut(&WorkspaceContext) -> Result + 'static,
    ) {
        self.workspace_listener(name, Event::ConfigChange, handler);
    }

    fn workspace_listener(
        &mut self,
        name: &str,
        event: Event,
        mut handler: impl FnMut(&WorkspaceContext) -> Result + 'static,
    ) {
        self.hooks.push((
            Hook(registry::Listener {
                name: name.into(),
                events: vec![event],
                language: None,
            }),
            Box::new(move |_| handler(&WorkspaceContext)),
        ));
    }

    /// Supply argument suggestions from settings or plugin state on a worker.
    pub fn completer(
        &mut self,
        name: &str,
        mut provide: impl FnMut(&PickerContext, &str) -> Result<Vec<String>> + 'static,
    ) -> Completer {
        Completer(self.picker(
            name,
            move |ctx, _, input| {
                Ok(provide(ctx, input)?
                    .into_iter()
                    .enumerate()
                    .map(|(index, label)| PickerItem::new(index.to_string(), label))
                    .collect())
            },
            |_, _, _| Ok(None),
        ))
    }

    /// Define a picker whose callbacks receive the arguments supplied when it opens.
    ///
    /// `search` gets the current query, initially empty, and returns matching rows.
    /// `accept` gets the selected row's ID and can return an action.
    ///
    /// # Panics
    ///
    /// Panics if this plugin has already defined a picker with the same name.
    pub fn picker(
        &mut self,
        name: &str,
        search: impl FnMut(&PickerContext, &[String], &str) -> Result<Vec<PickerItem>> + 'static,
        accept: impl FnMut(&PickerContext, &[String], &str) -> Result<Option<PickerAction>> + 'static,
    ) -> Picker {
        let entry = self.pickers.entry(name.to_owned());
        let std::collections::btree_map::Entry::Vacant(entry) = entry else {
            panic!("duplicate plugin picker '{name}'");
        };
        entry.insert(PickerCallbacks {
            search: Box::new(search),
            accept: Box::new(accept),
        });
        Picker {
            provider: name.to_owned(),
        }
    }

    pub(crate) fn search_picker(
        &mut self,
        provider: &str,
        args: &[String],
        query: &str,
    ) -> Result<Vec<PickerItem>> {
        let callbacks = self
            .pickers
            .get_mut(provider)
            .ok_or_else(|| format!("unknown picker '{provider}'"))?;
        (callbacks.search)(&PickerContext, args, query)
    }

    pub(crate) fn accept_picker(
        &mut self,
        provider: &str,
        args: &[String],
        id: &str,
    ) -> Result<Option<PickerAction>> {
        let callbacks = self
            .pickers
            .get_mut(provider)
            .ok_or_else(|| format!("unknown picker '{provider}'"))?;
        (callbacks.accept)(&PickerContext, args, id)
    }

    pub(crate) fn publish(&mut self) {
        for (command, _) in &self.commands {
            registry::register_command(&command.spec);
            registry::configure_command(&command.spec.name, &command.rules);
            for (arg, provider) in &command.completers {
                registry::register_completer(&command.spec.name, arg, provider);
            }
        }

        let reserved = self
            .commands
            .iter()
            .map(|(command, _)| &command.spec.name)
            .chain(self.hooks.iter().map(|(hook, _)| &hook.0.name))
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        let mut names = (0..)
            .map(|id| format!("hook-{id}"))
            .filter(|name| !reserved.contains(name));
        for (hook, _) in &mut self.hooks {
            if hook.0.name.is_empty() {
                hook.0.name = names.next().expect("hook name available");
            }
            registry::register_listener(&hook.0);
        }
    }

    pub(crate) fn run(&mut self, name: &str, ctx: &CommandContext, args: &[String]) -> Result {
        let (_, handler) = self
            .commands
            .iter_mut()
            .find(|(command, _)| command.spec.name == name)
            .ok_or_else(|| format!("unknown command '{name}'"))?;
        handler(ctx, args)
    }

    pub(crate) fn handle(&mut self, name: &str, event: registry::Event) -> Result {
        let (_, handler) = self
            .hooks
            .iter_mut()
            .find(|(hook, _)| hook.0.name == name)
            .ok_or_else(|| format!("unknown hook '{name}'"))?;
        handler(event)
    }
}
