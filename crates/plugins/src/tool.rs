use anyhow::{ensure, Context as _, Result};

use crate::{check_strings, ProcessOutput, MAX_ARGUMENTS, MAX_STATUS_BYTES};

pub struct RunnableCandidate {
    pub kind: String,
    pub name: String,
}

type RunProcess = dyn Fn(String, Vec<String>) -> Result<ProcessOutput> + Send;

pub struct ToolContext {
    /// Candidates are ordered from the innermost enclosing tag to the outermost.
    pub runnables: Vec<RunnableCandidate>,
    pub run_process: Box<RunProcess>,
}

impl ToolContext {
    pub(super) fn run_process(&self, program: String, args: Vec<String>) -> Result<ProcessOutput> {
        ensure!(
            program.len() <= MAX_STATUS_BYTES
                && program
                    .bytes()
                    .next()
                    .is_some_and(|byte| byte.is_ascii_alphanumeric())
                && program
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte)),
            "plugin process must name an executable on PATH"
        );
        check_strings(&args, MAX_ARGUMENTS, "process arguments")?;
        ensure!(
            !args.iter().any(|arg| arg.contains('\0')),
            "plugin process arguments contain a NUL byte"
        );
        (self.run_process)(program, args)
    }

    pub(super) fn find_runnable(&self, kind: &str, name_pattern: &str) -> Result<Option<String>> {
        ensure!(
            !kind.is_empty()
                && kind.len() <= MAX_STATUS_BYTES
                && name_pattern.len() <= MAX_STATUS_BYTES,
            "invalid runnable selector"
        );
        let pattern = regex::Regex::new(name_pattern).context("invalid runnable name pattern")?;
        Ok(self
            .runnables
            .iter()
            .find(|tag| tag.kind == kind && pattern.is_match(&tag.name))
            .map(|tag| tag.name.clone()))
    }
}
