//! Link the component's WIT imports and expose only the context for the current phase.

use anyhow::{Context as _, Result};
use wasmtime::{
    component::{Component, HasSelf, Instance, Linker},
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder,
};

use crate::{
    context::{Callback, Execution},
    registrations::Registrations,
    CommandOutput, ExecutionContext, PluginEvent, API_VERSION,
};

wasmtime::component::bindgen!({
    path: "../plugin-sdk/wit",
    world: "motion-plugin",
    imports: {
        "mitos:plugin/registry.register-command": trappable,
        "mitos:plugin/registry.register-provider": trappable,
        "mitos:plugin/registry.register-hook": trappable,
        "mitos:plugin/registry.register-motion": trappable,
    },
});

pub(super) use callbacks::Contribution;
pub use callbacks::{CodeAction, CodeLens, CommandOptions, CompletionItem};
pub use editor_bindings::{Range as TextRange, Severity};
use exports::mitos::plugin::{callbacks, motions};
pub use motions::{Edge, Key, LineMotion, Outcome, Viewport};
pub use syntax::{SyntaxNode, SyntaxTag};

pub(super) use mitos::plugin::editor as editor_bindings;
pub use mitos::plugin::registry as catalog_bindings;
pub(super) use mitos::plugin::ui;
use mitos::plugin::{process, syntax};
pub use process::{JobEvent, OutputMode, ProcessOptions, ProcessOutput, WorkingDirectory};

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
    callbacks: callbacks::Guest,
    motions: Option<motions::Guest>,
}

struct PluginState {
    storage: crate::storage::Storage,
    limits: StoreLimits,
    phase: Phase,
}

// Keep the callback context inline in the reusable store to avoid allocating on every call.
#[expect(clippy::large_enum_variant)]
#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Registering(Registrations),
    Executing(Execution),
}

impl PluginState {
    fn registering(&mut self) -> wasmtime::Result<&mut Registrations> {
        match &mut self.phase {
            Phase::Registering(registrations) => Ok(registrations),
            _ => Err(wasmtime::format_err!(
                "plugin commands and hooks can only be registered during setup"
            )),
        }
    }

    fn executing(&mut self) -> Result<&mut Execution, String> {
        match &mut self.phase {
            Phase::Executing(execution) => Ok(execution),
            _ => Err("editor context is only available during a callback".into()),
        }
    }
}

impl catalog_bindings::Host for PluginState {
    fn register_provider(
        &mut self,
        slot: u32,
        language: String,
        kind: catalog_bindings::ProviderKind,
    ) -> wasmtime::Result<()> {
        self.registering()?
            .provider(slot, language, kind)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
    }

    fn register_command(&mut self, spec: catalog_bindings::Command) -> wasmtime::Result<()> {
        self.registering()?
            .register(spec)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
    }

    fn register_motion(&mut self, spec: catalog_bindings::Motion) -> wasmtime::Result<()> {
        self.registering()?
            .register_motion(spec)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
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
        let execution = self.executing()?;
        execution.check_write().map_err(host_error)?;
        let workspace = execution.workspace_root().ok();
        self.storage
            .set(scope, workspace.as_deref(), key, value)
            .map_err(host_error)
    }
    fn mode(&mut self) -> Option<String> {
        self.executing().ok()?.mode()
    }

