use anyhow::{Context as _, Result};
use wasmtime::{
    component::{Component, HasSelf, Linker},
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder,
};

use crate::{
    catalog::{Registration, Registrations},
    context::Execution,
    CommandOutput, ExecutionContext, PluginEvent,
};

mod registration {
    wasmtime::component::bindgen!({
        path: "../plugin-sdk/wit",
        world: "registration-plugin",
        imports: { default: trappable },
    });
}
pub use registration::mitos::plugin::registry as catalog_bindings;

wasmtime::component::bindgen!({ path: "../plugin-sdk/wit", world: "plugin" });
mod hooks {
    wasmtime::component::bindgen!({
        path: "../plugin-sdk/wit",
        world: "hook-plugin",
        with: { "mitos:plugin/registry": super::catalog_bindings },
    });
}

mod motion {
    wasmtime::component::bindgen!({
        path: "../plugin-sdk/wit",
        world: "motion-plugin",
        imports: { default: trappable },
    });
}
pub use motion::exports::mitos::plugin::motions::{Edge, Key, LineMotion, Outcome, Viewport};
pub(super) use motion::mitos::plugin::motion_registry as motion_registry_bindings;

pub use editor_bindings::Severity;
pub(super) use mitos::plugin::editor as editor_bindings;
use mitos::plugin::{process, syntax};
pub use process::ProcessOutput;

const FUEL: u64 = 10_000_000;
const MEMORY_LIMIT: usize = 16 * 1024 * 1024;

pub(crate) fn engine() -> Result<Engine> {
    let mut config = Config::new();
    config.consume_fuel(true).max_wasm_stack(512 * 1024);
    #[cfg(target_os = "macos")]
    config.macos_use_mach_ports(false);
    Ok(Engine::new(&config)?)
}

pub(crate) struct Runtime {
    store: Store<PluginState>,
    instance: wasmtime::component::Instance,
    registration: registration::RegistrationPlugin,
}

struct PluginState {
    limits: StoreLimits,
    registration: Option<Registration>,
    execution: Option<Execution>,
}

impl PluginState {
    fn registering(&mut self) -> wasmtime::Result<&mut Registration> {
        self.registration.as_mut().ok_or_else(|| {
            wasmtime::format_err!(
                "plugin commands and hooks can only be registered during registration"
            )
        })
    }

    fn executing(&mut self) -> Result<&mut Execution, String> {
        self.execution
            .as_mut()
            .ok_or_else(|| "editor context is only available during a command or hook".into())
    }
}

impl catalog_bindings::Host for PluginState {
    fn register_command(&mut self, spec: catalog_bindings::Command) -> wasmtime::Result<()> {
        self.registering()?
            .register(spec)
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
    fn selections(&mut self) -> Result<Vec<String>, String> {
        self.executing()?.selections().map_err(host_error)
    }

    fn replace_selection(&mut self, index: u32, text: String) -> Result<(), String> {
        self.executing()?
            .replace_selection(index as usize, text)
            .map_err(host_error)
    }

    fn buffer(&mut self) -> Result<editor_bindings::BufferSnapshot, String> {
        self.executing()?.buffer().map_err(host_error)
    }

    fn message(&mut self, text: String) -> Result<(), String> {
        self.executing()?.message(text).map_err(host_error)
    }

    fn workspace_root(&mut self) -> Result<String, String> {
        self.executing()?.workspace_root().map_err(host_error)
    }

    fn clear_diagnostics(&mut self) -> Result<(), String> {
        self.executing()?.clear_diagnostics();
        Ok(())
    }

    fn report_diagnostic(&mut self, finding: editor_bindings::Diagnostic) -> Result<(), String> {
        self.executing()?
            .report_diagnostic(finding)
            .map_err(host_error)
    }
}

impl process::Host for PluginState {
    fn run(&mut self, program: String, args: Vec<String>) -> Result<ProcessOutput, String> {
        self.executing()?
            .run_process(program, args)
            .map_err(host_error)
    }

