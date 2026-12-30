use crate::{
    __private::bindings::mitos::plugin::process, CommandContext, Result, WorkspaceOpenContext,
};
pub use process::{JobEvent, OutputMode, ProcessOptions, ProcessOutput, WorkingDirectory};

impl ProcessOutput {
    /// Locate a saved file relative to this process, even if another tool runs next.
    pub fn file_position(
        &self,
        file: impl Into<String>,
        line: u32,
        byte_column: Option<u32>,
    ) -> crate::FilePosition {
        crate::FilePosition::new(self.directory, file, line, byte_column)
    }

    /// True only when the program exited with code zero.
    /// Inspect [Self::exit_code] when other codes have meaning for the tool.
    pub fn success(&self) -> bool {
        self.exit_code == Some(0)
    }
}

impl Default for ProcessOptions {
    /// Use the current directory, supply no input and capture both output streams.
    fn default() -> Self {
        Self {
            stdin: None,
            directory: WorkingDirectory::Current,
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

    /// Report completed work, for example "Tests 7/10". Omit the total when unknown.
    pub fn progress_count(&self, label: &str, completed: u32, total: Option<u32>) -> Result {
        match total {
            Some(total) if completed > total => Err("progress exceeds the total".into()),
            Some(total) => self.progress(&format!("{label} {completed}/{total}")),
            None => self.progress(&format!("{label} {completed}")),
        }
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

impl CanRun for crate::PreviewContext {}
impl CanRun for WorkspaceOpenContext {}

/// A tool output file that Mitos removes when the current callback ends.
pub struct TemporaryFile(String);

impl TemporaryFile {
    pub fn path(&self) -> &str {
        &self.0
    }

    /// Read up to 256 KiB from the original file.
    pub fn read(&self) -> Result<String> {
        process::read_temporary_file(&self.0)
    }
}

impl CanRun for crate::DocumentContext {}

impl<C: CanRun> Process<'_, C> {
    /// Check for a tool on PATH in a trusted workspace.
    pub fn executable_exists(&self, name: &str) -> Result<bool> {
        process::executable_exists(name)
    }

    /// Create a file for a tool that requires an output path.
    pub fn temporary_file(&self) -> Result<TemporaryFile> {
        process::temporary_file().map(TemporaryFile)
    }

    /// Run a program in a trusted workspace. Picker callbacks run from the workspace root.
    /// Commands and document hooks run from the saved file's directory. Both output streams
    /// are captured, up to 512 KiB per stream.
    pub fn run(&self, argv: &[impl AsRef<str>]) -> Result<ProcessOutput> {
        self.run_with(argv, ProcessOptions::default())
    }

    /// Run a program with the same limits as [Self::run] and choose which streams to keep.
    pub fn run_with(
        &self,
        argv: &[impl AsRef<str>],
        options: ProcessOptions,
    ) -> Result<ProcessOutput> {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::run(&argv, &options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_position_keeps_the_tools_working_directory() {
        let output = ProcessOutput {
            directory: WorkingDirectory::Workspace,
            exit_code: Some(1),
            stdout: String::new(),
            stderr: String::new(),
        };
        let at = output.file_position("main.rs", 12, Some(5));
        assert_eq!(at.directory, WorkingDirectory::Workspace);
        assert_eq!(at.byte_column, Some(5));
    }

    #[test]
    fn only_a_zero_exit_code_is_successful() {
        for (exit_code, expected) in [(Some(0), true), (Some(1), false), (None, false)] {
            let output = ProcessOutput {
                directory: WorkingDirectory::Current,
                exit_code,
                stdout: String::new(),
                stderr: String::new(),
            };
            assert_eq!(output.success(), expected);
        }
    }
}
