use mitos_plugin::{
    motion::{CharMotion, Edge, Jump, Key, Label, LineMotion, Outcome, Preview},
    CommandContext, Completion, Diagnostic, DocumentContext, Event, OutputMode, Page, PickerAction,
    PickerItem, PickerTone, Plugin, ProcessOptions, Result, TextEdit,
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

                prompt: None,
                confirm: false,
                aliases: vec![],
                action: None,
                language: None,
                filename: None,
                inside: None,
                key: None,
                selection: false,
                description: "Register outside the registration call.".into(),
            });
            Ok(())
        },
    );
    editor
        .motion("next", "Label the next character.", |view, query, key| {
            let position = view.cursor + 1;
            let label = *view.alphabet.first().ok_or("missing jump label")?;
            Ok(match key {
                Key::Enter => Outcome::Line(LineMotion::EndWithNewline),
                Key::Character('n') if query.is_empty() => Outcome::Preview(Preview {
                    query: "next".into(),
                    labels: vec![Label {
                        position,
                        character: label,
                    }],
                }),
                Key::Character(ch) if query == "next" && ch == label => Outcome::Jump(Jump {
                    position,
                    edge: Edge::At,
                }),
                _ => Outcome::Cancel,
            })
        })
        .multi_selection(CharMotion::Forward);
    let brackets = (String::from("["), String::from("]"));
    editor
        .command(
            "wrap",
            "Wrap each selection in delimiters.",
            move |ctx, args| {
                let left = args.get("left").unwrap_or(&brackets.0);
                let right = args.get("right").unwrap_or(&brackets.1);
                let mut count = 0;
                ctx.selection().transform(|text| {
                    count += 1;
                    format!("{left}{text}{right}")
                })?;
                ctx.ui().message(&format!("Wrapped {count} selections"))
            },
        )
        .optional("left")
        .optional("right");
    editor.command(
        "invalid",
        "Return an error after staging an edit.",
        |ctx, _| {
            ctx.selection().transform(|_| "discard this edit".into())?;
            Err("invalid command".into())
        },
    );
    editor
        .command("run", "Run a matching function.", run_test)
        .variadic();
    editor.command("flip", "Reverse all ranges.", |ctx, _| {
        let mut selection = ctx.selection().get()?;
        for range in &mut selection.ranges {
            std::mem::swap(&mut range.anchor, &mut range.head);
        }
        ctx.selection().set(&selection)
    });
    editor.command("edit", "Edit three spans.", |ctx, _| {
        ctx.document().edit(&[
            TextEdit::new(0..0, "["),
            TextEdit::new(1..2, "界]"),
            TextEdit::new(2..3, ""),
        ])
    });
    editor.command("conflict", "Try two transforms.", |ctx, _| {
        ctx.selection().transform(str::to_uppercase)?;
        ctx.selection().transform(|text| format!("[{text}]"))
    });
    editor
        .command("options", "Show command inputs.", |ctx, args| {
            ctx.ui().message(&format!(
                "{} {} {:?} {:?}",
                args.require("file")?,
                args.flag("verbose"),
                ctx.count(),
                ctx.register()
            ))
        })
        .required(mitos_plugin::Arg::new("file").completion(Completion::File))
        .flag("verbose");
    editor.command("nodes", "Inspect the named syntax path.", |ctx, _| {
        let Some(syntax) = ctx.syntax() else {
            return ctx.ui().message("No syntax tree");
        };
        let path = syntax.path(ctx.selection().cursor()?)?;
        ctx.ui().message(
            &path
                .iter()
                .map(|node| node.kind.as_str())
                .collect::<Vec<_>>()
                .join("/"),
        )
    });
    editor
        .command("choose", "Open a fixed list.", |ctx, args| {
            ctx.ui().pick(
                "Choose",
                [
                    (
                        PickerItem::new("one", "First choice"),
                        PickerAction::Message("First picked".into()),
                    ),
                    (
                        PickerItem::new("two", "Second choice"),
                        PickerAction::open_file(args.require("file")?, Some(2)),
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
            let label = if query.text.is_empty() {
                "Initial row".into()
            } else {
                format!("Remote match {}", "with a long title ".repeat(12))
            };
            let mut item = PickerItem::new(query.text.to_owned() + ":row", label);
            if let Some(text) = args.first() {
                item = item.detail(text, PickerTone::Warning);
            }
            Ok(Page::new([item]))
        },
        |_, _, id| Ok(Some(PickerAction::Message(format!("Picked {id}")))),
    );
    editor
        .command("browse", "Open a test picker.", move |ctx, args| {
            ctx.ui()
                .open_picker(&picker, "Plugin picker", args.positionals())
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
        .syntax()
        .ok_or("No syntax tree")?
        .tag_at_cursor("function", "^Test")?
        .ok_or("no matching runnable at the cursor")?
        .name;
    let status = if args == ["inspect"] {
        target
    } else {
        let command = ["go", "test", &format!("-run=^{target}$")];
        if args == ["discard-stderr"] {
            ctx.process()
                .run_with(
                    &command,
                    ProcessOptions {
                        stderr: OutputMode::Discard,
                        ..ProcessOptions::default()
                    },
                )?
                .stdout
        } else {
            ctx.process().run(&command)?.stdout
        }
    };
    ctx.ui().message(&status)
}

fn check_json(ctx: &DocumentContext, event: Event) -> Result {
    let message = match event {
        Event::DocumentOpen => "Opened JSON object",
        Event::PostSave => "Saved JSON object",
        _ => unreachable!(),
    };
    if ctx.document().contents()?.starts_with('{') {
        ctx.set_diagnostics(&[Diagnostic::warning(0..1, message)])
    } else {
        ctx.set_diagnostics(&[])
    }
}

mitos_plugin::export!(init);