    fn has_selection(&mut self) -> bool {
        self.executing()
            .is_ok_and(|execution| execution.has_selection())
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

    fn document_metadata(&mut self) -> Option<editor_bindings::DocumentInfo> {
        self.executing().ok()?.document_metadata()
    }

    fn line(&mut self, index: u32) -> Result<String, String> {
        self.executing()?.line(index).map_err(host_error)
    }

    fn document_range(&mut self) -> Result<TextRange, String> {
        self.executing()?.document_range().map_err(host_error)
    }

    fn line_range(&mut self, index: u32) -> Result<TextRange, String> {
        self.executing()?.line_range(index).map_err(host_error)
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

    fn document_text(&mut self) -> Result<String, String> {
        self.executing()?.buffer_text().map_err(host_error)
    }

    fn set_statusline(&mut self, text: String) -> Result<(), String> {
        self.executing()?.set_statusline(text).map_err(host_error)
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

    fn refresh_providers(&mut self) -> Result<(), String> {
        self.executing()?.refresh_providers().map_err(host_error)
    }

    fn set_decorations(
        &mut self,
        layer: u8,
        items: Vec<editor_bindings::Decoration>,
    ) -> Result<(), String> {
        self.executing()?
            .set_decorations(layer, items)
            .map_err(host_error)
    }

    fn set_group_diagnostics(
        &mut self,
        group: u8,
        findings: Vec<editor_bindings::Diagnostic>,
    ) -> Result<(), String> {
        self.executing()?
            .set_diagnostics(Some(group), findings)
            .map_err(host_error)
    }

    fn set_diagnostics(
        &mut self,
        findings: Vec<editor_bindings::Diagnostic>,
    ) -> Result<(), String> {
        self.executing()?
            .set_diagnostics(None, findings)
            .map_err(host_error)
    }
}

impl process::Host for PluginState {
    fn executable_exists(&mut self, name: String) -> Result<bool, String> {
        self.executing()?
            .executable_exists(&name)
            .map_err(host_error)
    }

    fn temporary_file(&mut self) -> Result<String, String> {
        self.executing()?.temporary_file().map_err(host_error)
    }

    fn read_temporary_file(&mut self, path: String) -> Result<String, String> {
        self.executing()?
            .read_temporary_file(&path)
            .map_err(host_error)
    }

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

    fn run(&mut self, argv: Vec<String>, options: ProcessOptions) -> Result<ProcessOutput, String> {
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
    fn available(&mut self) -> bool {
        self.executing()
            .is_ok_and(|execution| execution.has_syntax())
    }

    fn tag_at_cursor(
        &mut self,
        kind: String,
        name_pattern: String,
    ) -> Result<Option<SyntaxTag>, String> {
        self.executing()?
            .tag_at_cursor(&kind, &name_pattern)
            .map_err(host_error)
    }

    fn nodes(&mut self, kind: String, span: TextRange) -> Result<Vec<SyntaxNode>, String> {
        self.executing()?.nodes(&kind, span).map_err(host_error)
    }

    fn syntax_path(&mut self, offset: u32) -> Result<Vec<SyntaxNode>, String> {
        self.executing()?
            .syntax_path(offset as usize)
            .map_err(host_error)
    }
}

impl ui::Host for PluginState {
    fn set_quicklist(&mut self, files: Vec<ui::FileTarget>) -> Result<(), String> {
        self.executing()?.set_quicklist(files).map_err(host_error)
    }

    fn request_prompt(&mut self, request: ui::PromptRequest) -> Result<(), String> {
        self.executing()?
            .request_prompt(request)
            .map_err(host_error)
    }

    fn preview_text(&mut self, text: String) -> Result<(), String> {
        self.executing()?.set_preview_text(text).map_err(host_error)
    }

    fn open_picker_with_options(
        &mut self,
        spec: ui::PickerSpec,
        options: ui::PickerOptions,
    ) -> Result<(), String> {
        self.executing()?
            .open_picker_with_options(spec, options)
            .map_err(host_error)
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
                storage: crate::storage::Storage::new(loader::state_dir().join("plugins"), id),
                limits: StoreLimitsBuilder::new()
                    .memory_size(MEMORY_LIMIT)
                    .memories(2)
                    .tables(2)
                    .table_elements(1024)
                    .instances(16)
                    .build(),
                phase: Phase::Idle,
            },
        );
        store.limiter(|state| &mut state.limits);
        store.set_fuel(FUEL)?;

        let (instance, callbacks) = Self::instantiate(&mut store, component)
            .map_err(anyhow::Error::from)
            .with_context(|| {
                format!(
                    "could not load plugin for API {API_VERSION}. \
                     Check the plugin's bindings and rebuild with the matching SDK or WIT file."
                )
            })?;
        store.set_fuel(FUEL)?;
        store.data_mut().phase = Phase::Registering(Registrations::default());
        let result = callbacks.call_setup(&mut store);
        let Phase::Registering(pending) = std::mem::take(&mut store.data_mut().phase) else {
            unreachable!("registration is active during setup");
        };
        result
            .map_err(anyhow::Error::from)
            .context("setting up plugin")?;
        let registrations = pending.finish()?;

        // Components without interactive motions only need the base callbacks.
        let motions = if registrations
            .commands
            .values()
            .any(|command| command.motion.is_some())
        {
            Some(
                motions::GuestIndices::new(&instance.instance_pre(&store))
                    .and_then(|indices| indices.load(&mut store, &instance))
                    .map_err(anyhow::Error::from)
                    .context("missing or invalid motions export")?,
            )
        } else {
            None
        };
        Ok((
            Self {
                store,
                callbacks,
                motions,
            },
            registrations,
        ))
    }

    fn instantiate(
        store: &mut Store<PluginState>,
        component: &Component,
    ) -> wasmtime::Result<(Instance, callbacks::Guest)> {
        let mut linker = Linker::new(store.engine());
        MotionPlugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)?;
        let pre = linker.instantiate_pre(component)?;
        let instance = pre.instantiate(&mut *store)?;
        let callbacks = callbacks::GuestIndices::new(&pre)?.load(store, &instance)?;
        Ok((instance, callbacks))
    }

    pub(crate) fn step(
        &mut self,
        name: &str,
        view: &Viewport,
        query: &str,
        key: Key,
    ) -> wasmtime::Result<Result<Outcome, String>> {
        self.store.set_fuel(FUEL)?;
        let motions = self
            .motions
            .as_ref()
            .ok_or_else(|| wasmtime::format_err!("plugin has no motions"))?;
        motions.call_step(&mut self.store, name, view, query, key)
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
        let (result, execution) = self.invoke(
            context,
            event.map_or(Callback::Command, Callback::Hook),
            |callbacks, store| {
                if let Some(event) = event {
                    callbacks.call_handle_event(store, name, event)
                } else {
                    callbacks.call_run_command(store, name, args, options)
                }
            },
        )?;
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
        let (result, execution) = self.invoke(context, Callback::Query, |callbacks, store| {
            callbacks.call_provide(store, provider.slot, at)
        })?;
        Ok(result.and_then(|data| {
            execution
                .validate_provider(provider.kind, data)
                .map_err(host_error)
        }))
    }

    pub fn respond(
        &mut self,
        handler: u32,
        value: &str,
        context: ExecutionContext,
    ) -> wasmtime::Result<Result<CommandOutput, String>> {
        let (result, execution) = self.invoke(context, Callback::Command, |callbacks, store| {
            callbacks.call_respond(store, handler, value)
        })?;
        Ok(result.map(|()| execution.finish()))
    }

    pub fn complete(
        &mut self,
        provider: &str,
        input: &str,
        context: ExecutionContext,
    ) -> wasmtime::Result<Result<Vec<String>, String>> {
        self.invoke(context, Callback::Query, |callbacks, store| {
            callbacks.call_complete(store, provider, input)
        })
        .map(|(values, _)| values)
    }

    /// Reuse the private response transport with a preview-only execution context.
    pub fn preview(
        &mut self,
        handler: u32,
        id: &str,
        context: ExecutionContext,
    ) -> wasmtime::Result<Result<String, String>> {
        let (result, execution) = self.invoke(context, Callback::Preview, |callbacks, store| {
            callbacks.call_respond(store, handler, id)
        })?;
        Ok(result.and_then(|()| {
            execution
                .preview_text
                .ok_or_else(|| "missing preview result".into())
        }))
    }

    pub fn search_picker(
        &mut self,
        spec: &ui::Provider,
        query: &str,
        page: u32,
        context: ExecutionContext,
    ) -> wasmtime::Result<Result<ui::Page, String>> {
        self.invoke(context, Callback::Picker, |callbacks, store| {
            callbacks.call_search_picker(store, &spec.name, &spec.args, query, page)
        })
        .map(|(result, _)| result)
    }

    pub fn accept_picker(
        &mut self,
        spec: &ui::Provider,
        id: &str,
        context: ExecutionContext,
    ) -> wasmtime::Result<Result<Option<ui::PickerAction>, String>> {
        self.invoke(context, Callback::Picker, |callbacks, store| {
            callbacks.call_accept_picker(store, &spec.name, &spec.args, id)
        })
        .map(|(result, _)| result)
    }

    /// Refill the guest's instruction budget and clear the context even when the guest traps.
    fn invoke<T>(
        &mut self,
        context: ExecutionContext,
        callback: Callback,
        run: impl FnOnce(&callbacks::Guest, &mut Store<PluginState>) -> wasmtime::Result<T>,
    ) -> wasmtime::Result<(T, Execution)> {
        self.store.set_fuel(FUEL)?;
        self.store.data_mut().phase = Phase::Executing(Execution::new(context, callback));
        let result = run(&self.callbacks, &mut self.store);
        let Phase::Executing(execution) = std::mem::take(&mut self.store.data_mut().phase) else {
            unreachable!("editor context is active while a handler runs");
        };
        Ok((result?, execution))
    }
}
