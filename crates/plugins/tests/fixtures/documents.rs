use mitos_plugin::{DocumentSpec, Plugin};

fn setup(editor: &mut Plugin) {
    editor
        .command("draft", "Edit a description", |ctx, args| {
            let number = args.integer("number")?.unwrap();
            ctx.ui().open_document(
                DocumentSpec::new()
                    .kind("pr-description")
                    .key(number.to_string())
                    .title(format!("PR {number}"))
                    .language("markdown")
                    .text("Draft")
                    .data(&("owner/repo", number))?,
            )
        })
        .required(mitos_plugin::Arg::new("number").integer());

    editor
        .command("submit", "Submit description", |ctx, _| {
            let (repo, number): (String, i64) = ctx.document().data()?;
            let body = ctx.document().contents()?;
            ctx.document().mark_submitted()?;
            ctx.ui()
                .message(&format!("Submitted {repo}#{number}: {body}"))
        })
        .for_document("pr-description")
        .code_action("Submit description")
        .confirm("Publish description?");

    editor.command("fail", "Fail after staging a submission", |ctx, _| {
        ctx.document().mark_submitted()?;
        Err("Submission failed".into())
    });
    editor.command("inspect", "Read attached data", |ctx, _| {
        let _: (String, i64) = ctx.document().data()?;
        ctx.ui().message("Data available")
    });
    editor.command("finish", "Try to mark the document clean", |ctx, _| {
        ctx.document().mark_submitted()
    });
}

mitos_plugin::export!(setup);
