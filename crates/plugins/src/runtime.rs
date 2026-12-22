//! Link the component's WIT imports and expose only the context for the current phase.

use anyhow::{Context as _, Result};
use wasmtime::{
    component::{Component, HasSelf, Linker},
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder,
};

use crate::{
    context::Execution, registrations::Registrations, CommandOutput, ExecutionContext, PluginEvent,
    API_VERSION,
};

wasmtime::component::bindgen!({
    path: "../plugin-sdk/wit",
    world: "plugin",
    imports: {
        "mitos:plugin/registry.register-command": trappable,
        "mitos:plugin/registry.register-completer": trappable,
        "mitos:plugin/registry.configure-command": trappable,
        "mitos:plugin/registry.register-provider": trappable,
        "mitos:plugin/registry.register-hook": trappable,
        "mitos:plugin/registry.register-listener": trappable,
    },
});

pub use editor_bindings::{Range as TextRange, Severity};
pub use exports::mitos::plugin::callbacks::CommandOptions;
pub(super) use exports::mitos::plugin::callbacks::Contribution;
pub use syntax::{SyntaxNode, SyntaxTag};

pub(super) use mitos::plugin::editor as editor_bindings;
pub use mitos::plugin::registry as catalog_bindings;
pub(super) use mitos::plugin::ui;
use mitos::plugin::{process, syntax};
pub use process::{JobEvent, OutputMode, ProcessOptions, ProcessOutput};

const FUEL: u64 = 10_000_000;
const MEMORY_LIMIT: usize = 16 * 1024 * 1024;

pub(crate) fn engine() -> Result<Engine> {
    let mut config = Config::new();
    config.consume_fuel(true).max_wasm_stack(512 * 1024);
    #[cfg(target_os = "macos")]
    config.macos_use_mach_ports(false);
    Ok(Engine::new(&config)?)
}

/// A reusable Wasmtime instance whose editor context is set for each call.
pub(crate) struct Runtime {
    store: Store<PluginState>,
    plugin: Plugin,
}

/// Setup collects registrations. A callback has an execution context instead.
struct PluginState {
    page: u32,
    storage: crate::storage::Storage,
    limits: StoreLimits,
    registration: Option<Registrations>,
    execution: Option<Execution>,
}

impl PluginState {
    fn registering(&mut self) -> wasmtime::Result<&mut Registrations> {
        self.registration.as_mut().ok_or_else(|| {
            wasmtime::format_err!("plugin commands and hooks can only be registered during setup")
        })
    }

    fn executing(&mut self) -> Result<&mut Execution, String> {
        self.execution
            .as_mut()
            .ok_or_else(|| "editor context is only available during a command or hook".into())
    }
}

impl catalog_bindings::Host for PluginState {
    fn register_provider(
        &mut self,
        slot: u32,
        language: String,
        kind: crate::ProviderKind,
    ) -> wasmtime::Result<()> {
        self.registering()?
            .provider(slot, language, kind)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
    }

    fn register_completer(
        &mut self,
        command: String,
        argument: String,
        provider: String,
    ) -> wasmtime::Result<()> {
        self.registering()?
            .completer(&command, argument, provider)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
    }

    fn register_command(&mut self, spec: catalog_bindings::Command) -> wasmtime::Result<()> {
        self.registering()?
            .register(spec)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
    }

    fn configure_command(
        &mut self,
        name: String,
        rules: catalog_bindings::CommandRules,
    ) -> wasmtime::Result<()> {
        self.registering()?
            .configure(&name, rules)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
    }

    fn register_listener(&mut self, spec: catalog_bindings::Listener) -> wasmtime::Result<()> {
        self.registering()?
            .subscribe(
                spec.name,
                crate::Hook {
                    language: spec.language,
                    events: spec.events,
                },
            )
            .map_err(|error| wasmtime::format_err!("{error:#}"))
    }

    fn current_trigger(&mut self) -> Option<PluginEvent> {
        self.execution.as_ref()?.event
    }

    fn register_hook(&mut self, spec: catalog_bindings::Hook) -> wasmtime::Result<()> {
        self.registering()?
            .register_hook(spec)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
    }
}

fn host_error(error: anyhow::Error) -> String {
    format!("{error:#}")
}

