use std::collections::BTreeMap;

use crate::{
    __private::bindings::mitos::plugin::registry,
    motion::{Key, Motion, Outcome, Viewport},
    picker::PickerCallbacks,
    CommandContext, DocumentContext, Picker, PickerAction, PickerContext, PickerItem, Result,
    WorkspaceContext,
};

pub use registry::{Argument, Completion};

/// A document event delivered to a hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    DocumentOpen,
    PostSave,
}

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
pub struct Command(registry::Command);

impl Command {
    /// Declare a required positional by name, optionally paired with a native completer.
    pub fn required(&mut self, argument: impl Into<Argument>) -> &mut Self {
        self.0.required.push(argument.into());
        self
    }

    /// Declare an optional positional after the required arguments.
    pub fn optional(&mut self, argument: impl Into<Argument>) -> &mut Self {
        self.0.optional.push(argument.into());
        self
    }

    /// Declare a boolean long flag without its leading hyphens.
    pub fn flag(&mut self, name: &str) -> &mut Self {
        self.0.flags.push(name.into());
        self
    }
}

/// A document hook. By default it receives events for every language.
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

type CommandHandler = Box<dyn FnMut(&CommandContext, &[String]) -> Result>;
type MotionHandler = Box<dyn FnMut(&Viewport, String, Key) -> Result<Outcome>>;
type HookHandler = Box<dyn FnMut(registry::Event) -> Result>;

/// Register commands, motions, hooks, and picker callbacks in your plugin's setup function.
#[derive(Default)]
pub struct Plugin {
    commands: Vec<(Command, CommandHandler)>,
    motions: Vec<(Motion, MotionHandler)>,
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
            Command(registry::Command {
                name: name.into(),
                description: description.into(),
                required: vec![],
                optional: vec![],
                flags: vec![],
            }),
            Box::new(handler),
        ));
        &mut self.commands.last_mut().unwrap().0
    }

    /// Register a command that handles one key at a time. The query starts empty.
    /// Return a preview to keep reading keys or a jump to extend the selection.
    pub fn motion(
        &mut self,
        name: &str,
        description: &str,
        handler: impl FnMut(&Viewport, String, Key) -> Result<Outcome> + 'static,
    ) -> &mut Motion {
        self.motions.push((
            Motion(registry::Motion {
                name: name.into(),
                description: description.into(),
                multi_selection: None,
            }),
            Box::new(handler),
        ));
        &mut self.motions.last_mut().unwrap().0
    }

    pub(crate) fn step(
        &mut self,
        name: &str,
        view: &Viewport,
        query: String,
        key: Key,
    ) -> Result<Outcome> {
        let (_, handler) = self
            .motions
            .iter_mut()
            .find(|(motion, _)| motion.0.name == name)
            .ok_or_else(|| format!("unknown motion '{name}'"))?;
        handler(view, query, key)
    }

    /// Subscribe one callback to one or more events. It receives the triggering event.
    pub fn on(
        &mut self,
        events: impl Into<Events>,
        mut handler: impl FnMut(&DocumentContext, Event) -> Result + 'static,
    ) -> &mut Hook {
        let events = events
            .into()
            .0
            .into_iter()
            .map(|event| match event {
                Event::DocumentOpen => registry::Event::DocumentOpen,
                Event::PostSave => registry::Event::PostSave,
            })
            .collect();
        self.hooks.push((
            Hook(registry::Hook {
                name: String::new(),
                events,
                language: None,
            }),
            Box::new(move |event| {
                let event = match event {
                    registry::Event::DocumentOpen => Event::DocumentOpen,
                    registry::Event::PostSave => Event::PostSave,
                    registry::Event::WorkspaceOpen => {
                        return Err("expected a document event".into())
                    }
                };
                handler(&DocumentContext, event)
            }),
        ));
        &mut self.hooks.last_mut().unwrap().0
    }

    /// Register a named callback for workspace activation and execution trust changes.
    pub fn on_workspace_open(
        &mut self,
        name: &str,
        mut handler: impl FnMut(&WorkspaceContext) -> Result + 'static,
    ) {
        self.hooks.push((
            Hook(registry::Hook {
                name: name.into(),
                events: vec![registry::Event::WorkspaceOpen],
                language: None,
            }),
            Box::new(move |_| handler(&WorkspaceContext)),
        ));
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
            registry::register_command(&command.0);
        }

        for (motion, _) in &self.motions {
            registry::register_motion(&motion.0);
        }

        let reserved = self
            .commands
            .iter()
            .map(|(command, _)| &command.0.name)
            .chain(self.motions.iter().map(|(motion, _)| &motion.0.name))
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
        let (_, handler) = self
            .commands
            .iter_mut()
            .find(|(command, _)| command.0.name == name)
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
