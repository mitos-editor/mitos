use anyhow::{ensure, Context as _, Result};

use crate::{
    runtime::{Batch, Location, Severity},
    MAX_TEXT_BYTES,
};

const MAX_DIAGNOSTICS: usize = 256;
const MAX_MESSAGE_BYTES: usize = 4096;

pub struct BufferFinding {
    pub start: usize,
    pub end: usize,
    pub severity: Severity,
    pub message: String,
}

pub struct FileFinding {
    pub file: String,
    pub line: usize,
    pub column: Option<usize>,
    pub severity: Severity,
    pub message: String,
}

pub(crate) fn buffer(batch: Batch, chars: usize) -> Result<Vec<BufferFinding>> {
    decode(batch, |location, severity, message, _| {
        let Location::Document(range) = location else {
            anyhow::bail!("buffer diagnostics must refer to the current snapshot");
        };
        let (start, end) = (range.start as usize, range.end as usize);
        ensure!(
            start <= end && end <= chars,
            "plugin diagnostic is out of bounds"
        );
        Ok(BufferFinding {
            start,
            end,
            severity,
            message,
        })
    })
}

pub(crate) fn files(batch: Batch) -> Result<Vec<FileFinding>> {
    decode(batch, |location, severity, message, file| {
        let Location::File(position) = location else {
            anyhow::bail!("tool diagnostics must identify a file");
        };
        ensure!(
            !file.is_empty() && position.line > 0 && position.column != Some(0),
            "invalid plugin diagnostic file location"
        );
        Ok(FileFinding {
            file: file.into(),
            line: position.line as usize,
            column: position.column.map(|value| value as usize),
            severity,
            message,
        })
    })
}

fn decode<T>(
    batch: Batch,
    decode_entry: impl Fn(Location, Severity, String, &str) -> Result<T>,
) -> Result<Vec<T>> {
    ensure!(
        batch.entries.len() <= MAX_DIAGNOSTICS,
        "too many plugin diagnostics"
    );
    ensure!(
        batch.text.len() <= MAX_TEXT_BYTES,
        "plugin diagnostics exceed their byte limit"
    );
    let mut remaining = batch.text.as_str();
    let mut findings = Vec::with_capacity(batch.entries.len());
    for entry in batch.entries {
        let (file, rest) = match &entry.location {
            Location::File(position) => remaining
                .split_at_checked(position.file_byte_length as usize)
                .context("invalid plugin diagnostic filename length")?,
            Location::Document(_) => ("", remaining),
        };
        let length = entry.message_byte_length as usize;
        ensure!(
            (1..=MAX_MESSAGE_BYTES).contains(&length),
            "invalid plugin diagnostic message length"
        );
        let (message, rest) = rest
            .split_at_checked(length)
            .context("invalid plugin diagnostic message length")?;
        findings.push(decode_entry(
            entry.location,
            entry.severity,
            message.into(),
            file,
        )?);
        remaining = rest;
    }
    ensure!(remaining.is_empty(), "plugin diagnostics leave unused text");
    Ok(findings)
}
