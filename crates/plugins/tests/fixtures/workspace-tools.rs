use mitos_plugin::Plugin;

fn init(editor: &mut Plugin) {
    editor.on_workspace_open("start", |ctx| {
        ctx.spawn_process(&["git", "init", "--quiet", "started"])
    });
}

mitos_plugin::export!(init);
