use std::collections::BTreeMap;

use crate::{
    __private::bindings::mitos::plugin::registry::{self, Command, Hook},
    picker::PickerCallbacks,
    Context, Picker, PickerAction, PickerItem, Result,
};

pub use registry::Event;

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

type CommandHandler = Box<dyn FnMut(&Context, &[String]) -> Result>;
type HookHandler = Box<dyn FnMut(&Context, Event) -> Result>;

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
        handler: impl FnMut(&Context, &[String]) -> Result + 'static,
    ) {
        self.commands.push((
            Command {
                name: name.into(),
                description: description.into(),
            },
            Box::new(handler),
        ));
    }

    /// Subscribe one callback to one or more events. It receives the triggering event.
    pub fn on(
        &mut self,
        events: impl Into<Events>,
        handler: impl FnMut(&Context, Event) -> Result + 'static,
    ) {
        self.hooks.push((
            Hook {
                name: String::new(),
                events: events.into().0,
            },
            Box::new(handler),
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
        search: impl FnMut(&Context, &[String], &str) -> Result<Vec<PickerItem>> + 'static,
        accept: impl FnMut(&Context, &[String], &str) -> Result<Option<PickerAction>> + 'static,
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
        (callbacks.search)(&Context::new(), args, query)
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
        (callbacks.accept)(&Context::new(), args, id)
    }

    pub(crate) fn publish(&mut self) {
        for (command, _) in &self.commands {
            registry::register_command(command);
        }

        // Stable names let the installer record subscriptions without retaining an instance.
        let mut names = (0..).map(|id| format!("hook-{id}"));
        for (hook, _) in &mut self.hooks {
            hook.name = names
                .find(|name| {
                    self.commands
                        .iter()
                        .all(|(command, _)| command.name != *name)
                })
                .expect("hook name available");
            registry::register_hook(hook);
        }
    }

    pub(crate) fn run(&mut self, name: &str, ctx: &Context, args: &[String]) -> Result {
        let (_, handler) = self
            .commands
            .iter_mut()
            .find(|(command, _)| command.name == name)
            .ok_or_else(|| format!("unknown command '{name}'"))?;
        handler(ctx, args)
    }

    pub(crate) fn handle(&mut self, name: &str, ctx: &Context, event: Event) -> Result {
        let (_, handler) = self
            .hooks
            .iter_mut()
            .find(|(hook, _)| hook.name == name)
            .ok_or_else(|| format!("unknown hook '{name}'"))?;
        handler(ctx, event)
    }
}
