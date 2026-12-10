use anyhow::{ensure, Context as _, Result};

use crate::{runtime::EditBatch, MAX_TEXT_BYTES};

const MAX_EDITS: usize = 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct BufferEdit {
    pub start: usize,
    pub end: usize,
    pub replacement: String,
}

pub(crate) fn edits(batch: EditBatch, chars: usize) -> Result<Vec<BufferEdit>> {
    ensure!(
        batch.edits.len() <= MAX_EDITS,
        "too many plugin buffer edits"
    );
    ensure!(
        batch.text.len() <= MAX_TEXT_BYTES,
        "plugin buffer replacements exceed their byte limit"
    );
    let mut previous_end = 0;
    let mut remaining = batch.text.as_str();
    let mut edits = Vec::with_capacity(batch.edits.len());
    for edit in batch.edits {
        let (start, end) = (edit.start as usize, edit.end as usize);
        ensure!(
            start >= previous_end && start <= end && end <= chars,
            "plugin buffer edits are overlapping, out of order, or out of bounds"
        );
        let (replacement, rest) = remaining
            .split_at_checked(edit.byte_length as usize)
            .context("invalid plugin buffer replacement length")?;
        if start != end || !replacement.is_empty() {
            edits.push(BufferEdit {
                start,
                end,
                replacement: replacement.to_owned(),
            });
        }
        remaining = rest;
        previous_end = end;
    }
    ensure!(
        remaining.is_empty(),
        "plugin buffer edits leave unused replacement text"
    );
    Ok(edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Edit;

    #[test]
    fn validates_the_entire_batch_against_the_snapshot() -> Result<()> {
        let span = |start, end, byte_length| Edit {
            start,
            end,
            byte_length,
        };
        let batch = |edits| EditBatch {
            text: "é!".into(),
            edits,
        };
        assert_eq!(
            super::edits(batch(vec![span(0, 1, 2), span(3, 3, 1)]), 3)?,
            vec![
                BufferEdit {
                    start: 0,
                    end: 1,
                    replacement: "é".into()
                },
                BufferEdit {
                    start: 3,
                    end: 3,
                    replacement: "!".into()
                },
            ],
        );
        assert!(super::edits(batch(vec![span(0, 2, 2), span(1, 3, 1)]), 3).is_err());
        assert!(super::edits(batch(vec![span(0, 1, 1), span(2, 3, 2)]), 3).is_err());
        assert!(super::edits(batch(vec![span(0, 1, 2), span(3, 4, 1)]), 3).is_err());
        Ok(())
    }
}
