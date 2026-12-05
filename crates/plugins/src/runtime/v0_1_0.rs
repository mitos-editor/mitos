use wasmtime::{Store, StoreLimits};

use super::FUEL;

wasmtime::component::bindgen!({ path: "wit/v0.1.0", world: "plugin" });
mod tool {
    wasmtime::component::bindgen!({ path: "wit/v0.1.0", world: "tool-plugin" });
}
mod motion {
    wasmtime::component::bindgen!({ path: "wit/v0.1.0", world: "motion-plugin" });
}

pub(crate) use exports::mitos::plugin::commands::{Request, Response};
pub use motion::exports::mitos::plugin::motions::{Edge, Key, LineMotion, Outcome, Viewport};
pub use tool::exports::mitos::plugin::tool_results::{ProcessOutput, Report};

pub(crate) struct Instance {
    store: Store<StoreLimits>,
    instance: wasmtime::component::Instance,
}

impl Instance {
    pub(super) fn new(store: Store<StoreLimits>, instance: wasmtime::component::Instance) -> Self {
        Self { store, instance }
    }

    pub(super) fn run(
        &mut self,
        input: &Request,
    ) -> wasmtime::Result<std::result::Result<Response, String>> {
        self.store.set_fuel(FUEL)?;
        Plugin::new(&mut self.store, &self.instance)?
            .mitos_plugin_commands()
            .call_run(&mut self.store, input)
    }

    pub(super) fn analyze(
        &mut self,
        name: &str,
        output: &ProcessOutput,
    ) -> wasmtime::Result<std::result::Result<Report, String>> {
        self.store.set_fuel(FUEL)?;
        tool::ToolPlugin::new(&mut self.store, &self.instance)?
            .mitos_plugin_tool_results()
            .call_analyze(&mut self.store, name, output)
    }

    pub(super) fn step(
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
