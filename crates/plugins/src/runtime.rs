mod v0_1_0;

use std::path::Path;

use anyhow::{Context as _, Result};
use wasmtime::{
    component::{Component, Linker},
    Config, Engine, Store, StoreLimits, StoreLimitsBuilder,
};

use crate::{api_version::ApiVersion, manifest::Schema, read_component};

pub use v0_1_0::{Edge, Key, LineMotion, Outcome, ProcessOutput, Viewport};
pub(super) use v0_1_0::{Report, Request, Response};

const FUEL: u64 = 10_000_000;
const MEMORY_LIMIT: usize = 16 * 1024 * 1024;

pub(crate) fn engine() -> Result<Engine> {
    let mut config = Config::new();
    config.consume_fuel(true).max_wasm_stack(512 * 1024);
    #[cfg(target_os = "macos")]
    config.macos_use_mach_ports(false);
    Ok(Engine::new(&config)?)
}

fn new_store(engine: &Engine) -> Result<Store<StoreLimits>> {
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
    Ok(store)
}

pub(super) enum Runtime {
    V0_1_0(v0_1_0::Instance),
}

impl Runtime {
    pub(super) fn load(engine: &Engine, path: &Path, schema: Schema) -> Result<Self> {
        read_component(path)
            .and_then(|bytes| Self::instantiate(engine, &bytes, schema))
            .with_context(|| format!("loading {}", path.display()))
    }

    fn instantiate(engine: &Engine, bytes: &[u8], schema: Schema) -> Result<Self> {
        match ApiVersion::read(bytes, schema)? {
            ApiVersion::V0_1_0 => {
                let component = Component::from_binary(engine, bytes)?;
                let mut store = new_store(engine)?;
                let instance = Linker::new(engine).instantiate(&mut store, &component)?;
                Ok(Self::V0_1_0(v0_1_0::Instance::new(store, instance)))
            }
        }
    }

    pub(crate) fn run(
        &mut self,
        input: &Request,
    ) -> wasmtime::Result<std::result::Result<Response, String>> {
        match self {
            Self::V0_1_0(instance) => instance.run(input),
        }
    }

    pub(crate) fn analyze(
        &mut self,
        name: &str,
        output: &ProcessOutput,
    ) -> wasmtime::Result<std::result::Result<Report, String>> {
        match self {
            Self::V0_1_0(instance) => instance.analyze(name, output),
        }
    }

    pub(crate) fn step(
        &mut self,
        name: &str,
        view: &Viewport,
        query: &str,
        key: Key,
    ) -> wasmtime::Result<std::result::Result<Outcome, String>> {
        match self {
            Self::V0_1_0(instance) => instance.step(name, view, query, key),
        }
    }
}
