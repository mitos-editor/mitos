use mitos_plugin::{Event, Plugin};

fn init(editor: &mut Plugin) {
    editor.on(Event::WorkspaceOpen, |ctx, _| {
        ctx.spawn_process(&["git", "init", "--quiet", "started"])
    });
}

mitos_plugin::export!(init);
