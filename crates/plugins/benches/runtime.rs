//! Run with `cargo bench -p plugins --bench runtime`.
//! Set MITOS_BENCH_PLUGINS to measure a single count under a memory profiler.
use std::{
    fs,
    time::{Duration, Instant},
};

use anyhow::{ensure, Context, Result};
use editor_core::{Rope, Selection};
use plugins::{DocumentContext, ExecutionContext, Plugins};

fn invoke(plugins: &Plugins) -> Result<Duration> {
    let start = Instant::now();
    let invocation = plugins.prepare("demo0.wrap", Vec::new())?;
    let context = ExecutionContext {
        settings: None,
        document: Some(DocumentContext {
            mode: None,
            text: Rope::from("hello"),
            selection: Some(Selection::single(0, 5)),
            language: None,
            file_name: None,
            path: None,
            modified: false,
            binary: false,
            syntax: None,
        }),
        workspace: None,
        workspace_trusted: false,
        jobs: None,
        run_process: Box::new(|_, _, _| anyhow::bail!("unexpected process")),
    };
    let completed = invocation.run(context);
    let output = plugins.finish(completed).context("stale invocation")??;
    ensure!(output.document.is_some(), "no edit");
    Ok(start.elapsed())
}

fn measure(count: usize) -> Result<()> {
    let root = tempfile::tempdir()?;
    for index in 0..count {
        let path = root.path().join(format!("demo{index}"));
        fs::create_dir(&path)?;
        fs::write(path.join("plugin.toml"), "manifest-version = 1")?;
        fs::write(
            path.join("plugin.wasm"),
            include_bytes!("../tests/fixtures/text-tools.wasm"),
        )?;
    }
    let mut plugins = Plugins::default();
    let start = Instant::now();
    let discovery = plugins::discover(root.path())?;
    let discovery_time = start.elapsed();
    ensure!(discovery.errors.is_empty() && discovery.components.len() == count);
    print!("{count} plugins, discovery {discovery_time:.2?}");
    if count == 0 {
        println!();
        return Ok(());
    }

    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    let start = Instant::now();
    let loader = plugins.package_loader()?;
    for component in discovery.components {
        plugins.replace_package(runtime.block_on(loader.load(component))?);
    }
    let setup = start.elapsed();
    let first = invoke(&plugins)?;
    let mut samples = (0..1000)
        .map(|_| invoke(&plugins))
        .collect::<Result<Vec<_>>>()?;
    samples.sort_unstable();
    println!(
        ", setup {setup:.2?}, first {first:.2?}, warm p50 {:.2?}, p95 {:.2?}",
        samples[499], samples[949]
    );
    Ok(())
}

fn main() -> Result<()> {
    if let Ok(count) = std::env::var("MITOS_BENCH_PLUGINS") {
        return measure(count.parse()?);
    }
    for count in [0, 1, 5, 10] {
        measure(count)?;
    }
    Ok(())
}
