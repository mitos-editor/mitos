use mitos_plugin::{Event, Plugin};

fn init(editor: &mut Plugin) {
    editor.on(Event::WorkspaceOpen, |ctx, _| {
        ctx.spawn_process("git", &["init".into(), "--quiet".into(), "started".into()])
    });
}

mitos_plugin::export!(init);
