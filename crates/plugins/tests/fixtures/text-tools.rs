use mitos_plugin::{Context, Diagnostic, Event, Location, Plugin, Range, Result, Severity};

fn init(editor: &mut Plugin) {
    editor.command(
        "late",
        "Try to register a command after startup.",
        |_, _| {
            // Use the raw ABI to exercise a plugin that ignores the SDK's registration phase.
            use mitos_plugin::__private::bindings::mitos::plugin::registry;
            registry::register_command(&registry::Command {
                name: "unexpected".into(),
                description: "Register outside the registration call.".into(),
            });
            Ok(())
        },
    );
    let brackets = (String::from("["), String::from("]"));
    editor.command(
        "wrap",
        "Wrap each selection in delimiters.",
        move |ctx, args| {
            let left = args.first().unwrap_or(&brackets.0);
            let right = args.get(1).unwrap_or(&brackets.1);
            let mut count = 0;
            ctx.transform_selections(|text| {
                count += 1;
                format!("{left}{text}{right}")
            })?;
            ctx.message(&format!("Wrapped {count} selections"))
        },
    );
    editor.command(
        "invalid",
        "Return an error after staging an edit.",
        |ctx, _| {
            ctx.transform_selections(|_| "discard this edit".into())?;
            Err("invalid command".into())
        },
    );
    editor.command("run", "Run a matching function.", run_test);
    editor.on([Event::DocumentOpen, Event::PostSave], check_json);
}

fn run_test(ctx: &Context, args: &[String]) -> Result {
    let target = ctx
        .find_runnable("function", "^Test")?
        .ok_or("no matching runnable at the cursor")?;
    let status = if args == ["inspect"] {
        target
    } else {
        ctx.run_process(&["go", "test", &format!("-run=^{target}$")])?
            .stdout
    };
    ctx.message(&status)
}

fn check_json(ctx: &Context, event: Event) -> Result {
    let message = match event {
        Event::DocumentOpen => "Opened JSON object",
        Event::PostSave => "Saved JSON object",
        Event::WorkspaceOpen => return Err("unexpected workspace event".into()),
    };
    if ctx
        .buffer_info()
        .and_then(|buffer| buffer.language)
        .as_deref()
        != Some("json")
    {
        return Ok(());
    }
    if ctx.buffer_text()?.starts_with('{') {
        ctx.set_diagnostics(&[Diagnostic {
            location: Location::Document(Range { start: 0, end: 1 }),
            severity: Severity::Warning,
            message: message.into(),
        }])
    } else {
        ctx.set_diagnostics(&[])
    }
}

mitos_plugin::export!(init);
