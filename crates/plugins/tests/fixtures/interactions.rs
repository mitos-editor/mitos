use mitos_plugin::Plugin;

fn setup(editor: &mut Plugin) {
    editor
        .command("greet", "Greet someone", |ctx, args| {
            ctx.message(&format!("Hello {}", args[0]))
        })
        .optional("name")
        .alias("hello")
        .prompt("Name")
        .code_action("Greet someone");
    editor
        .command("approve", "Confirm a change", |ctx, _| {
            ctx.message("Approved")
        })
        .no_args()
        .confirm("Continue?");
}

mitos_plugin::export!(setup);
