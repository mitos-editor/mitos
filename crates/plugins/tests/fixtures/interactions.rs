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

    editor.command("locations", "Find notes in a source file", |ctx, _| {
        let hits = ctx
            .syntax()
            .search_files(&["target.rs".into()], &["line_comment"], "NOTE")?;
        let rows: Vec<_> = hits
            .into_iter()
            .map(|hit| {
                mitos_plugin::PickerItem::new(hit.line.to_string(), hit.suffix.trim())
                    .detail(hit.matched, mitos_plugin::PickerTone::Info)
                    .location(hit.path, Some(hit.line))
            })
            .collect();
        ctx.ui().open_locations("Notes", &rows, Some("comment"))
    });

    let owners = editor.completer("owners", |_, input| Ok(vec![format!("{input}-team")]));
    editor
        .command("owner", "Choose an owner", |ctx, args| {
            ctx.ui().message(&format!(
                "Owner {} {}",
                args.positionals()[0],
                args.flag_value("limit").unwrap_or("all")
            ))
        })
        .required(mitos_plugin::Arg::new("owner").complete(&owners))
        .flag(mitos_plugin::Flag::new("limit").value());

    editor.command("test", "Run tests", |ctx, _| {
        ctx.process().progress("Testing")?;
        let mut bytes = 0;
        let code = ctx
            .process()
            .run_streaming(&["go", "test", "./..."], |chunk| {
                if let mitos_plugin::JobEvent::Stdout(data) = chunk {
                    bytes += data.len();
                }
                Ok(())
            })?;
        ctx.ui().message(&format!("Exit {code:?}: {bytes} bytes"))
    });

    use mitos_plugin::{DocumentLink, TextObject};
    editor.formatter("markdown", |text| Ok(text.to_uppercase()));
    editor.code_lenses("markdown", |_| {
        Ok(vec![mitos_plugin::CodeLens::new(
            0,
            "Ask about project",
            "ask",
        )])
    });
    editor.document_links("markdown", |ctx| {
        Ok(if ctx.document().line(0)?.starts_with("(abc)") {
            vec![DocumentLink::new(1..4, "https://mitos.dev")]
        } else {
            vec![]
        })
    });
    editor.text_object("markdown", 'q', |ctx| {
        Ok(if ctx.document().line(0)?.starts_with("(abc)") {
            vec![TextObject::new(1..4, 0..5)]
        } else {
            vec![]
        })
    });
    editor.completions("markdown", |ctx, pos| {
        let offset = ctx.document().offset(pos)?;
        Ok(vec![mitos_plugin::CompletionItem::new("planet")
            .kind("keyword")
            .insert_text("planet Earth")
            .documentation(format!("Character {offset}"))])
    });
    editor.hover("markdown", |ctx, pos| {
        Ok(Some(format!("example {}", ctx.document().offset(pos)?)))
    });

    let marks = editor.decorations("marks");
    let reviews = editor.decorations("reviews");
    editor.command("decorate", "Mark first word", move |ctx, _| {
        use mitos_plugin::Decoration;
        ctx.decorations(marks).set(&[
            Decoration::virtual_text(0, "TODO ", "comment"),
            Decoration::highlight(0..3, "warning"),
            Decoration::gutter(0, '!', "error"),
        ])?;
        ctx.decorations(reviews)
            .set(&[Decoration::virtual_text(3, " review", "comment")])
    });

    editor.command("clear-marks", "Clear marks only", move |ctx, _| {
        ctx.decorations(marks).clear()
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

    use mitos_plugin::Event;
    editor.on([Event::DocumentChange, Event::Idle], |ctx, event| {
        if event == Event::DocumentChange {
            ctx.storage()
                .session()
                .set("line", &ctx.document().line(0)?)?;
        }
        Ok(())
    });
    editor.command("last", "Read last change", |ctx, _| {
        let line = ctx
            .storage()
            .session()
            .get::<String>("line")?
            .unwrap_or_default();
        ctx.ui().message(&format!("Last: {line}"))
    });

    editor
        .command("greet", "Greet someone", |ctx, args| {
            ctx.ui()
                .message(&format!("Hello {}", args.positionals()[0]))
        })
        .optional("name")
        .alias("hello")
        .prompt("Name")
        .code_action("Greet someone");
    editor
        .command("approve", "Confirm a change", |ctx, _| {
            ctx.ui().message("Approved")
        })
        .confirm("Continue?");
}

mitos_plugin::export!(setup);
