use anyhow::{ensure, Context as _, Result};

use crate::{check_strings, ProcessOptions, ProcessOutput, MAX_ARGUMENTS, MAX_STATUS_BYTES};

pub struct BackgroundProcess {
    pub program: String,
    pub args: Vec<String>,
}

pub type RunProcess = dyn Fn(String, Vec<String>, ProcessOptions) -> Result<ProcessOutput> + Send;
type FindRunnable = dyn Fn(&str, &regex::Regex) -> Option<String> + Send;

pub struct ToolContext {
    pub find_runnable: Box<FindRunnable>,
    pub run_process: Box<RunProcess>,
}

impl ToolContext {
    pub(super) fn run_process(
        &self,
        program: String,
        args: Vec<String>,
        options: ProcessOptions,
    ) -> Result<ProcessOutput> {
        validate_process(&program, &args)?;
        (self.run_process)(program, args, options)
    }

    pub(super) fn find_runnable(&self, kind: &str, name_pattern: &str) -> Result<Option<String>> {
        ensure!(
            !kind.is_empty()
                && kind.len() <= MAX_STATUS_BYTES
                && name_pattern.len() <= MAX_STATUS_BYTES,
            "invalid runnable selector"
        );
        let pattern = regex::Regex::new(name_pattern).context("invalid runnable name pattern")?;
        Ok((self.find_runnable)(kind, &pattern))
    }
}

pub(super) fn validate_process(program: &str, args: &[String]) -> Result<()> {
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
    check_strings(args, MAX_ARGUMENTS, "process arguments")?;
    ensure!(
        !args.iter().any(|arg| arg.contains('\0')),
        "plugin process arguments contain a NUL byte"
    );
    Ok(())
}
