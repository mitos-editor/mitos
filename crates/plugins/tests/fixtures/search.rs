use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor.command("find", "Find text", |ctx, _| {
        let results = ctx.workspace().search("deprecated")?;
        if let Some(hit) = results.matches.first() {
            ctx.ui().message(&format!(
                "{} at {}:{}",
                hit.path,
                hit.position.line + 1,
                hit.position.column + 1
            ))?;
        }
        Ok(())
    });
}

mitos_plugin::export!(setup);
