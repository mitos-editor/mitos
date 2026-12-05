mod output;

use mitos_plugin::{Context, Diagnostic, FilePosition, Location, Plugin, Result, Severity};

fn init(editor: &mut Plugin) {
    editor.command(
        "test",
        "Run the current Go package's tests and annotate failures.",
        |ctx, args| run(ctx, args, false),
    );
    editor.command(
        "test-nearest",
        "Run the Go test under the cursor and annotate failures.",
        |ctx, args| run(ctx, args, true),
    );
}

fn run(ctx: &Context, command_args: &[String], nearest: bool) -> Result {
    if !command_args.is_empty() {
        return Err("Go test commands take no arguments".into());
    }
    let mut args = vec![
        "test".into(),
        "-json".into(),
        "-count=1".into(),
        "-timeout=90s".into(),
    ];
    if nearest {
        let buffer = ctx.buffer()?;
        if buffer.language.as_deref() != Some("go")
            || !buffer
                .file_name
                .is_some_and(|name| name.ends_with("_test.go"))
        {
            return Err("open a Go test file to run the nearest test".into());
        }
        let target = ctx
            .find_runnable("function", r"^Test([^\p{Ll}]|$)")?
            .ok_or("place the cursor inside a Go test function")?;
        args.push(format!("-run=^{target}$"));
    }
    args.push(".".into());
    let result = ctx.run_process("go", &args)?;
    ctx.clear_diagnostics()?;
    if result.exit_code == Some(0) {
        return ctx.message("Go tests passed");
    }
    let findings = output::findings(&result.stdout, &result.stderr);
    let status = if findings.is_empty() {
        let detail = result.stderr.lines().find(|line| !line.trim().is_empty());
        detail
            .map(|line| {
                format!(
                    "Go tests failed: {}",
                    &line[..line.floor_char_boundary(256)]
                )
            })
            .unwrap_or_else(|| "Go tests failed without a source location".into())
    } else {
        format!("Go tests failed at {} source locations", findings.len())
    };
    for finding in findings {
        ctx.report_diagnostic(&Diagnostic {
            location: Location::File(FilePosition {
                file: finding.file,
                line: finding.line,
                column: finding.column,
            }),
            severity: Severity::Error,
            message: finding.message,
        })?;
    }
    ctx.message(&status)
}

mitos_plugin::export!(init);
