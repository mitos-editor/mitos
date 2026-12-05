wit_bindgen::generate!({ path: "../../../crates/plugins/wit/v0.1.0", world: "plugin" });

use exports::mitos::plugin::commands::{Guest, Replacements, Request, Response};

struct TextTools;

impl Guest for TextTools {
    fn run(input: Request) -> Result<Response, String> {
        if input.name != "wrap" {
            return Err(format!("unknown command '{}'", input.name));
        }
        let selections = input.selections.ok_or("wrap requires selections")?;
        let left = input.args.first().map_or("[", String::as_str);
        let right = input.args.get(1).map_or("]", String::as_str);
        let mut replacements = Replacements {
            text: String::new(),
            byte_lengths: Vec::new(),
        };
        for selection in &selections {
            replacements.text.push_str(left);
            replacements.text.push_str(selection);
            replacements.text.push_str(right);
            replacements
                .byte_lengths
                .push((left.len() + selection.len() + right.len()) as u32);
        }
        Ok(Response {
            status: Some(format!("Wrapped {} selections", selections.len())),
            replace_selections: Some(replacements),
        })
    }
}

export!(TextTools);
