use mitos_plugin::{OutputChunk, Plugin};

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
            ctx.ui().message(&format!(
                "Owner {} {}",
                args.require("owner")?,
                args.flag_value("limit").unwrap_or("all")
            ))
        })
        .required(mitos_plugin::Arg::new("owner").complete(&owners))
        .flag(mitos_plugin::Flag::new("limit").value());

    editor.command("test", "Run tests", |ctx, _| {
        ctx.process().progress("Testing")?;
        let mut stdout = 0;
        let mut stderr = 0;
        let code = ctx
            .process()
            .run_streaming(&["go", "test", "./..."], |chunk| {
                match chunk {
                    OutputChunk::Stdout(data) => stdout += data.len(),
                    OutputChunk::Stderr(data) => stderr += data.len(),
                }
                Ok(())
            })?;
        ctx.ui().message(&format!("Exit {code:?}: {stdout} stdout, {stderr} stderr"))
    });

    use mitos_plugin::{DocumentLink, TextObject};
    let mut markdown = editor.language("markdown");
    markdown.formatter(|ctx, text| {
        let settings: std::collections::BTreeMap<String, bool> = ctx.settings()?;
        Ok(if settings.get("lowercase") == Some(&true) {
            text.to_lowercase()
        } else {
            text.to_uppercase()
        })
    });
    markdown.code_lenses(|_| {
        Ok(vec![mitos_plugin::CodeLens::new(
            0,
            "Ask about project",
            "ask",
        )])
    });
    markdown.document_links(|ctx| {
        Ok(if ctx.document().line(0)?.starts_with("(abc)") {
            vec![DocumentLink::new(1..4, "https://mitos.dev")]
        } else {
            vec![]
        })
    });
    markdown.text_object('q', |ctx| {
        Ok(if ctx.document().line(0)?.starts_with("(abc)") {
            vec![TextObject::new(1..4, 0..5)]
        } else {
            vec![]
        })
    });
    markdown.completions(|ctx, pos| {
        let offset = ctx.document().offset(pos)?;
        Ok(vec![mitos_plugin::CompletionItem::new("planet")
            .kind("keyword")
            .insert_text("planet Earth")
            .documentation(format!("Character {offset}"))])
    });
    markdown.hover(|ctx, pos| {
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

    use mitos_plugin::{Page, PickerAction, PickerItem, PickerOptions};
    let issues = editor
        .picker(
            "issues",
            |_, _, query| {
                let page = query.page;
                let item = PickerItem::new(page.to_string(), format!("Issue {page}"))
                    .column("alice")
                    .preview(format!("Body {page}"))
                    .action("Copy title", PickerAction::Message("Title selected".into()));
                Ok(Page::new([item]).has_more(page == 0))
            },
            |_, row| Ok(Some(PickerAction::Message(format!("Issue {} selected", row.id)))),
        )
        .columns(["author"]);
    let select = editor.picker_action(|ctx, row| ctx.ui().message(&format!("Selected {}", row.id)));
    let reply = editor.picker_action(|ctx, row| ctx.ui().message(&format!("Reply to {}", row.id)));
    editor.command("actions", "Pick a question", move |ctx, _| {
        let options = PickerOptions::new("Questions")
            .on_select(select)
            .action("Reply", reply);
        ctx.ui().pick(
            options,
            [(
                PickerItem::new("42", "Answer").preview("Details"),
                PickerAction::Message("Default action".into()),
            )],
        )
    });
    let detail = editor.preview(Some("markdown"), |ctx, row| {
        let title: Option<String> = ctx.storage().session().get("preview-title")?;
        let title = title.as_deref().unwrap_or("Full description");
        Ok(format!("{title} for {} in {}", row.id, row.args[0]))
    });
    let open = editor.picker_action(|ctx, row| {
        ctx.ui().message(&format!("Opened {} in {}", row.id, row.args[0]))
    });
    let summaries = issues.clone();
    editor.command("details", "Load selected issue", move |ctx, _| {
        let options = PickerOptions::new("Details").preview(detail.clone()).on_select(open);
        ctx.ui().open_picker(&summaries, options, &["project".into()])
    });
    editor.command("issues", "Browse issues", move |ctx, _| {
        let options = PickerOptions::new("Issues").preview(mitos_plugin::Preview::code("markdown"));
        ctx.ui().open_picker(&issues, options, &[])
    });

    use mitos_plugin::Event;
    editor
        .on([Event::DocumentChange, Event::Idle], |ctx, event| {
            if event == Event::DocumentChange {
                ctx.storage()
                    .session()
                    .set("line", &ctx.document().line(0)?)?;
            } else if let Some(selection) = ctx.selection() {
                let pos = selection.cursor_position()?;
                ctx.set_statusline(&format!("{}:{}", pos.line, pos.column))?;
            }
            Ok(())
        })
        .name("observe");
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
                .message(&format!("Hello {}", args.require("name")?))
        })
        .prompt("name", "Name")
        .alias("hello")
        .code_action("Greet someone");
    editor
        .command("approve", "Confirm a change", |ctx, _| {
            ctx.ui().message("Approved")
        })
        .confirm("Continue?");
    editor
        .command("assign", "Assign an issue", |ctx, args| {
            ctx.ui()
                .message(&format!("Assigned to {}", args.require("owner")?))
        })
        .confirm("Assign issue?")
        .prompt(
            mitos_plugin::Arg::new("owner").choices(["Ada", "Lin"]),
            "Owner",
        );
}

mitos_plugin::export!(setup);
