use mitos_plugin::{Plugin, SyntaxTag};

fn setup(editor: &mut Plugin) {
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
