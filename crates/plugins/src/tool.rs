//! Validate tool requests before invoking editor-provided callbacks.

use anyhow::{ensure, Result};

use crate::{check_strings, ProcessOptions, ProcessOutput, MAX_ARGUMENTS, MAX_STATUS_BYTES};

/// A native process request for the editor to launch after a workspace hook.
pub struct BackgroundProcess {
    pub program: String,
    pub args: Vec<String>,
}

/// Run a native process with the current invocation's trust and cancellation rules.
/// Called from a blocking Wasm worker.
pub type RunProcess = dyn Fn(String, Vec<String>, ProcessOptions) -> Result<ProcessOutput> + Send;

/// One streaming process owned by a command. Dropping the reader stops it.
pub type JobReader = Box<dyn FnMut() -> Result<crate::JobEvent> + Send>;

pub type SearchWorkspace = dyn FnOnce(
        &str,
        &std::collections::BTreeMap<String, crate::OpenFileSnapshot>,
    ) -> Result<crate::SearchResults>
    + Send;

pub struct JobHost {
    pub search: Option<Box<SearchWorkspace>>,
    pub start: Box<dyn Fn(String, Vec<String>) -> Result<JobReader> + Send>,
    pub progress: Box<dyn Fn(String) + Send>,
}

/// Require an executable name on `PATH` and check the size and contents of its arguments.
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
