use std::collections::BTreeMap;

use crate::{
    __private::bindings::mitos::plugin::registry, picker::PickerCallbacks, CommandContext,
    DocumentContext, Page, Picker, PickerAction, PickerContext, PickerQuery, PreviewContext,
    Result, WorkspaceContext,
};

use crate::motion::{Key, Motion, Outcome, Viewport};
use crate::{Args, Command, Completer, CompletionContext, Event, Events, Hook};

type MotionHandler = Box<dyn FnMut(&Viewport, String, Key) -> Result<Outcome>>;
type CommandHandler = Box<dyn FnMut(&CommandContext, &Args<'_>) -> Result>;
type HookHandler = Box<dyn FnMut(registry::Event) -> Result>;

/// Register commands, motions, hooks, and picker callbacks in your plugin's setup function.
#[derive(Default)]
pub struct Plugin {
    pub(crate) layers: BTreeMap<String, u8>,
    pub(crate) diagnostic_groups: BTreeMap<String, u8>,
    pub(crate) providers: Vec<crate::language::Provider>,
    responses: Vec<crate::ui::Respond>,
    commands: Vec<(Command, CommandHandler)>,
    motions: Vec<(Motion, MotionHandler)>,
    hooks: Vec<(Hook, HookHandler)>,
    completers: BTreeMap<String, crate::command::Suggest>,
    pickers: BTreeMap<String, PickerCallbacks>,
}

impl Plugin {
    /// Load the selected row's preview by ID. The editor cancels stale work.
    pub fn preview(
        &mut self,
        language: Option<&str>,
        mut load: impl FnMut(&PreviewContext, &str) -> Result<String> + 'static,
    ) -> crate::Preview {
        use crate::__private::bindings::mitos::plugin::ui;
        let handler = self.response(move |_, id| ui::preview_text(&load(&PreviewContext, id)?));
        ui::Preview::Lazy(ui::PreviewProvider {
            handler: handler.0,
            language: language.map(str::to_owned),
        })
    }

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
                    action: None,
                    prompt: None,
                    confirm: false,
                    aliases: vec![],
                    language: None,
                    filename: None,
                    inside: None,
                    selection: false,
                    key: None,
                },
            },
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
        let events = events.into().0.into_iter().map(Into::into).collect();
        self.hooks.push((
            Hook(registry::Hook {
                files: None,
                name: String::new(),
                events,
                language: None,
            }),
            Box::new(move |event| {
                let event = Event::try_from(event)?;
                handler(&DocumentContext(event), event)
            }),
        ));
        &mut self.hooks.last_mut().unwrap().0
    }

    /// Register a named callback for workspace activation and execution trust changes.
    pub fn on_workspace_open(
        &mut self,
        name: &str,
        mut handler: impl FnMut(&crate::WorkspaceOpenContext) -> Result + 'static,
    ) {
        self.workspace_listener(name, registry::Event::WorkspaceOpen, move |_| {
            handler(&crate::WorkspaceOpenContext)
        });
    }

    /// Run once when switching away from a workspace.
    pub fn on_workspace_close(
        &mut self,
        name: &str,
        handler: impl FnMut(&WorkspaceContext) -> Result + 'static,
    ) {
        self.workspace_listener(name, registry::Event::WorkspaceClose, handler);
    }

    /// Run once per matching file-watcher batch in a trusted workspace.
    pub fn on_files_changed(
        &mut self,
        name: &str,
        pattern: &str,
        mut handler: impl FnMut(&WorkspaceContext) -> Result + 'static,
    ) {
        self.hooks.push((
            Hook(registry::Hook {
                name: name.into(),
                events: vec![registry::Event::FilesChanged],
                language: None,
                files: Some(pattern.into()),
            }),
            Box::new(move |_| handler(&WorkspaceContext)),
        ));
    }

    /// Run after the editor applies new settings.
    pub fn on_config_change(
        &mut self,
        name: &str,
        handler: impl FnMut(&WorkspaceContext) -> Result + 'static,
    ) {
        self.workspace_listener(name, registry::Event::ConfigChange, handler);
    }

    fn workspace_listener(
        &mut self,
        name: &str,
        event: registry::Event,
        mut handler: impl FnMut(&WorkspaceContext) -> Result + 'static,
    ) {
        self.hooks.push((
            Hook(registry::Hook {
                files: None,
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
    /// `search` gets the current text and page in a [PickerQuery] and returns matching rows.
    /// `accept` gets the selected row's ID and can return an action.
    ///
    /// # Panics
    ///
    /// Panics if this plugin has already defined a picker with the same name.
    pub fn picker(
        &mut self,
        name: &str,
        search: impl FnMut(&PickerContext, &[String], PickerQuery<'_>) -> Result<Page> + 'static,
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
        (callbacks.search)(&PickerContext, args, PickerQuery { text: query, page })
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
        for (slot, provider) in self.providers.iter().enumerate() {
            registry::register_provider(slot as u32, &provider.language, provider.kind);
        }
        for (command, _) in &self.commands {
            registry::register_command(&command.spec);
        }

        for (motion, _) in &self.motions {
            registry::register_motion(&motion.0);
        }

        self.assign_hook_names();
        for (hook, _) in &self.hooks {
            registry::register_hook(&hook.0);
        }
    }

    fn assign_hook_names(&mut self) {
        let reserved = self
            .commands
            .iter()
            .flat_map(|(command, _)| {
                std::iter::once(&command.spec.name).chain(&command.spec.aliases)
            })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unnamed_hooks_skip_commands_aliases_and_named_hooks() {
        let mut plugin = Plugin::default();
        plugin.on(Event::Idle, |_, _| Ok(()));
        plugin
            .command("hook-0", "Example", |_, _| Ok(()))
            .alias("hook-1");
        plugin.on(Event::PostSave, |_, _| Ok(())).name("hook-2");
        plugin.on(Event::DocumentOpen, |_, _| Ok(()));

        plugin.assign_hook_names();
        let names: Vec<_> = plugin
            .hooks
            .iter()
            .map(|(hook, _)| hook.0.name.as_str())
            .collect();
        assert_eq!(names, ["hook-3", "hook-2", "hook-4"]);
    }
}
