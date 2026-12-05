use std::collections::BTreeMap;

use serde::Deserialize;

const MAX_FINDINGS: usize = 96;
const MAX_MESSAGE_BYTES: usize = 1024;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Event {
    action: String,
    test: Option<String>,
    output: Option<String>,
    output_type: Option<String>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Finding {
    pub(super) file: String,
    pub(super) line: u32,
    pub(super) column: Option<u32>,
    pub(super) message: String,
}

#[derive(Default)]
struct TestOutput {
    findings: Vec<Finding>,
    panic: Option<String>,
    has_typed_error: bool,
}

pub(super) fn findings(stdout: &str, stderr: &str) -> Vec<Finding> {
    let mut pending = BTreeMap::<String, TestOutput>::new();
    let mut package = TestOutput::default();
    let mut findings = Vec::new();
    for event in stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Event>(line).ok())
    {
        match (event.action.as_str(), event.test, event.output) {
            ("output", Some(test), Some(line)) => {
                let output = pending.entry(test.clone()).or_default();
                if event.output_type.as_deref() != Some("log") {
                    output.push(Some(&test), &line, event.output_type.as_deref());
                }
            }
            ("fail", Some(test), _) => {
                if let Some(output) = pending.remove(&test) {
                    findings.extend(output.findings);
                }
            }
            ("pass" | "skip", Some(test), _) => {
                pending.remove(&test);
            }
            ("fail", None, _) => {
                for (_, output) in std::mem::take(&mut pending) {
                    if output.panic.is_some() {
                        findings.extend(output.findings);
                    }
                }
            }
            ("build-output" | "output", None, Some(line)) => {
                package.push(None, &line, event.output_type.as_deref());
            }
            _ => (),
        }
    }
    // Older versions and setup failures can report compiler output on stderr.
    for line in stderr.lines() {
        package.push(None, line, None);
    }
    findings.extend(package.findings);
    findings.sort_unstable();
    findings.dedup();
    findings.truncate(MAX_FINDINGS);
    findings
}

impl TestOutput {
    fn push(&mut self, test: Option<&str>, output: &str, kind: Option<&str>) {
        for line in output.lines() {
            if let Some(message) = line.trim().strip_prefix("panic: ") {
                self.panic = Some(message.into());
                continue;
            }
            if kind == Some("error") && !self.has_typed_error {
                self.findings.clear();
                self.has_typed_error = true;
            }
            if kind.is_none() && self.has_typed_error && self.panic.is_none() {
                continue;
            }
            if let Some((file, row, column, message)) = location(line) {
                let message = if message.starts_with("+0x") {
                    let Some(panic) = &self.panic else {
                        continue;
                    };
                    panic.as_str()
                } else {
                    message
                };
                if self.findings.len() < MAX_FINDINGS && !message.is_empty() {
                    let message = test
                        .map_or_else(|| message.to_owned(), |test| format!("{test}: {message}"));
                    self.findings.push(Finding {
                        file,
                        line: row,
                        column,
                        message: clipped(&message).into(),
                    });
                }
            } else if (kind == Some("error-continue")
                || (kind.is_none() && line.starts_with("        ")))
                && let Some(previous) = self.findings.last_mut()
                && previous.message.len() < MAX_MESSAGE_BYTES
            {
                previous.message.push('\n');
                previous.message.push_str(line.trim());
                previous.message.truncate(
                    previous
                        .message
                        .floor_char_boundary(MAX_MESSAGE_BYTES.min(previous.message.len())),
                );
            }
        }
    }
}

fn clipped(message: &str) -> &str {
    &message[..message.floor_char_boundary(MAX_MESSAGE_BYTES.min(message.len()))]
}

fn location(line: &str) -> Option<(String, u32, Option<u32>, &str)> {
    let (path, rest) = line.trim().split_once(".go:")?;
    if path.is_empty() {
        return None;
    }
    let (row, rest) = rest.split_once([':', ' ', '\t'])?;
    let row = row.parse::<u32>().ok().filter(|row| *row > 0)?;
    let column = rest
        .split_once(':')
        .and_then(|(column, message)| Some((column.parse::<u32>().ok()?, message)));
    let (column, message) =
        column.map_or((None, rest), |(column, message)| (Some(column), message));
    Some((format!("{path}.go"), row, column, message.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_failing_subtests_and_joins_assertion_details() {
        let stdout = r#"
{"Action":"output","Test":"TestPass","Output":"    probe_test.go:5: ignored\n"}
{"Action":"pass","Test":"TestPass"}
{"Action":"output","Test":"TestFail/nested","Output":"    probe_test.go:8: ignored log\n"}
{"Action":"output","Test":"TestFail/nested","Output":"    probe_test.go:9: wrong output\n","OutputType":"error"}
{"Action":"output","Test":"TestFail/nested","Output":"        want 2\n","OutputType":"error-continue"}
{"Action":"fail","Test":"TestFail/nested"}
{"Action":"fail","Test":"TestFail"}
"#;
        assert_eq!(
            findings(stdout, ""),
            [Finding {
                file: "probe_test.go".into(),
                line: 9,
                column: None,
                message: "TestFail/nested: wrong output\nwant 2".into()
            }]
        );
    }

    #[test]
    fn recognizes_build_output_and_panic_stack_locations() {
        let stdout = r#"
{"Action":"build-output","Output":".\\setup_test.go:12:8: undefined: missing\n"}
{"Action":"output","Test":"TestCrash","Output":"panic: broken\n"}
{"Action":"output","Test":"TestCrash","Output":"\t/project/panic_test.go:20 +0x212\n"}
{"Action":"fail"}
"#;
        assert_eq!(
            findings(stdout, "")
                .iter()
                .map(|finding| (finding.line, finding.column, finding.message.as_str()))
                .collect::<Vec<_>>(),
            [
                (12, Some(8), "undefined: missing"),
                (20, None, "TestCrash: broken")
            ]
        );
    }
}
