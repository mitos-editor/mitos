use crate::{
    __private::bindings::mitos::plugin::registry::{self, Command, Hook},
    Context, Result,
};

pub use registry::{Event, Filter};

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

type CommandHandler = Box<dyn Fn(&Context, &[String]) -> Result>;
type HookHandler = Box<dyn Fn(&Context, Event) -> Result>;

/// The editor registration API passed to your initialization function.
#[derive(Default)]
pub struct Plugin {
    commands: Vec<(Command, CommandHandler)>,
    hooks: Vec<(Hook, HookHandler)>,
}

impl Plugin {
    /// Add a command that the user can run from the command line, palette, or a keybinding.
    pub fn command(
        &mut self,
        name: &str,
        description: &str,
        handler: impl Fn(&Context, &[String]) -> Result + 'static,
    ) {
        self.add_command(name, description, None, handler);
    }

    /// Add a command that is available only in matching buffers.
    pub fn command_when(
        &mut self,
        name: &str,
        description: &str,
        filter: Filter,
        handler: impl Fn(&Context, &[String]) -> Result + 'static,
    ) {
        self.add_command(name, description, Some(filter), handler);
    }

    fn add_command(
        &mut self,
        name: &str,
        description: &str,
        when: Option<Filter>,
        handler: impl Fn(&Context, &[String]) -> Result + 'static,
    ) {
        self.commands.push((
            Command {
                name: name.into(),
                description: description.into(),
                when,
            },
            Box::new(handler),
        ));
    }

    /// Run a callback when an editor event occurs.
    pub fn on(
        &mut self,
        events: impl Into<Events>,
        handler: impl Fn(&Context, Event) -> Result + 'static,
    ) {
        self.add_hook(events.into(), None, handler);
    }

    /// Run a callback when an editor event occurs in a matching buffer.
    pub fn on_when(
        &mut self,
        events: impl Into<Events>,
        filter: Filter,
        handler: impl Fn(&Context, Event) -> Result + 'static,
    ) {
        self.add_hook(events.into(), Some(filter), handler);
    }

    fn add_hook(
        &mut self,
        events: Events,
        when: Option<Filter>,
        handler: impl Fn(&Context, Event) -> Result + 'static,
    ) {
        self.hooks.push((
            Hook {
                name: String::new(),
                events: events.0,
                when,
            },
            Box::new(handler),
        ));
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

    pub(crate) fn run(&self, name: &str, ctx: &Context, args: &[String]) -> Result {
        let (_, handler) = self
            .commands
            .iter()
            .find(|(command, _)| command.name == name)
            .ok_or_else(|| format!("unknown command '{name}'"))?;
        handler(ctx, args)
    }

    pub(crate) fn handle(&self, name: &str, ctx: &Context, event: Event) -> Result {
        let (_, handler) = self
            .hooks
            .iter()
            .find(|(hook, _)| hook.name == name)
            .ok_or_else(|| format!("unknown hook '{name}'"))?;
        handler(ctx, event)
    }
}
