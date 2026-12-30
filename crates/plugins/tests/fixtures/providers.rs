use mitos_plugin::{Plugin, SyntaxTag};

fn setup(editor: &mut Plugin) {
    editor.command("explain", "Explain heading", |ctx, _| {
        ctx.ui().message("Explained")
    });
    let mut markdown = editor.language("markdown");
    markdown.code_actions(|ctx| {
        Ok(if ctx.document().line(0)?.starts_with("# ") {
            vec![mitos_plugin::CodeAction::new(
                0..1,
                "Explain this heading",
                "explain",
            )]
        } else {
            vec![]
        })
    });

    markdown.highlights(|ctx| {
        Ok(if ctx.document().line(0)?.starts_with("# ") {
            vec![mitos_plugin::Decoration::highlight(0..1, "keyword")]
        } else {
            vec![]
        })
    });

    markdown.symbols(|ctx| {
        let line = ctx.document().line(0)?;
        Ok(if line.starts_with("# ") {
            vec![SyntaxTag::new(
                "section",
                "Plugin entry",
                ctx.document().line_range(0)?,
            )]
        } else {
            vec![]
        })
    });
}

mitos_plugin::export!(setup);
