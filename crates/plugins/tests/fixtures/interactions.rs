use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor.command("ask", "Ask for a name", |ctx, _| {
        ctx.prompt("Project", "review", &[])
    });
    editor
        .command("review", "Review a project", |ctx, args| {
            ctx.confirm(
                &format!("Use {}?", args.positionals()[0]),
                "use",
                args.positionals(),
            )
        })
        .required("project");
    editor
        .command("use", "Use a project", |ctx, args| {
            ctx.message(&format!("Using {}", args.positionals()[0]))
        })
        .required("project");

    let owners = editor.completer("owners", |_, input| Ok(vec![format!("{input}-team")]));
    editor
        .command("owner", "Choose an owner", |ctx, args| {
            ctx.message(&format!(
                "Owner {} {}",
                args.positionals()[0],
                args.flag_value("limit").unwrap_or("all")
            ))
        })
        .required(mitos_plugin::Arg::new("owner").complete(&owners))
        .flag(mitos_plugin::Flag::new("limit").value());

    editor.command("test", "Run tests", |ctx, _| {
        ctx.progress("Testing")?;
        let mut bytes = 0;
        let code = ctx.run_streaming(&["go", "test", "./..."], |chunk| {
            if let mitos_plugin::JobEvent::Stdout(data) = chunk {
                bytes += data.len();
            }
            Ok(())
        })?;
        ctx.message(&format!("Exit {code:?}: {bytes} bytes"))
    });

    use mitos_plugin::{DocumentLink, TextObject};
    editor.formatter("markdown", |text| Ok(text.to_uppercase()));
    editor.document_links("markdown", |ctx| {
        Ok(if ctx.line(0)?.starts_with("(abc)") {
            vec![DocumentLink::new(1..4, "https://mitos.dev")]
        } else {
            vec![]
        })
    });
    editor.text_object("markdown", 'q', |ctx| {
        Ok(if ctx.line(0)?.starts_with("(abc)") {
            vec![TextObject::new(1..4, 0..5)]
        } else {
            vec![]
        })
    });
    editor.hover("markdown", |ctx, pos| {
        Ok(Some(format!("example {}", ctx.offset(pos)?)))
    });

    editor.command("decorate", "Mark first word", |ctx, _| {
        use mitos_plugin::Decoration;
        ctx.set_decorations(&[
            Decoration::highlight(0..3, "warning"),
            Decoration::gutter(0, '!', "error"),
            Decoration::virtual_text(3, " review", "comment"),
        ])
    });

    use mitos_plugin::{PickerAction, PickerItem, RowOptions};
    let issues = editor.picker(
        "issues",
        |ctx, _, _| {
            let page = ctx.page();
            let item = PickerItem::new(page.to_string(), format!("Issue {page}"));
            ctx.describe_row(
                &item,
                &RowOptions {
                    cells: vec!["alice".into()],
                    preview: Some(format!("Body {page}")),
                    actions: vec![(
                        "Copy title".into(),
                        PickerAction::Message("Title selected".into()),
                    )],
                    ..Default::default()
                },
            )?;
            if page == 0 {
                ctx.more_results();
            }
            Ok(vec![item])
        },
        |_, _, id| Ok(Some(PickerAction::Message(format!("Issue {id} selected")))),
    );
    editor.command("issues", "Browse issues", move |ctx, _| {
        ctx.picker_layout(&["author"], true)?;
        ctx.open_picker(&issues, "Issues", &[])
    });

    use mitos_plugin::{Event, StorageScope};
    editor.on([Event::DocumentChange, Event::Idle], |ctx, event| {
        if event == Event::DocumentChange {
            ctx.storage(StorageScope::Session)
                .set("line", &ctx.line(0)?)?;
        }
        Ok(())
    });
    editor.command("last", "Read last change", |ctx, _| {
        let line = ctx
            .storage(StorageScope::Session)
            .get::<String>("line")?
            .unwrap_or_default();
        ctx.message(&format!("Last: {line}"))
    });

    editor
        .command("greet", "Greet someone", |ctx, args| {
            ctx.message(&format!("Hello {}", args.positionals()[0]))
        })
        .optional("name")
        .alias("hello")
        .prompt("Name")
        .code_action("Greet someone");
    editor
        .command("approve", "Confirm a change", |ctx, _| {
            ctx.message("Approved")
        })
        .confirm("Continue?");
}

mitos_plugin::export!(setup);
