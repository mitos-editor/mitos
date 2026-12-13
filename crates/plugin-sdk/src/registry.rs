use crate::{
    __private::bindings::mitos::plugin::registry::{self, Command, Hook},
    Context, Result,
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

/// Register commands and hooks in your plugin's setup function.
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

    /// Run a callback when an editor event occurs.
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