impl editor_bindings::Host for PluginState {
    fn storage_get(
        &mut self,
        scope: editor_bindings::StorageScope,
        key: String,
    ) -> Result<Option<String>, String> {
        let workspace = self.executing()?.workspace_root().ok();
        self.storage
            .get(scope, workspace.as_deref(), &key)
            .map_err(host_error)
    }

    fn storage_set(
        &mut self,
        scope: editor_bindings::StorageScope,
        key: String,
        value: Option<String>,
    ) -> Result<(), String> {
        let workspace = self.executing()?.workspace_root().ok();
        self.storage
            .set(scope, workspace.as_deref(), key, value)
            .map_err(host_error)
    }
    fn mode(&mut self) -> Option<String> {
        self.execution.as_ref()?.mode()
    }

    fn get_selection(&mut self) -> Result<editor_bindings::Selection, String> {
        self.executing()?.selection().map_err(host_error)
    }

    fn cursor(&mut self) -> Result<u32, String> {
        self.executing()?.cursor().map_err(host_error)
    }

    fn set_selection(&mut self, value: editor_bindings::Selection) -> Result<(), String> {
        self.executing()?.set_selection(value).map_err(host_error)
    }

    fn edit(&mut self, edits: Vec<editor_bindings::TextEdit>) -> Result<(), String> {
        self.executing()?.edit(edits).map_err(host_error)
    }

    fn selected_texts(&mut self) -> Result<Vec<String>, String> {
        self.executing()?.selected_texts().map_err(host_error)
    }

    fn replace_selections(&mut self, replacements: Vec<String>) -> Result<(), String> {
        self.executing()?
            .replace_selections(replacements)
            .map_err(host_error)
    }

    fn buffer_info(&mut self) -> Option<editor_bindings::BufferMetadata> {
        self.execution.as_ref()?.buffer_info()
    }

    fn document_metadata(&mut self) -> Option<editor_bindings::DocumentInfo> {
        self.execution.as_ref()?.document_metadata()
    }

    fn line(&mut self, index: u32) -> Result<String, String> {
        self.executing()?.line(index).map_err(host_error)
    }

    fn line_count(&mut self) -> Result<u32, String> {
        self.executing()?.line_count().map_err(host_error)
    }

    fn position_at(&mut self, offset: u32) -> Result<editor_bindings::Position, String> {
        self.executing()?.position_at(offset).map_err(host_error)
    }

    fn offset_at(&mut self, pos: editor_bindings::Position) -> Result<u32, String> {
        self.executing()?.offset_at(pos).map_err(host_error)
    }

    fn text(&mut self, span: editor_bindings::Range) -> Result<String, String> {
        self.executing()?.text(span).map_err(host_error)
    }

    fn word_at_cursor(&mut self) -> Result<String, String> {
        self.executing()?.word_at_cursor().map_err(host_error)
    }

    fn buffer_text(&mut self) -> Result<String, String> {
        self.executing()?.buffer_text().map_err(host_error)
    }

    fn message(&mut self, text: String) -> Result<(), String> {
        self.executing()?.message(text).map_err(host_error)
    }

    fn settings(&mut self) -> Result<String, String> {
        Ok(self.executing()?.settings())
    }

    fn workspace_root(&mut self) -> Result<String, String> {
        self.executing()?.workspace_root().map_err(host_error)
    }

    fn set_decorations(&mut self, items: Vec<editor_bindings::Decoration>) -> Result<(), String> {
        self.executing()?.set_decorations(items).map_err(host_error)
    }

    fn set_diagnostics(
        &mut self,
        findings: Vec<editor_bindings::Diagnostic>,
    ) -> Result<(), String> {
        self.executing()?
            .set_diagnostics(findings)
            .map_err(host_error)
    }
}

impl process::Host for PluginState {
    fn start_job(&mut self, argv: Vec<String>) -> Result<(), String> {
        let (program, args) = split_command(argv)?;
        self.executing()?
            .start_job(program, args)
            .map_err(host_error)
    }
    fn read_job(&mut self) -> Result<JobEvent, String> {
        self.executing()?.read_job().map_err(host_error)
    }
    fn stop_job(&mut self) {
        if let Ok(exec) = self.executing() {
            exec.reader = None;
        }
    }
    fn progress(&mut self, message: String) -> Result<(), String> {
        self.executing()?.progress(message).map_err(host_error)
    }

    fn run(&mut self, argv: Vec<String>) -> Result<ProcessOutput, String> {
        self.run_with_options(
            argv,
            ProcessOptions {
                stdout: OutputMode::Capture,
                stderr: OutputMode::Capture,
            },
        )
    }

