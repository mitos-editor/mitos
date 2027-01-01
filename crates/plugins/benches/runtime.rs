//! Run with `cargo bench -p plugins --bench runtime`.
//! Set MITOS_BENCH_PLUGINS to measure a single count under a memory profiler.
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{ensure, Context, Result};
use editor_core::{Rope, Selection};
use plugins::{DocumentContext, ExecutionContext, Plugins};

fn invoke(plugins: &Plugins, command: &str) -> Result<Duration> {
    let start = Instant::now();
    let invocation = plugins.prepare(command, Vec::new())?;
    let context = ExecutionContext {
        settings: None,
        document: Some(DocumentContext {
            open_files: Default::default(),
            mode: None,
            text: Rope::from("# Hello"),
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
    measure_packages(root.path(), count, "demo0.wrap")
}

fn measure_packages(root: &Path, count: usize, command: &str) -> Result<()> {
    let mut plugins = Plugins::default();
    let start = Instant::now();
    let discovery = plugins::discover(root)?;
    let discovery_time = start.elapsed();
    ensure!(discovery.errors.is_empty(), "{:?}", discovery.errors);
    ensure!(
        discovery.components.len() == count,
        "expected {count} components"
    );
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
    let first = invoke(&plugins, command)?;
    let mut samples = (0..1000)
        .map(|_| invoke(&plugins, command))
        .collect::<Result<Vec<_>>>()?;
    samples.sort_unstable();
    println!(
        ", setup {setup:.2?}, first {first:.2?}, warm p50 {:.2?}, p95 {:.2?}",
        samples[499], samples[949]
    );
    Ok(())
}

fn main() -> Result<()> {
    if let Some(path) = std::env::var_os("MITOS_BENCH_PLUGIN_DIR") {
        let root = Path::new(&path);
        let count = plugins::installed_names(root)?.len();
        ensure!(count > 0, "no plugins found");
        let command = std::env::var("MITOS_BENCH_COMMAND")
            .context("set MITOS_BENCH_COMMAND to an editing command")?;
        return measure_packages(root, count, &command);
    }
    if let Ok(count) = std::env::var("MITOS_BENCH_PLUGINS") {
        return measure(count.parse()?);
    }
    for count in [0, 1, 5, 10] {
        measure(count)?;
    }
    Ok(())
}
