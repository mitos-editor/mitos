use mitos_plugin::Plugin;

fn init(editor: &mut Plugin) {
    editor.command("labels", "Show the configured labels", |ctx, _| {
        let settings: std::collections::BTreeMap<String, String> = ctx.settings()?;
        ctx.message(settings.get("labels").map_or("default", String::as_str))
    });
    editor.on_workspace_open("start", |ctx| {
        ctx.spawn_process(&["git", "init", "--quiet", "started"])
    });
}

mitos_plugin::export!(init);
