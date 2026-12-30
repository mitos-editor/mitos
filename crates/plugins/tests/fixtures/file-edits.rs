use mitos_plugin::{FileEdit, Plugin, TextEdit};

fn setup(editor: &mut Plugin) {
    editor.command("prefix", "Prefix every open file", |ctx, _| {
        let workspace = ctx.workspace();
        let changes = workspace
            .open_files()?
            .into_iter()
            .map(|file| FileEdit::new(file.path, [TextEdit::new(0..0, "new ")]))
            .collect::<Vec<_>>();
        workspace.edit_files(&changes)
    });
}

mitos_plugin::export!(setup);