    fn run_with_options(
        &mut self,
        argv: Vec<String>,
        options: ProcessOptions,
    ) -> Result<ProcessOutput, String> {
        let (program, args) = split_command(argv)?;
        self.executing()?
            .run_process(program, args, options)
            .map_err(host_error)
    }

    fn spawn(&mut self, argv: Vec<String>) -> Result<(), String> {
        let (program, args) = split_command(argv)?;
        self.executing()?.spawn(program, args).map_err(host_error)
    }
}

fn split_command(argv: Vec<String>) -> Result<(String, Vec<String>), String> {
    let mut args = argv.into_iter();
    let program = args.next().ok_or("expected an executable name")?;
    Ok((program, args.collect()))
}

impl syntax::Host for PluginState {
    fn tag_at_cursor(
        &mut self,
        kind: String,
        name_pattern: String,
    ) -> Result<Option<SyntaxTag>, String> {
        self.executing()?
            .tag_at_cursor(&kind, &name_pattern)
            .map_err(host_error)
    }

    fn syntax_path(&mut self, offset: u32) -> Result<Vec<SyntaxNode>, String> {
        self.executing()?
            .syntax_path(offset as usize)
            .map_err(host_error)
    }
}

impl ui::Host for PluginState {
    fn request_prompt(&mut self, request: ui::PromptRequest) -> Result<(), String> {
        self.executing()?
            .request_prompt(request)
            .map_err(host_error)
    }

    fn picker_layout(&mut self, columns: Vec<String>, preview: bool) -> Result<(), String> {
        self.executing()?.output.layout =
            crate::picker::Layout::new(columns, preview).map_err(host_error)?;
        Ok(())
    }
    fn describe_row(&mut self, id: String, options: ui::RowOptions) -> Result<(), String> {
        self.executing()?
            .output
            .rows
            .add(id, options)
            .map_err(host_error)
    }
    fn page_index(&mut self) -> u32 {
        self.page
    }
    fn more_results(&mut self) {
        if let Ok(exec) = self.executing() {
            exec.output.rows.more = true;
        }
    }

    fn open_picker(&mut self, spec: ui::PickerSpec) -> Result<(), String> {
        self.executing()?.open_picker(spec).map_err(host_error)
    }
}

/// Compare the component model's compatibility tracks, e.g. 0.1 for 0.1.1.
/// Wasmtime still checks the actual types when linking.
fn check_api_version(version: &str) -> Result<()> {
    use wasmparser::names::split_canonical_version;

    let (supported, _) = split_canonical_version(API_VERSION).expect("valid WIT package version");
    anyhow::ensure!(
        split_canonical_version(version).is_some_and(|(track, _)| track == supported),
        "incompatible plugin API {version}. This Mitos build supports API {API_VERSION}. \
         Install a compatible release or rebuild with mitos-plugin {API_VERSION} \
         or the matching WIT file."
    );
    Ok(())
}

impl Runtime {
    /// Compile and validate the component before running any guest code.
    pub(super) fn compile(engine: &Engine, bytes: &[u8]) -> Result<Component> {
        let component = Component::from_binary(engine, bytes)?;
        let ty = component.component_type();
        for (name, _) in ty.imports(engine).chain(ty.exports(engine)) {
            if let Some(interface) = name.strip_prefix("mitos:plugin/") {
                let (_, version) = interface.split_once('@').with_context(|| {
                    format!(
                        "unversioned {name} interface. Rebuild the plugin for API {API_VERSION}."
                    )
                })?;
                check_api_version(version)?;
            }
        }
        Ok(component)
    }

