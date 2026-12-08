use std::path::Path;

use anyhow::{Context as _, Result};
use wasmtime::{
    component::{Component, Linker},
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder,
};

use crate::{manifest::PackageManifest, read_component};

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
mod motion {
    wasmtime::component::bindgen!({ path: "wit", world: "motion-plugin" });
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
pub use motion::exports::mitos::plugin::motions::{Edge, Key, LineMotion, Outcome, Viewport};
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
    store: Store<StoreLimits>,
    instance: wasmtime::component::Instance,
}

impl Runtime {
    pub(crate) fn load(engine: &Engine, path: &Path) -> Result<Self> {
        read_component(path)
            .and_then(|bytes| Self::instantiate(engine, &bytes))
            .with_context(|| format!("loading {}", path.display()))
    }

    pub(super) fn instantiate(engine: &Engine, bytes: &[u8]) -> Result<Self> {
        let component = Component::from_binary(engine, bytes)?;
        let mut store = Store::new(
            engine,
            StoreLimitsBuilder::new()
                .memory_size(MEMORY_LIMIT)
                .memories(2)
                .tables(2)
                .table_elements(1024)
                .instances(16)
                .build(),
        );
        store.limiter(|limits| limits);
        store.set_fuel(FUEL)?;

        // The v1 command world exports one interface and receives only owned inputs.
        let linker = Linker::new(engine);
        let instance = linker.instantiate(&mut store, &component)?;
        Ok(Self { store, instance })
    }

    pub(super) fn validate(&mut self, manifest: &PackageManifest) -> Result<()> {
        if manifest
            .commands
            .values()
            .any(|command| command.process.is_none() && !command.buffer && command.motion.is_none())
        {
            Plugin::new(&mut self.store, &self.instance)
                .map_err(anyhow::Error::from)
                .context("missing or invalid commands export")?;
        }
        if manifest
            .commands
            .values()
            .any(|command| command.process.is_some())
        {
            ToolPlugin::new(&mut self.store, &self.instance)
                .map_err(anyhow::Error::from)
                .context("missing or invalid tool-results export")?;
        }
        if manifest.commands.values().any(|command| command.buffer) {
            BufferPlugin::new(&mut self.store, &self.instance)
                .map_err(anyhow::Error::from)
                .context("missing or invalid buffer-commands export")?;
        }
        if manifest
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
