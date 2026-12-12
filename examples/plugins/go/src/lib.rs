mod output;

wit_bindgen::generate!({ path: "wit", world: "tool-plugin" });

use exports::mitos::plugin::tool_results::{Guest, ProcessOutput, Report};
use mitos::plugin::diagnostics::{Batch, Entry, FilePosition, Location, Severity};

struct GoTests;

impl Guest for GoTests {
    fn analyze(name: String, result: ProcessOutput) -> Result<Report, String> {
        if !matches!(name.as_str(), "test" | "test-nearest") {
            return Err(format!("unknown Go test command '{name}'"));
        }
        if result.exit_code == Some(0) {
            return Ok(Report {
                status: "Go tests passed".into(),
                diagnostics: Batch {
                    text: String::new(),
                    entries: Vec::new(),
                },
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
        let mut diagnostics = Batch {
            text: String::new(),
            entries: Vec::with_capacity(findings.len()),
        };
        for finding in findings {
            diagnostics.text.push_str(&finding.file);
            diagnostics.text.push_str(&finding.message);
            diagnostics.entries.push(Entry {
                location: Location::File(FilePosition {
                    file_byte_length: finding.file.len() as u32,
                    line: finding.line,
                    column: finding.column,
                }),
                severity: Severity::Error,
                message_byte_length: finding.message.len() as u32,
            });
        }
        Ok(Report {
            status,
            diagnostics,
        })
    }
}

export!(GoTests);
