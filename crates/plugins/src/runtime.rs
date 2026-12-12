use std::collections::BTreeMap;

use anyhow::{Context as _, Result};
use wasmtime::{
    component::{Component, HasSelf, Linker},
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder,
};

use crate::{
    catalog::{Catalog, Registration},
    Command, ToolContext,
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
use tool::mitos::plugin::tool_host;
use tool::{exports::mitos::plugin::tool_commands::Report, ToolPlugin};
pub use tool_host::ProcessOutput;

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
    tool: Option<ToolContext>,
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

impl tool_host::Host for PluginState {
    fn run_process(&mut self, program: String, args: Vec<String>) -> Result<ProcessOutput, String> {
        self.tool
            .as_ref()
            .ok_or("processes can only be run from a tool command".to_owned())?
            .run_process(program, args)
            .map_err(|error| format!("{error:#}"))
    }

    fn find_runnable(
        &mut self,
        kind: String,
        name_pattern: String,
    ) -> Result<Option<String>, String> {
        self.tool
            .as_ref()
            .ok_or("runnables are only available to tool commands".to_owned())?
            .find_runnable(&kind, &name_pattern)
            .map_err(|error| format!("{error:#}"))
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
                tool: None,
            },
        );
        store.limiter(|state| &mut state.limits);
        store.set_fuel(FUEL)?;

        let mut linker = Linker::new(engine);
        registration::RegistrationPlugin::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| {
            state
        })?;
        tool_host::add_to_linker::<_, HasSelf<_>>(&mut linker, |state| state)?;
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
            .any(|command| !command.tool && !command.buffer)
        {
            Plugin::new(&mut self.store, &self.instance)
                .map_err(anyhow::Error::from)
                .context("missing or invalid commands export")?;
        }
        if commands.values().any(|command| command.tool) {
            ToolPlugin::new(&mut self.store, &self.instance)
                .map_err(anyhow::Error::from)
                .context("missing or invalid tool-commands export")?;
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

    pub(crate) fn run_tool(
        &mut self,
        name: &str,
        args: &[String],
        context: ToolContext,
    ) -> wasmtime::Result<std::result::Result<Report, String>> {
        self.store.set_fuel(FUEL)?;
        let tool = ToolPlugin::new(&mut self.store, &self.instance)?;
        self.store.data_mut().tool = Some(context);
        let result = tool
            .mitos_plugin_tool_commands()
            .call_run(&mut self.store, name, args);
        self.store.data_mut().tool = None;
        result
    }
}