    fn spawn(&mut self, program: String, args: Vec<String>) -> Result<(), String> {
        self.executing()?.spawn(program, args).map_err(host_error)
    }
}

impl syntax::Host for PluginState {
    fn find_runnable(
        &mut self,
        kind: String,
        name_pattern: String,
    ) -> Result<Option<String>, String> {
        self.executing()?
            .context
            .tools
            .find_runnable(&kind, &name_pattern)
            .map_err(host_error)
    }
}

impl motion_registry_bindings::Host for PluginState {
    fn register_motion(&mut self, spec: motion_registry_bindings::Motion) -> wasmtime::Result<()> {
        self.registering()?
            .register_motion(spec)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
    }
}

impl Runtime {
    pub(super) fn initialize(engine: &Engine, bytes: &[u8]) -> Result<(Self, Registrations)> {
        let mut runtime = Self::instantiate(engine, bytes)?;
        let registrations = runtime.register()?;
        runtime.validate(&registrations)?;
        Ok((runtime, registrations))
    }

    fn instantiate(engine: &Engine, bytes: &[u8]) -> Result<Self> {
        let component = Component::from_binary(engine, bytes)?;
        let mut store = Store::new(
            engine,
            PluginState {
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
        registration::RegistrationPlugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| {
            state
        })?;
        editor_bindings::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)?;
        process::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)?;
        syntax::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)?;
        motion_registry_bindings::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)?;
        let instance = linker.instantiate(&mut store, &component)?;
        let registration = registration::RegistrationPlugin::new(&mut store, &instance)
            .map_err(anyhow::Error::from)
            .context("missing or invalid registration export")?;
        Ok(Self {
            store,
            instance,
            registration,
        })
    }

    fn register(&mut self) -> Result<Registrations> {
        self.store.set_fuel(FUEL)?;
        self.store.data_mut().registration = Some(Registration::default());
        let result = self
            .registration
            .mitos_plugin_registration()
            .call_register(&mut self.store);
        let pending = self
            .store
            .data_mut()
            .registration
            .take()
            .expect("registration is active while the hook runs");
        result
            .map_err(anyhow::Error::from)
            .context("registering plugin commands and hooks")?;
        pending.finish()
    }

    fn validate(&mut self, registrations: &Registrations) -> Result<()> {
        if registrations
            .commands
            .values()
            .any(|command| command.motion.is_none())
        {
            Plugin::new(&mut self.store, &self.instance)
                .map_err(anyhow::Error::from)
                .context("missing or invalid commands export")?;
        }
        if !registrations.hooks.is_empty() {
            hooks::HookPlugin::new(&mut self.store, &self.instance)
                .map_err(anyhow::Error::from)
                .context("missing or invalid hooks export")?;
        }
        if registrations
            .commands
            .values()
            .any(|command| command.motion.is_some())
        {
            motion::MotionPlugin::new(&mut self.store, &self.instance)
                .map_err(anyhow::Error::from)
                .context("missing or invalid motions export")?;
        }
        Ok(())
    }

    pub(crate) fn execute(
        &mut self,
        name: &str,
        args: &[String],
        event: Option<PluginEvent>,
        context: ExecutionContext,
    ) -> wasmtime::Result<Result<CommandOutput, String>> {
        self.store.set_fuel(FUEL)?;
        self.store.data_mut().execution = Some(Execution::new(context, event));
        let result = if let Some(event) = event {
            let event = match event {
                PluginEvent::DocumentOpen => catalog_bindings::Event::DocumentOpen,
                PluginEvent::PostSave => catalog_bindings::Event::PostSave,
                PluginEvent::WorkspaceOpen => catalog_bindings::Event::WorkspaceOpen,
            };
            hooks::HookPlugin::new(&mut self.store, &self.instance).and_then(|plugin| {
                plugin
                    .mitos_plugin_hooks()
                    .call_handle(&mut self.store, name, event)
            })
        } else {
            Plugin::new(&mut self.store, &self.instance).and_then(|plugin| {
                plugin
                    .mitos_plugin_commands()
                    .call_run(&mut self.store, name, args)
            })
        };
        let execution = self
            .store
            .data_mut()
            .execution
            .take()
            .expect("editor context is active while a handler runs");
        Ok(result?.map(|()| execution.finish()))
    }
    pub(crate) fn step(
        &mut self,
        name: &str,
        view: &Viewport,
        query: &str,
        key: Key,
    ) -> wasmtime::Result<std::result::Result<Outcome, String>> {
        self.store.set_fuel(FUEL)?;
        motion::MotionPlugin::new(&mut self.store, &self.instance)?
            .mitos_plugin_motions()
            .call_step(&mut self.store, name, view, query, key)
    }
}
