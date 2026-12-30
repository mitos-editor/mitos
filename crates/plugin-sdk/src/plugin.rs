use std::collections::BTreeMap;

use crate::{
    __private::bindings::{exports::mitos::plugin::callbacks, mitos::plugin::registry},
    picker::PickerCallbacks,
    CommandContext, DocumentContext, Page, Picker, PickerAction, PickerContext, PickerHandler,
    PickerQuery, PickerSelection, PreviewContext, Result, WorkspaceContext,
};

use crate::{Args, Command, Completer, CompletionContext, Event, Events, Hook};

type CommandHandler = Box<dyn FnMut(&CommandContext, &Args<'_>) -> Result>;
type SelectionHandler = Box<dyn FnMut(&CommandContext, &PickerSelection) -> Result>;
type PreviewHandler = Box<dyn FnMut(&PreviewContext, &PickerSelection) -> Result<String>>;
type HookHandler = Box<dyn FnMut(registry::Event) -> Result>;

/// Register commands, hooks, and picker callbacks in your plugin's setup function.
#[derive(Default)]
pub struct Plugin {
    pub(crate) layers: BTreeMap<String, u8>,
    pub(crate) diagnostic_groups: BTreeMap<String, u8>,
    pub(crate) providers: Vec<crate::language::Provider>,
    responses: Vec<crate::ui::Respond>,
    picker_actions: Vec<SelectionHandler>,
    previews: Vec<PreviewHandler>,
    commands: Vec<(Command, CommandHandler)>,
    hooks: Vec<(Hook, HookHandler)>,
    completers: BTreeMap<String, crate::command::Suggest>,
    pickers: BTreeMap<String, PickerCallbacks>,
}

impl Plugin {
    /// Return preview text for the selected row. The editor cancels stale work.
    pub fn preview(
        &mut self,
        language: Option<&str>,
        load: impl FnMut(&PreviewContext, &PickerSelection) -> Result<String> + 'static,
    ) -> crate::Preview {
        use crate::__private::bindings::mitos::plugin::ui;
        let handler = self.previews.len() as u32;
        self.previews.push(Box::new(load));
        ui::Preview::Lazy(ui::PreviewProvider {
            handler,
            language: language.map(str::to_owned),
        })
    }

    pub(crate) fn preview_picker(
        &mut self,
        handler: u32,
        selection: &PickerSelection,
    ) -> Result<String> {
        let load = self
            .previews
            .get_mut(handler as usize)
            .ok_or("unknown preview callback")?;
        load(&PreviewContext, selection)
    }

    /// Handle Enter or a menu action with the selected ID and original picker arguments.
    pub fn picker_action(
        &mut self,
        handler: impl FnMut(&CommandContext, &PickerSelection) -> Result + 'static,
    ) -> PickerHandler {
        let id = self.picker_actions.len() as u32;
        self.picker_actions.push(Box::new(handler));
        PickerHandler(id)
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

    pub(crate) fn respond(&mut self, id: u32, value: &callbacks::Response) -> Result {
        let ctx = CommandContext(callbacks::CommandOptions {
            flags: vec![],
            count: None,
            register: None,
        });
        match value {
            callbacks::Response::Prompt(text) => {
                let handler = self
                    .responses
                    .get_mut(id as usize)
                    .ok_or("unknown prompt callback")?;
                handler(&ctx, text)
            }
            callbacks::Response::Picker(row) => {
                let handler = self
                    .picker_actions
                    .get_mut(id as usize)
                    .ok_or("unknown picker callback")?;
                handler(&ctx, row)
            }
        }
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
                    confirm: None,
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
    /// `accept` gets the selected ID and original arguments in a [PickerSelection].
    ///
    /// # Panics
    ///
    /// Panics if this plugin has already defined a picker with the same name.
    pub fn picker(
        &mut self,
        name: &str,
        search: impl FnMut(&PickerContext, &[String], PickerQuery<'_>) -> Result<Page> + 'static,
        accept: impl FnMut(&PickerContext, &PickerSelection) -> Result<Option<PickerAction>> + 'static,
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
        selection: &PickerSelection,
    ) -> Result<Option<PickerAction>> {
        let callbacks = self
            .pickers
            .get_mut(provider)
            .ok_or_else(|| format!("unknown picker '{provider}'"))?;
        (callbacks.accept)(&PickerContext, selection)
    }

    pub(crate) fn publish(&mut self) {
        for (slot, provider) in self.providers.iter().enumerate() {
            registry::register_provider(slot as u32, &provider.language, provider.kind);
        }
        for (command, _) in &self.commands {
            registry::register_command(&command.spec);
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
