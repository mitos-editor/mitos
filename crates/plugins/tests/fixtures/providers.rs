use mitos_plugin::{Plugin, SyntaxTag};

fn setup(editor: &mut Plugin) {
    editor.highlights("markdown", |ctx| {
        Ok(if ctx.document().line(0)?.starts_with("# ") {
            vec![mitos_plugin::Decoration::highlight(0..1, "keyword")]
        } else {
            vec![]
        })
    });

    editor.symbols("markdown", |ctx| {
        let line = ctx.document().line(0)?;
        let end = line.chars().count() as u32;
        Ok(if line.starts_with("# ") {
            vec![SyntaxTag::new("section", "Plugin entry", 0..end)]
        } else {
            vec![]
        })
    });
}

mitos_plugin::export!(setup);
