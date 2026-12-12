wit_bindgen::generate!({ path: "wit", world: "plugin-with-hooks" });

use exports::mitos::plugin::{commands, hooks, registration};
use mitos::plugin::{editor, process, registry, syntax};

struct TextTools;

impl registration::Guest for TextTools {
    fn register() {
        use registry::{register_command, register_hook, Command, Event, Filter, Hook};

        for command in [
            Command {
                name: "late".into(),
                description: "Try to register a command after startup.".into(),
                when: None,
            },
            Command {
                name: "wrap".into(),
                description: "Wrap each selection in delimiters.".into(),
                when: None,
            },
            Command {
                name: "invalid".into(),
                description: "Return an error after staging an edit.".into(),
                when: None,
            },
            Command {
                name: "run".into(),
                description: "Run a matching function.".into(),
                when: Some(Filter {
                    language: Some("go".into()),
                    file_suffix: Some("_test.go".into()),
                }),
            },
        ] {
            register_command(&command);
        }
        register_hook(&Hook {
            name: "lint".into(),
            events: vec![Event::DocumentOpen, Event::PostSave],
            when: Some(Filter {
                language: Some("json".into()),
                file_suffix: None,
            }),
        });
    }
}

impl commands::Guest for TextTools {
    fn run(name: String, args: Vec<String>) -> Result<(), String> {
        match name.as_str() {
            "late" => {
                registry::register_command(&registry::Command {
                    name: "unexpected".into(),
                    description: "Register outside the registration call.".into(),
                    when: None,
                });
                Ok(())
            }
            "invalid" => {
                editor::replace_selection(0, "discard this edit")?;
                Err("invalid command".into())
            }
            "wrap" => {
                let selections = editor::selections()?;
                let left = args.first().map_or("[", String::as_str);
                let right = args.get(1).map_or("]", String::as_str);
                for (index, text) in selections.iter().enumerate() {
                    editor::replace_selection(index as u32, &format!("{left}{text}{right}"))?;
                }
                editor::message(&format!("Wrapped {} selections", selections.len()))
            }
            "run" => {
                let target = syntax::find_runnable("function", "^Test")?
                    .ok_or("no matching runnable at the cursor")?;
                let status = if args == ["inspect"] {
                    target
                } else {
                    process::run("go", &["test".into(), format!("-run=^{target}$")])?.stdout
                };
                editor::message(&status)
            }
            _ => Err(format!("unknown command '{name}'")),
        }
    }
}

impl hooks::Guest for TextTools {
    fn handle(name: String, event: registry::Event) -> Result<(), String> {
        if name != "lint" {
            return Err("unexpected hook".into());
        }
        let message = match event {
            registry::Event::DocumentOpen => "Opened JSON object",
            registry::Event::PostSave => "Saved JSON object",
        };
        let buffer = editor::buffer()?;
        if buffer.text.starts_with('{') {
            editor::report_diagnostic(&editor::Diagnostic {
                location: editor::Location::Document(editor::Range { start: 0, end: 1 }),
                severity: editor::Severity::Warning,
                message: message.into(),
            })?;
        }
        Ok(())
    }
}

export!(TextTools);
