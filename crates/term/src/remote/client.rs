//! Parse client operations without starting a terminal or loading a workspace.

use ::remote::{Location, Request, MAX_REQUEST_BYTES};
use anyhow::{bail, ensure, Context, Result};
use std::{
    io::{self, Read, Write},
    num::NonZeroUsize,
};

const HELP: &str = "\
Start an editor with ms --listen NAME [files]...
Pass --share-selection at startup to allow selection --text.

USAGE:
    ms --remote NAME open FILE[:LINE[:COLUMN]]
    ms --remote NAME buffers
    ms --remote NAME focus BUFFER
    ms --remote NAME selection [--text]
    ms --remote NAME diagnostics
    ms --remote NAME quicklist
    ms --remote NAME quicklist set
    ms --remote NAME --json

Paths are relative to the client. Lines and grapheme columns start at 1.
quicklist set reads a JSON array of {path, line?, column?} from stdin.
--json reads one request object from stdin, e.g. {\"method\":\"buffers\"}.
The client prints one JSON object on success and exits nonzero on error.";

pub async fn run_client(args: Vec<String>) -> Result<()> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    if matches!(args.as_slice(), ["--help" | "-h"] | [_, "--help" | "-h"]) {
        println!("{HELP}");
        return Ok(());
    }
    let Some((name, args)) = args.split_first() else {
        bail!("{HELP}");
    };
    let request = parse(args, io::stdin().lock())?;
    let response = ::remote::call(&super::directory(), name, &request).await?;
    let mut output = io::stdout().lock();
    serde_json::to_writer(&mut output, &response)?;
    writeln!(output)?;
    Ok(())
}

fn parse(args: &[&str], input: impl Read) -> Result<Request> {
    let mut request = match args {
        ["buffers"] => Request::Buffers {},
        ["focus", buffer] => Request::Focus {
            buffer: (*buffer).into(),
            version: None,
            offset: None,
        },
        ["diagnostics"] => Request::Diagnostics {},
        ["selection"] => Request::Selection { text: false },
        ["selection", "--text"] => Request::Selection { text: true },
        ["open", arg] => {
            let (path, position) = crate::args::parse_file(arg);
            Request::Open(Location {
                path,
                line: position.and_then(|pos| NonZeroUsize::new(pos.row + 1)),
                column: position.and_then(|pos| NonZeroUsize::new(pos.col + 1)),
            })
        }
        ["quicklist"] => Request::Quicklist {},
        ["quicklist", "set"] => Request::SetQuicklist {
            entries: read_json(input).context("expected a JSON array of quicklist locations")?,
        },
        ["--json"] => read_json(input).context("expected a JSON request")?,
        _ => bail!("{HELP}"),
    };
    let locations = match &mut request {
        Request::Open(location) => std::slice::from_mut(location),
        Request::SetQuicklist { entries } => entries.as_mut_slice(),
        _ => &mut [],
    };
    for location in locations {
        ensure!(
            !location.path.as_os_str().is_empty(),
            "expected a file path"
        );
        location.path = stdx::path::canonicalize(&location.path);
    }
    Ok(request)
}

fn read_json<T: serde::de::DeserializeOwned>(input: impl Read) -> Result<T> {
    let mut bytes = Vec::new();
    input
        .take(MAX_REQUEST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_REQUEST_BYTES, "input exceeds 1 MiB");
    Ok(serde_json::from_slice(&bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_resolves_paths_and_keeps_structured_paths_literal() -> Result<()> {
        let Request::Open(file) = parse(&["open", "new file.rs:3:4"], io::empty())? else {
            panic!()
        };
        assert_eq!(file.path, stdx::path::canonicalize("new file.rs"));
        assert_eq!(file.line.unwrap().get(), 3);
        assert_eq!(file.column.unwrap().get(), 4);
        let input = br#"{"method":"open","path":"new file.rs:3:4"}"#;
        let Request::Open(literal) = parse(&["--json"], &input[..])? else {
            panic!()
        };
        assert_eq!(literal.path, stdx::path::canonicalize("new file.rs:3:4"));
        assert!(literal.line.is_none());
        Ok(())
    }

    #[test]
    fn quicklist_uses_client_paths_and_rejects_bad_input() -> Result<()> {
        let args = ["quicklist", "set"];
        let Request::SetQuicklist { entries } = parse(&args, &br#"[{"path":"file"}]"#[..])? else {
            panic!()
        };
        assert_eq!(entries[0].path, stdx::path::canonicalize("file"));
        for invalid in [
            r#"[{"path":""}]"#,
            r#"[{"path":"a","line":0}]"#,
            "[] trailing",
        ] {
            assert!(parse(&args, invalid.as_bytes()).is_err());
        }
        assert!(parse(&args, io::repeat(b' ')).is_err());
        assert!(parse(&["buffers", "other"], io::empty()).is_err());
        Ok(())
    }
}
