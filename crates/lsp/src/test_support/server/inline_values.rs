//! Inline values and completion edits use UTF-16 offsets after an emoji.
use super::range;
use serde_json::{json, Value};

pub(super) fn response(method: &str, args: &[String]) -> Value {
    let preview = args.iter().any(|arg| arg == "--preview-values");
    match method {
        "initialize" => {
            let mut capabilities = json!({
                "positionEncoding": "utf-16", "textDocumentSync": 1, "inlineValueProvider": {}
            });
            if preview {
                capabilities["completionProvider"] = json!({});
            }
            json!({"capabilities": capabilities})
        }
        "textDocument/inlineValue" if preview => json!([{
            "range": {"start":{"line":2,"character":3},"end":{"line":2,"character":9}},
            "text":"runtime"
        }]),
        "textDocument/completion" if preview => json!([{
            "label":"adjust",
            "textEdit": {
                "range":{"start":{"line":2,"character":3},"end":{"line":2,"character":3}},
                "newText":"adjust"
            },
            "additionalTextEdits":[{
                "range":{"start":{"line":0,"character":0},"end":{"line":2,"character":0}},
                "newText":if args.iter().any(|arg| arg == "--keep-lines") { "\n\n" } else { "" }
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
