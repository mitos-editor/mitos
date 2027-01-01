//! Theme files allow custom selectors alongside the documented scopes.
//! The loader resolves palette names and inheritance when it reads the theme.

use schemars::{json_schema, Schema};
use serde_json::json;
use theme::scopes::{INTERFACE, KINDS};

pub(super) fn schema() -> Schema {
    let mut properties = json!({
        "inherits": { "type": "string", "description": "Name of the parent theme." },
        "palette": {
            "type": "object",
            "additionalProperties": {
                "type": "string",
                "description": "RGB hex color (#RGB or #RRGGBB) or ANSI index (0–255).",
                "pattern": "^(#[0-9a-fA-F]{3}([0-9a-fA-F]{3})?|[+]?0*([0-9]{1,2}|1[0-9]{2}|2[0-4][0-9]|25[0-5]))$"
            }
        },
        "rainbow": { "type": "array", "items": { "$ref": "#/$defs/style" } }
    });
    for &(scope, description) in KINDS.iter().chain(INTERFACE) {
        properties[scope] = json!({ "$ref": "#/$defs/style", "description": description });
    }

    json_schema!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "properties": properties,
        "additionalProperties": { "$ref": "#/$defs/style" },
        "$defs": {
            "color": {
                "type": "string",
                "description": "Palette name, RGB hex color, or ANSI index."
            },
            "modifiers": {
                "type": "array",
                "items": {
                    "enum": [
                        "bold", "dim", "italic", "underlined", "slow_blink", "rapid_blink",
                        "reversed", "hidden", "crossed_out"
                    ]
                }
            },
            "style": {
                "anyOf": [
                    { "$ref": "#/$defs/color" },
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "fg": { "$ref": "#/$defs/color" },
                            "bg": { "$ref": "#/$defs/color" },
                            "modifiers": { "$ref": "#/$defs/modifiers" },
                            "remove-modifiers": { "$ref": "#/$defs/modifiers" },
                            "underline": {
                                "type": "object",
                                "additionalProperties": false,
                                "properties": {
                                    "color": { "$ref": "#/$defs/color" },
                                    "style": {
                                        "enum": ["none", "line", "curl", "dotted", "dashed", "double_line"]
                                    }
                                }
                            }
                        }
                    }
                ]
            }
        }
    })
}