    /// Create a fresh instance, including after a trap, from the same compiled code.
    pub(super) fn initialize(component: &Component, id: &str) -> Result<(Self, Registrations)> {
        let engine = component.engine();
        let mut store = Store::new(
            engine,
            PluginState {
                page: 0,
                storage: crate::storage::Storage::new(loader::state_dir().join("plugins"), id),
                limits: StoreLimitsBuilder::new()
                    .memory_size(MEMORY_LIMIT)
                    .memories(2)
                    .tables(2)
                    .table_elements(1024)
                    .instances(16)
                    .build(),
                registration: None,
                execution: None,
            },
        );
        store.limiter(|state| &mut state.limits);
        store.set_fuel(FUEL)?;

        let mut linker = Linker::new(engine);
        Plugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)?;
        let plugin = Plugin::instantiate(&mut store, component, &linker)
            .map_err(anyhow::Error::from)
            .with_context(|| {
                format!(
                    "could not load plugin for API {API_VERSION}. \
                     Check the plugin's bindings and rebuild with the matching SDK or WIT file."
                )
            })?;
        let mut runtime = Self { store, plugin };
        let registrations = runtime.setup()?;
        Ok((runtime, registrations))
    }

    fn setup(&mut self) -> Result<Registrations> {
        self.store.set_fuel(FUEL)?;
        self.store.data_mut().registration = Some(Registrations::default());
        let result = self
            .plugin
            .mitos_plugin_callbacks()
            .call_setup(&mut self.store);
        let pending = self
            .store
            .data_mut()
            .registration
            .take()
            .expect("registration is active during setup");
        result
            .map_err(anyhow::Error::from)
            .context("setting up plugin commands and hooks")?;
        pending.finish()
    }

    /// Return staged editor effects only when the command or hook succeeds.
    pub(crate) fn execute(
        &mut self,
        name: &str,
        args: &[String],
        options: &CommandOptions,
        event: Option<PluginEvent>,
        context: ExecutionContext,
    ) -> wasmtime::Result<Result<CommandOutput, String>> {
        let (result, execution) = self.invoke(context, event, |plugin, store| {
            let callbacks = plugin.mitos_plugin_callbacks();
            if let Some(event) = event {
                let event = match event {
                    PluginEvent::PostSave => catalog_bindings::Event::PostSave,
                    PluginEvent::WorkspaceOpen
                    | PluginEvent::WorkspaceClose
                    | PluginEvent::ConfigChange => catalog_bindings::Event::WorkspaceOpen,
                    _ => catalog_bindings::Event::DocumentOpen,
                };
                callbacks.call_handle_event(store, name, event)
            } else {
                callbacks.call_run_command(store, name, args, options)
            }
        })?;
        Ok(result.map(|()| execution.finish()))
    }

    pub fn provide(
        &mut self,
        provider: &crate::Provider,
        offset: Option<u32>,
        context: ExecutionContext,
    ) -> wasmtime::Result<Result<crate::ProviderOutput, String>> {
        let at = match offset
            .map(|offset| Execution::snapshot_position(&context, offset))
            .transpose()
        {
            Ok(pos) => pos,
            Err(error) => return Ok(Err(host_error(error))),
        };
        let (result, execution) = self.invoke(context, None, |plugin, store| {
            plugin
                .mitos_plugin_callbacks()
                .call_provide(store, provider.slot, at)
        })?;
        Ok(result.and_then(|data| {
            execution
                .validate_provider(provider.kind, data)
                .map_err(host_error)
        }))
    }

    pub fn search_picker(
        &mut self,
        spec: &ui::Provider,
        query: &str,
        page: u32,
        context: ExecutionContext,
    ) -> wasmtime::Result<Result<crate::picker::Page, String>> {
        self.store.data_mut().page = page;
        self.invoke(context, None, |plugin, store| {
            plugin
                .mitos_plugin_callbacks()
                .call_search_picker(store, &spec.name, &spec.args, query)
        })
        .map(|(result, exec)| result.map(|items| (items, exec.finish().rows)))
    }

    pub fn accept_picker(
        &mut self,
        spec: &ui::Provider,
        id: &str,
        context: ExecutionContext,
    ) -> wasmtime::Result<Result<Option<ui::PickerAction>, String>> {
        self.invoke(context, None, |plugin, store| {
            plugin
                .mitos_plugin_callbacks()
                .call_accept_picker(store, &spec.name, &spec.args, id)
        })
        .map(|(result, _)| result)
    }

    /// Refill the guest's instruction budget and clear the context even when the guest traps.
    fn invoke<T>(
        &mut self,
        context: ExecutionContext,
        event: Option<PluginEvent>,
        run: impl FnOnce(&Plugin, &mut Store<PluginState>) -> wasmtime::Result<T>,
    ) -> wasmtime::Result<(T, Execution)> {
        self.store.set_fuel(FUEL)?;
        self.store.data_mut().execution = Some(Execution::new(context, event));
        let result = run(&self.plugin, &mut self.store);
        let execution = self
            .store
            .data_mut()
            .execution
            .take()
            .expect("editor context is active while a handler runs");
        Ok((result?, execution))
    }
}
