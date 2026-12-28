use mitos_plugin::Plugin;
use std::time::Duration;

fn setup(editor: &mut Plugin) {
    editor.every("refresh", Duration::from_secs(1), |ctx| {
        ctx.set_statusline("tick")
    });
}

mitos_plugin::export!(setup);
