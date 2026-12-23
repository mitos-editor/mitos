//! Optional end-to-end coverage against a local Rex installation. Never use
//! the developer's server, configuration, editor state, or shell startup files.
#![cfg(unix)]

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    env, fs,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MS: &str = env!("CARGO_BIN_EXE_ms");
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct Server<'a> {
    process: Child,
    home: &'a Path,
    socket: String,
}

impl Drop for Server<'_> {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl<'a> Server<'a> {
    fn start(home: &'a Path) -> Result<Self> {
        let socket = format!("unix://{}/server.sock", home.display());
        let config = home.join("init.lua");
        fs::write(&config, "require('mitos.init')\n")?;
        std::os::unix::fs::symlink(Path::new(ROOT).join("contrib/rex"), home.join("mitos"))?;
        let process = Self::command(home)?
            .args([
                "server",
                "run",
                "--restore=false",
                "--listen",
                &socket,
                "--config",
            ])
            .arg(config)
            .arg("--state-dir")
            .arg(home.join("server-state"))
            .stdout(Stdio::null())
            .stderr(Stdio::from(fs::File::create(home.join("server.log"))?))
            .spawn()?;
        Ok(Self {
            process,
            home,
            socket,
        })
    }

    fn command(home: &Path) -> Result<Command> {
        let rex = stdx::env::which("rex")?;
        let path = env::join_paths([
            Path::new(MS).parent().unwrap(),
            rex.parent().unwrap(),
            Path::new("/usr/bin"),
            Path::new("/bin"),
        ])?;
        let mut command = Command::new(&rex);
        command
            .env_clear()
            .current_dir(home)
            .env("HOME", home)
            .env("PATH", &path)
            .env("SHELL", "/bin/sh")
            .env("TERM", "xterm-256color")
            .env("MITOS_RUNTIME", Path::new(ROOT).join("runtime"))
            .stdin(Stdio::null());
        Ok(command)
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let result = Self::command(self.home)?
            .args(["--server", &self.socket, "--autostart=false"])
            .args(args)
            .output()?;
        ensure!(
            result.status.success(),
            "rex {args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        Ok(String::from_utf8(result.stdout)?.trim().to_owned())
    }

    fn new_block(&self, flavor: &str, options: Value) -> Result<String> {
        self.run(&["block", "new", "-s", "test", flavor, &options.to_string()])
    }

    fn call(&self, block: &str, method: &str, args: Value) -> Result<Value> {
        let out = self.run(&["block", "call", "-b", block, method, &args.to_string()])?;
        Ok(serde_json::from_str(&out)?)
    }
}

fn wait_for(mut condition: impl FnMut() -> Result<bool>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let result = condition();
        if matches!(result, Ok(true)) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            result?;
            anyhow::bail!("timed out waiting for Rex");
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "requires Rex Server and CLI with Lua blocks"]
fn navigator_controls_one_running_editor() -> Result<()> {
    // Short Unix socket paths matter for both Rex's plugin sockets and Mitos.
    let dir = tempfile::tempdir_in("/tmp")?;
    let home = dir.path().canonicalize()?;
    let files = home.join("files");
    fs::create_dir(&files)?;
    let path = files.join("two words $literal.txt");
    fs::write(&path, "one\ne\u{301}nd\n")?;
    fs::write(home.join("start.txt"), "start\n")?;
    let rex = Server::start(&home)?;
    wait_for(|| {
        Ok(rex
            .run(&["block", "types"])?
            .contains("computer.mitos.navigator"))
    })
    .context("waiting for the Mitos block type")?;
    rex.run(&[
        "new",
        "test",
        "--cwd",
        home.to_str().unwrap(),
        "--shell=none",
        "--",
        MS,
        "--no-restore",
        "--listen",
        "test",
        "start.txt",
    ])?;
    let navigator = rex.new_block("computer.mitos.navigator", json!({"listener":"test"}))?;
    let call = |method, args| rex.call(&navigator, method, args);
    wait_for(|| Ok(call("buffers", json!({}))?["buffers"][0]["current"] == true))
        .context("waiting for the editor")?;
    assert_eq!(call("diagnostics", json!({}))?["diagnostics"], json!([]));
    assert!(call("selection", json!({"text":true}))
        .unwrap_err()
        .to_string()
        .contains("--share-selection"));
    assert!(call("open", json!({"path":"relative"})).is_err());

    let browser = rex.new_block("com.superlogical.fs.browser", json!({"working_dir": files}))?;
    // A headless server starts the browser on its first input event.
    rex.run(&["block", "send-key", "-b", &browser, "Down"])?;
    wait_for(|| {
        let selection = rex.call(&browser, "selected", json!({}))?;
        ensure!(
            selection["items"][0]["path"] == json!(path),
            "unexpected browser selection: {selection}"
        );
        Ok(true)
    })
    .context("waiting for the browser to list the fixture")?;
    rex.run(&["do", "-s", "test", "-b", &browser, "mitos_open_selected"])?;
    assert_eq!(
        call("selection", json!({}))?["selection"]["buffer"]["path"],
        json!(path)
    );

    let target = json!({"path":path,"line":2,"column":2});
    call("set_quicklist", json!({"entries":[target]}))?;
    let list = call("quicklist", json!({}))?;
    let jump = json!({"index":0,"revision":list["quicklist"]["revision"]});
    rex.run(&["block", "send-key", "-b", &navigator, "q"])?;
    wait_for(|| {
        Ok(rex
            .run(&["block", "capture", "-b", &navigator, "--trim"])?
            .contains("two words $literal.txt:2"))
    })
    .context("waiting for the quicklist to render")?;
    rex.run(&["block", "send-key", "-b", &navigator, "Enter"])?;
    wait_for(|| Ok(call("quicklist", json!({}))?["quicklist"]["current"] == 0))
        .context("waiting for Enter to activate the quicklist entry")?;
    assert_eq!(
        call("selection", json!({}))?["selection"]["ranges"][0]["anchor"],
        6
    );
    assert!(call("jump_quicklist", jump).is_err());
    call("set_quicklist", json!({"entries":[]}))?;
    assert_eq!(
        call("quicklist", json!({}))?["quicklist"]["entries"],
        json!([])
    );

    let other = rex.new_block("computer.mitos.navigator", json!({"listener":"other"}))?;
    rex.run(&["block", "send-key", "-b", &other, "d"])?;
    wait_for(|| {
        let screen = rex.run(&["block", "capture", "-b", &other, "--trim"])?;
        Ok(screen.contains("Could not load diagnostics") && !screen.contains("No diagnostics"))
    })
    .context("waiting for an unavailable editor to show an error")?;
    let error = rex
        .run(&["do", "-s", "test", "-b", &browser, "mitos_open_selected"])
        .unwrap_err();
    assert!(error.to_string().contains("More than one Mitos navigator"));
    Ok(())
}
