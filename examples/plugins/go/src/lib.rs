mod output;

wit_bindgen::generate!({ path: "wit", world: "tool-plugin" });

use exports::mitos::plugin::tool_results::{Guest, ProcessOutput, Report};

struct GoTests;

impl Guest for GoTests {
    fn analyze(name: String, result: ProcessOutput) -> Result<Report, String> {
        if !matches!(name.as_str(), "test" | "test-nearest") {
            return Err(format!("unknown Go test command '{name}'"));
        }
        if result.exit_code == Some(0) {
            return Ok(Report {
                status: "Go tests passed".into(),
                diagnostics: "[]".into(),
            });
        }
        let findings = output::findings(&result.stdout, &result.stderr);
        let status = if findings.is_empty() {
            let detail = result.stderr.lines().find(|line| !line.trim().is_empty());
            detail
                .map(|line| {
                    format!(
                        "Go tests failed: {}",
                        &line[..line.floor_char_boundary(256)]
                    )
                })
                .unwrap_or_else(|| "Go tests failed without a source location".into())
        } else {
            format!("Go tests failed at {} source locations", findings.len())
        };
        let diagnostics = serde_json::to_string(&findings).map_err(|error| error.to_string())?;
        Ok(Report {
            status,
            diagnostics,
        })
    }
}

export!(GoTests);
