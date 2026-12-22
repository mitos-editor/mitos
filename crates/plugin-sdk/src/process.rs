use crate::{
    __private::bindings::mitos::plugin::process, CommandContext, Result, WorkspaceOpenContext,
};
pub use process::{JobEvent, OutputMode, ProcessOptions, ProcessOutput};

impl Default for ProcessOptions {
    /// Capture both output streams.
    fn default() -> Self {
        Self {
            stdout: OutputMode::Capture,
            stderr: OutputMode::Capture,
        }
    }
}

/// A resource borrowed for the duration of this callback.
pub struct Process<'a, C> {
    pub(crate) _context: &'a C,
}

impl Process<'_, CommandContext> {
    /// Update the editor status before this command finishes.
    pub fn progress(&self, message: &str) -> Result {
        process::progress(message)
    }

    /// Read output as it arrives. Return an error from the handler to stop the child.
    pub fn run_streaming(
        &self,
        argv: &[impl AsRef<str>],
        mut receive: impl FnMut(JobEvent) -> Result,
    ) -> Result<Option<i32>> {
        let argv = argv
            .iter()
            .map(|arg| arg.as_ref().to_owned())
            .collect::<Vec<_>>();
        process::start_job(&argv)?;
        struct Stop;
        impl Drop for Stop {
            fn drop(&mut self) {
                process::stop_job();
            }
        }
        let _stop = Stop;
        loop {
            match process::read_job()? {
                JobEvent::Exited(code) => return Ok(code),
                chunk => receive(chunk)?,
            }
        }
    }
}

impl Process<'_, WorkspaceOpenContext> {
    /// Queue a program and its arguments to start after a successful workspace-open hook.
    /// Background processes discard stdout and stderr.
    pub fn spawn(&self, argv: &[impl AsRef<str>]) -> Result {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::spawn(&argv)
    }
}

// Only these callbacks can wait for a process.
pub trait CanRun {}

impl CanRun for crate::CommandContext {}

impl CanRun for crate::PickerContext {}

impl CanRun for crate::DocumentContext {}

impl<C: CanRun> Process<'_, C> {
    /// Run a program in a trusted workspace. Picker callbacks run from the workspace root.
    /// Commands and document hooks run from the saved file's directory. Both output streams
    /// are captured, up to 512 KiB per stream.
    pub fn run(&self, argv: &[impl AsRef<str>]) -> Result<ProcessOutput> {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::run(&argv)
    }

    /// Run a program with the same limits as [Self::run] and choose which streams to keep.
    pub fn run_with(
        &self,
        argv: &[impl AsRef<str>],
        options: ProcessOptions,
    ) -> Result<ProcessOutput> {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::run_with_options(&argv, options)
    }
}
