use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    let use_project = editor.response(|ctx, project| ctx.ui().message(&format!("Using {project}")));
    let review = editor.response(move |ctx, project| {
        ctx.ui()
            .confirm(&format!("Use {project}?"), use_project, project)
    });
    editor.command("ask", "Ask for a name", move |ctx, _| {
        ctx.ui().input("Project", review)
    });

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

    editor.formatter("upper", "markdown", |text| Ok(text.to_uppercase()));

    editor.command("describe", "Describe an object", |ctx, _| {
        use mitos_plugin::LanguageFeature as Feature;
        ctx.set_language_features(&[
            Feature::hover(0..5, "example"),
            Feature::symbol(1..4, "demo"),
            Feature::link(1..4, "https://mitos.dev"),
            Feature::Completion("example".into()),
            Feature::inlay_hint(5, " hint"),
            Feature::text_object('q', 1..4, 0..5),
        ])
    });

    editor.command("decorate", "Mark first word", |ctx, _| {
        use mitos_plugin::Decoration;
        ctx.set_decorations(&[
            Decoration::highlight(0..3, "warning"),
            Decoration::gutter(0, '!', "error"),
            Decoration::virtual_text(3, " review", "comment"),
        ])
    });

    use mitos_plugin::{Page, PickerAction, PickerItem};
    let issues = editor
        .picker(
            "issues",
            |ctx, _, _| {
                let page = ctx.page();
                let item = PickerItem::new(page.to_string(), format!("Issue {page}"))
                    .column("alice")
                    .preview(format!("Body {page}"))
                    .action("Copy title", PickerAction::Message("Title selected".into()));
                Ok(Page::new([item]).has_more(page == 0))
            },
            |_, _, id| Ok(Some(PickerAction::Message(format!("Issue {id} selected")))),
        )
        .columns(["author"])
        .preview();
    editor.command("issues", "Browse issues", move |ctx, _| {
        ctx.ui().open_picker(&issues, "Issues", &[])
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
