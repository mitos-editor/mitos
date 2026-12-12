use std::collections::BTreeMap;

use anyhow::{Context as _, Result};
use wasmtime::{
    component::{Component, HasSelf, Linker},
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder,
};

use crate::{
    catalog::{Catalog, Registration},
    Command,
};

mod registration {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "registration-plugin",
        imports: { default: trappable },
    });
}
pub(super) use registration::mitos::plugin::command_registry as catalog_bindings;

wasmtime::component::bindgen!({ path: "wit", world: "plugin" });
mod buffer {
    wasmtime::component::bindgen!({ path: "wit", world: "buffer-plugin" });
}
mod tool {
    wasmtime::component::bindgen!({
        path: "wit",
        world: "tool-plugin",
        with: { "mitos:plugin/diagnostics": super::buffer::mitos::plugin::diagnostics },
    });
}

#[cfg(test)]
pub(crate) use buffer::exports::mitos::plugin::buffer_commands::Edit;
pub use buffer::exports::mitos::plugin::buffer_commands::{
    DocumentEvent, Snapshot as BufferSnapshot,
};
pub(crate) use buffer::exports::mitos::plugin::buffer_commands::{
    EditBatch, Request as BufferRequest, Response as BufferResponse,
};
pub use buffer::mitos::plugin::diagnostics::Severity;
pub(crate) use buffer::mitos::plugin::diagnostics::{Batch, Location};
use buffer::BufferPlugin;
pub(crate) use exports::mitos::plugin::commands::{Request, Response};
pub use tool::exports::mitos::plugin::tool_results::ProcessOutput;
use tool::{exports::mitos::plugin::tool_results::Report, ToolPlugin};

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
}

impl PluginState {
    fn registering(&mut self) -> wasmtime::Result<&mut Registration> {
        self.registration.as_mut().ok_or_else(|| {
            wasmtime::format_err!("plugin commands can only be registered during registration")
        })
    }
}

impl catalog_bindings::Host for PluginState {
    fn register_command(&mut self, spec: catalog_bindings::Command) -> wasmtime::Result<()> {
        self.registering()?
            .register(spec)
            .map_err(|error| wasmtime::format_err!("{error:#}"))
    }
}

impl Runtime {
    pub(super) fn instantiate(engine: &Engine, bytes: &[u8]) -> Result<Self> {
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
            },
        );
        store.limiter(|state| &mut state.limits);
        store.set_fuel(FUEL)?;

        let mut linker = Linker::new(engine);
        registration::RegistrationPlugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| {
            state
        })?;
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

    pub(super) fn register_commands(&mut self, bytes: &[u8]) -> Result<Catalog> {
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
            .context("registering plugin commands")?;
        let catalog = pending.finish(bytes)?;
        self.validate(&catalog.commands)?;
        catalog.encode()?;
        Ok(catalog)
    }

    fn validate(&mut self, commands: &BTreeMap<String, Command>) -> Result<()> {
        if commands
            .values()
            .any(|command| command.process.is_none() && !command.buffer)
        {
            Plugin::new(&mut self.store, &self.instance)
                .map_err(anyhow::Error::from)
                .context("missing or invalid commands export")?;
        }
        if commands.values().any(|command| command.process.is_some()) {
            ToolPlugin::new(&mut self.store, &self.instance)
                .map_err(anyhow::Error::from)
                .context("missing or invalid tool-results export")?;
        }
        if commands.values().any(|command| command.buffer) {
            BufferPlugin::new(&mut self.store, &self.instance)
                .map_err(anyhow::Error::from)
                .context("missing or invalid buffer-commands export")?;
        }
        Ok(())
    }

    pub(crate) fn run_buffer(
        &mut self,
        input: &BufferRequest,
    ) -> wasmtime::Result<std::result::Result<BufferResponse, String>> {
        self.store.set_fuel(FUEL)?;
        BufferPlugin::new(&mut self.store, &self.instance)?
            .mitos_plugin_buffer_commands()
            .call_run(&mut self.store, input)
    }

    pub(crate) fn run(
        &mut self,
        input: &Request,
    ) -> wasmtime::Result<std::result::Result<Response, String>> {
        self.store.set_fuel(FUEL)?;
        Plugin::new(&mut self.store, &self.instance)?
            .mitos_plugin_commands()
            .call_run(&mut self.store, input)
    }

    pub(crate) fn analyze(
        &mut self,
        name: &str,
        output: &ProcessOutput,
    ) -> wasmtime::Result<std::result::Result<Report, String>> {
        self.store.set_fuel(FUEL)?;
        ToolPlugin::new(&mut self.store, &self.instance)?
            .mitos_plugin_tool_results()
            .call_analyze(&mut self.store, name, output)
    }
}
