use mitos_plugin::{
    CommandContext, Completion, Diagnostic, DocumentContext, Event, OutputMode, PickerAction,
    PickerDetail, PickerItem, PickerTone, Plugin, ProcessOptions, Result, TextEdit,
};

fn init(editor: &mut Plugin) {
    editor.command(
        "late",
        "Try to register a command after startup.",
        |_, _| {
            // Use the raw ABI to exercise a plugin that ignores the SDK's registration phase.
            use mitos_plugin::__private::bindings::mitos::plugin::registry;
            registry::register_command(&registry::Command {
                name: "unexpected".into(),
                required: vec![],
                optional: vec![],
                flags: vec![],
                variadic: false,
                formatter: false,
                prompt: None,
                confirm: false,
                aliases: vec![],
                action: None,
                language: None,
                filename: None,
                key: None,
                selection: false,
                description: "Register outside the registration call.".into(),
            });
            Ok(())
        },
    );
    let brackets = (String::from("["), String::from("]"));
    editor
        .command(
            "wrap",
            "Wrap each selection in delimiters.",
            move |ctx, args| {
                let left = args.get("left").unwrap_or(&brackets.0);
                let right = args.get("right").unwrap_or(&brackets.1);
                let mut count = 0;
                ctx.transform_selections(|text| {
                    count += 1;
                    format!("{left}{text}{right}")
                })?;
                ctx.message(&format!("Wrapped {count} selections"))
            },
        )
        .optional("left")
        .optional("right");
    editor.command(
        "invalid",
        "Return an error after staging an edit.",
        |ctx, _| {
            ctx.transform_selections(|_| "discard this edit".into())?;
            Err("invalid command".into())
        },
    );
    editor
        .command("run", "Run a matching function.", run_test)
        .variadic();
    editor.command("flip", "Reverse all ranges.", |ctx, _| {
        let mut selection = ctx.selection()?;
        for range in &mut selection.ranges {
            std::mem::swap(&mut range.anchor, &mut range.head);
        }
        ctx.set_selection(&selection)
    });
    editor.command("edit", "Edit three spans.", |ctx, _| {
        ctx.edit(&[
            TextEdit::new(0..0, "["),
            TextEdit::new(1..2, "界]"),
            TextEdit::new(2..3, ""),
        ])
    });
    editor.command("conflict", "Try two transforms.", |ctx, _| {
        ctx.transform_selections(str::to_uppercase)?;
        ctx.transform_selections(|text| format!("[{text}]"))
    });
    editor
        .command("options", "Show command inputs.", |ctx, args| {
            ctx.message(&format!(
                "{} {} {:?} {:?}",
                args.get("file").unwrap(),
                args.flag("verbose"),
                ctx.count(),
                ctx.register()
            ))
        })
        .required(mitos_plugin::Arg::new("file").completion(Completion::File))
        .flag("verbose");
    editor.command("nodes", "Inspect the named syntax path.", |ctx, _| {
        let path = ctx.syntax_path(ctx.cursor()?)?;
        ctx.message(
            &path
                .iter()
                .map(|node| node.kind.as_str())
                .collect::<Vec<_>>()
                .join("/"),
        )
    });
    editor
        .command("choose", "Open a fixed list.", |ctx, args| {
            ctx.pick(
                "Choose",
                [
                    (
                        PickerItem::new("one", "First choice"),
                        PickerAction::Message("First picked".into()),
                    ),
                    (
                        PickerItem::new("two", "Second choice"),
                        PickerAction::open_file(args.get("file").unwrap(), Some(2)),
                    ),
                ],
            )
        })
        .required(mitos_plugin::Arg::new("file").completion(Completion::File));
    let picker = editor.picker(
        "browse",
        |_, args, query| {
            use mitos_plugin::__private::bindings::mitos::plugin::editor;
            if editor::set_diagnostics(&[]).is_ok() {
                return Err("picker accepted diagnostics".into());
            }
            let label = if query.is_empty() {
                "Initial row".into()
            } else {
                format!("Remote match {}", "with a long title ".repeat(12))
            };
            Ok(vec![PickerItem {
                id: query.to_owned() + ":row",
                label,
                details: args
                    .first()
                    .map(|text| PickerDetail {
                        text: text.clone(),
                        tone: PickerTone::Warning,
                    })
                    .into_iter()
                    .collect(),
            }])
        },
        |_, _, id| Ok(Some(PickerAction::Message(format!("Picked {id}")))),
    );
    editor
        .command("browse", "Open a test picker.", move |ctx, args| {
            ctx.open_picker(&picker, "Plugin picker", args.positionals())
        })
        .variadic();
    editor
        .on([Event::DocumentOpen, Event::PostSave], check_json)
        .name("check-json")
        .language("json");
}

fn run_test(ctx: &CommandContext, args: &mitos_plugin::Args) -> Result {
    let args = args.positionals();
    let target = ctx
        .tag_at_cursor("function", "^Test")?
        .ok_or("no matching runnable at the cursor")?
        .name;
    let status = if args == ["inspect"] {
        target
    } else {
        let command = ["go", "test", &format!("-run=^{target}$")];
        if args == ["discard-stderr"] {
            ctx.run_process_with(
                &command,
                ProcessOptions {
                    stderr: OutputMode::Discard,
                    ..ProcessOptions::default()
                },
            )?
            .stdout
        } else {
            ctx.run_process(&command)?.stdout
        }
    };
    ctx.message(&status)
}

fn check_json(ctx: &DocumentContext, event: Event) -> Result {
    let message = match event {
        Event::DocumentOpen => "Opened JSON object",
        Event::PostSave => "Saved JSON object",
        _ => unreachable!(),
    };
    if ctx.buffer_text()?.starts_with('{') {
        ctx.set_diagnostics(&[Diagnostic::warning(0..1, message)])
    } else {
        ctx.set_diagnostics(&[])
    }
}

mitos_plugin::export!(init);
