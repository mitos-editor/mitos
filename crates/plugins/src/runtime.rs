use std::path::Path;

use anyhow::{Context as _, Result};
use wasmtime::{
    component::{Component, Linker},
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder,
};

use crate::read_component;

wasmtime::component::bindgen!({ path: "wit", world: "plugin" });

pub(crate) use exports::mitos::plugin::commands::{Request, Response};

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
    plugin: Plugin,
}

impl Runtime {
    pub(crate) fn load(engine: &Engine, path: &Path) -> Result<Self> {
        Self::instantiate(engine, path).with_context(|| format!("loading {}", path.display()))
    }

    fn instantiate(engine: &Engine, path: &Path) -> Result<Self> {
        let component = Component::from_binary(engine, &read_component(path)?)?;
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
        let plugin = Plugin::instantiate(&mut store, &component, &linker)?;
        Ok(Self { store, plugin })
    }

    pub(crate) fn run(
        &mut self,
        input: &Request,
    ) -> wasmtime::Result<std::result::Result<Response, String>> {
        self.store.set_fuel(FUEL)?;
        self.plugin
            .mitos_plugin_commands()
            .call_run(&mut self.store, input)
    }
}
