use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor.command("find", "Find text", |ctx, _| {
        let results = ctx.workspace().search("deprecated")?;
        if let Some(hit) = results.matches.first() {
            ctx.ui()
                .message(&format!("{} on line {}", hit.path, hit.line))?;
        }
        Ok(())
    });
}

mitos_plugin::export!(setup);
