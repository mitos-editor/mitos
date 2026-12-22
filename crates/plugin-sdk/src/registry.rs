use std::collections::BTreeMap;

use crate::{
    __private::bindings::mitos::plugin::registry, picker::PickerCallbacks, CommandContext,
    DocumentContext, Page, Picker, PickerAction, PickerContext, Result, WorkspaceContext,
};

use crate::{Arg, Args, Completer, CompletionContext, Flag};
pub use registry::Event;

/// A command takes no arguments unless its signature declares them.
pub struct Command {
    spec: registry::Command,
}

impl Command {
    /// Offer this command in the native code action menu when it is available.
    pub fn code_action(&mut self, title: &str) -> &mut Self {
        self.spec.action = Some(title.to_owned());
        self
    }

    /// Ask for the last argument when omitted. Declare that argument as optional.
    pub fn prompt(&mut self, label: &str) -> &mut Self {
        self.spec.prompt = Some(label.to_owned());
        self.spec.confirm = false;
        self
    }

    /// Ask for confirmation before the command runs.
    pub fn confirm(&mut self, question: &str) -> &mut Self {
        self.spec.prompt = Some(question.to_owned());
        self.spec.confirm = true;
        self
    }

    /// Allow any number of extra positional arguments.
    pub fn variadic(&mut self) -> &mut Self {
        self.spec.variadic = true;
        self
    }

    /// Add another name within the same plugin.
    pub fn alias(&mut self, alias: &str) -> &mut Self {
        self.spec.aliases.push(alias.into());
        self
    }

    /// Require the active document to use this language.
    pub fn language(&mut self, language: &str) -> &mut Self {
        self.spec.language = Some(language.into());
        self
    }

    /// Match a file name glob such as `*_test.go`.
    pub fn filename(&mut self, glob: &str) -> &mut Self {
        self.spec.filename = Some(glob.into());
        self
    }

    /// Require at least one nonempty selection.
    pub fn requires_selection(&mut self) -> &mut Self {
        self.spec.selection = true;
        self
    }

    /// Suggest one unbound normal mode key. User and native bindings win.
    pub fn default_key(&mut self, key: &str) -> &mut Self {
        self.spec.key = Some(key.into());
        self
    }

    /// Declare a required positional by name, optionally paired with a native completer.
    pub fn required(&mut self, argument: impl Into<Arg>) -> &mut Self {
        self.spec.required.push(argument.into().0);
        self
    }

    /// Declare an optional positional after the required arguments.
    pub fn optional(&mut self, argument: impl Into<Arg>) -> &mut Self {
        self.spec.optional.push(argument.into().0);
        self
    }

    /// Add a switch or a named option with a value.
    pub fn flag(&mut self, flag: impl Into<Flag>) -> &mut Self {
        self.spec.flags.push(flag.into().0);
        self
    }
}

/// A subscription to editor events.
pub struct Hook(registry::Hook);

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

type CommandHandler = Box<dyn FnMut(&CommandContext, &Args<'_>) -> Result>;
type HookHandler = Box<dyn FnMut(registry::Event) -> Result>;

/// Register commands, hooks, and picker callbacks in your plugin's setup function.
#[derive(Default)]
pub struct Plugin {
    responses: Vec<crate::ui::Respond>,
    commands: Vec<(Command, CommandHandler)>,
    hooks: Vec<(Hook, HookHandler)>,
    completers: BTreeMap<String, crate::command::Suggest>,
    pickers: BTreeMap<String, PickerCallbacks>,
}

impl Plugin {
    /// Register a private callback for input or confirmation during setup.
    pub fn response(
        &mut self,
        handler: impl FnMut(&CommandContext, &str) -> Result + 'static,
    ) -> crate::Response {
        let id = self.responses.len() as u32;
        self.responses.push(Box::new(handler));
        crate::Response(id)
    }

    pub(crate) fn respond(&mut self, id: u32, value: &str) -> Result {
        let callback = self
            .responses
            .get_mut(id as usize)
            .ok_or("unknown prompt callback")?;
        callback(
            &CommandContext(
                crate::__private::bindings::exports::mitos::plugin::callbacks::CommandOptions {
                    flags: vec![],
                    count: None,
                    register: None,
                },
            ),
            value,
        )
    }

    /// Register a command by its unqualified name. A command named `wrap` in
    /// the package `text-tools` is available to users as `text-tools.wrap`.
    pub fn command(
        &mut self,
        name: &str,
        description: &str,
        handler: impl FnMut(&CommandContext, &Args<'_>) -> Result + 'static,
    ) -> &mut Command {
        self.commands.push((
            Command {
                spec: registry::Command {
                    name: name.into(),
                    description: description.into(),
                    required: vec![],
                    optional: vec![],
                    flags: vec![],
                    variadic: false,
                    formatter: false,
                    action: None,
                    prompt: None,
                    confirm: false,
                    aliases: vec![],
                    language: None,
                    filename: None,
                    selection: false,
                    key: None,
                },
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
            .language(language);
        command.spec.formatter = true;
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
            Hook(registry::Hook {
                name: String::new(),
                events,
                language: None,
            }),
            Box::new(move |event| handler(&DocumentContext, event)),
        ));
        &mut self.hooks.last_mut().unwrap().0
    }

    /// Register a named callback for workspace activation and execution trust changes.
    pub fn on_workspace_open(
        &mut self,
        name: &str,
        mut handler: impl FnMut(&crate::WorkspaceOpenContext) -> Result + 'static,
    ) {
        self.workspace_listener(name, Event::WorkspaceOpen, move |_| {
            handler(&crate::WorkspaceOpenContext)
        });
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
            Hook(registry::Hook {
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
        provide: impl FnMut(&CompletionContext, &str) -> Result<Vec<String>> + 'static,
    ) -> Completer {
        assert!(
            self.completers
                .insert(name.into(), Box::new(provide))
                .is_none(),
            "duplicate completer '{name}'"
        );
        Completer(name.into())
    }

    pub(crate) fn complete(&mut self, name: &str, input: &str) -> Result<Vec<String>> {
        let complete = self
            .completers
            .get_mut(name)
            .ok_or("unknown argument completer")?;
        complete(&CompletionContext, input)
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
        search: impl FnMut(&PickerContext, &[String], &str) -> Result<Page> + 'static,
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
            columns: vec![],
            preview: false,
        }
    }

    pub(crate) fn search_picker(
        &mut self,
        provider: &str,
        args: &[String],
        query: &str,
        page: u32,
    ) -> Result<Page> {
        let callbacks = self
            .pickers
            .get_mut(provider)
            .ok_or_else(|| format!("unknown picker '{provider}'"))?;
        (callbacks.search)(&PickerContext(page), args, query)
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
        (callbacks.accept)(&PickerContext(0), args, id)
    }

    pub(crate) fn publish(&mut self) {
        for (command, _) in &self.commands {
            registry::register_command(&command.spec);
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
            registry::register_hook(&hook.0);
        }
    }

    pub(crate) fn run(&mut self, name: &str, ctx: &CommandContext, args: &[String]) -> Result {
        let (command, handler) = self
            .commands
            .iter_mut()
            .find(|(command, _)| command.spec.name == name)
            .ok_or_else(|| format!("unknown command '{name}'"))?;
        handler(ctx, &Args::new(&command.spec, args, &ctx.0))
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
