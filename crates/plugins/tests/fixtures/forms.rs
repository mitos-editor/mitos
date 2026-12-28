use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    let branch = editor.form(["Branch", "Start point"], |ctx, [name, base]| {
        ctx.ui().message(&format!("Create {name} from {base}"))
    });
    editor.command("branch", "Choose a branch", move |ctx, _| {
        ctx.ui().form(&branch)
    });
}

mitos_plugin::export!(setup);
