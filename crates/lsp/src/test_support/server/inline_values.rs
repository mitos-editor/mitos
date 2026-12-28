//! Inline values and completion edits use UTF-16 offsets after an emoji.
use super::range;
use serde_json::{json, Value};

pub(super) struct InlineValues {
    preview: bool,
    keep_lines: bool,
}

impl InlineValues {
    pub(super) fn new(args: &[String]) -> Self {
        Self {
            preview: args.iter().any(|arg| arg == "--preview-values"),
            keep_lines: args.iter().any(|arg| arg == "--keep-lines"),
        }
    }

    pub(super) fn response(&self, method: &str) -> Value {
        match method {
            "initialize" => {
                let mut capabilities = json!({
                    "positionEncoding": "utf-16", "textDocumentSync": 1, "inlineValueProvider": {}
                });
                if self.preview {
                    capabilities["completionProvider"] = json!({});
                }
                json!({"capabilities": capabilities})
            }
            "textDocument/inlineValue" if self.preview => json!([{
                "range": {"start":{"line":2,"character":3},"end":{"line":2,"character":9}},
                "text":"runtime"
            }]),
            "textDocument/completion" if self.preview => json!([{
                "label":"adjust",
                "textEdit": {
                    "range":{"start":{"line":2,"character":3},"end":{"line":2,"character":3}},
                    "newText":"adjust"
                },
                "additionalTextEdits":[{
                    "range":{"start":{"line":0,"character":0},"end":{"line":2,"character":0}},
                    "newText":if self.keep_lines { "\n\n" } else { "" }
                }]
            }]),
            "textDocument/inlineValue" => json!([
                {"range": range(3, 9), "text": "runtime"},
                {"range": range(3, 9), "caseSensitiveLookup": true},
                {"range": range(3, 9), "variableName": "ANSWER", "caseSensitiveLookup": false},
                {"range": range(3, 9), "expression": "answer + 1"}
            ]),
            _ => Value::Null,
        }
    }
}
