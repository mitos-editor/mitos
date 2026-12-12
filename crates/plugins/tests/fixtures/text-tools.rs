use mitos_plugin::{Context, Diagnostic, Event, Filter, Location, Plugin, Range, Result, Severity};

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
                when: None,
            });
            Ok(())
        },
    );
    let brackets = (String::from("["), String::from("]"));
    editor.command(
        "wrap",
        "Wrap each selection in delimiters.",
        move |ctx, args| {
            let selections = ctx.selections()?;
            let left = args.first().unwrap_or(&brackets.0);
            let right = args.get(1).unwrap_or(&brackets.1);
            for (index, text) in selections.iter().enumerate() {
                ctx.replace_selection(index, &format!("{left}{text}{right}"))?;
            }
            ctx.message(&format!("Wrapped {} selections", selections.len()))
        },
    );
    editor.command(
        "invalid",
        "Return an error after staging an edit.",
        |ctx, _| {
            ctx.replace_selection(0, "discard this edit")?;
            Err("invalid command".into())
        },
    );
    editor.command_when(
        "run",
        "Run a matching function.",
        Filter {
            language: Some("go".into()),
            file_suffix: Some("_test.go".into()),
        },
        run_test,
    );
    editor.on_when(
        [Event::DocumentOpen, Event::PostSave],
        Filter {
            language: Some("json".into()),
            file_suffix: None,
        },
        check_json,
    );
}

fn run_test(ctx: &Context, args: &[String]) -> Result {
    let target = ctx
        .find_runnable("function", "^Test")?
        .ok_or("no matching runnable at the cursor")?;
    let status = if args == ["inspect"] {
        target
    } else {
        ctx.run_process("go", &["test".into(), format!("-run=^{target}$")])?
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
    if ctx.buffer()?.text.starts_with('{') {
        ctx.report_diagnostic(&Diagnostic {
            location: Location::Document(Range { start: 0, end: 1 }),
            severity: Severity::Warning,
            message: message.into(),
        })?;
    }
    Ok(())
}

mitos_plugin::export!(init);
