use crate::{
    __private::bindings::mitos::plugin::process, CommandContext, Result, WorkspaceOpenContext,
};
pub use process::{OutputMode, ProcessOptions, ProcessOutput, WorkingDirectory};

/// Bytes from one stream of a running program. A chunk can split a line or UTF-8 character.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OutputChunk {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
}

impl ProcessOutput {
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

    /// Pass stdout and stderr to the handler as they arrive. Return an error
    /// from the handler to stop the child. On completion, return the exit
    /// code or `None` if the program terminated without one.
    pub fn run_streaming(
        &self,
        argv: &[impl AsRef<str>],
        mut receive: impl FnMut(OutputChunk) -> Result,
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
                process::JobEvent::Stdout(data) => receive(OutputChunk::Stdout(data))?,
                process::JobEvent::Stderr(data) => receive(OutputChunk::Stderr(data))?,
                process::JobEvent::Exited(code) => return Ok(code),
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
/// Read the file before returning. To keep the result, save its contents.
///
/// ```compile_fail,E0521
/// use mitos_plugin::Plugin;
///
/// fn setup(editor: &mut Plugin) {
///     let mut saved = None;
///     editor.command("collect", "Collect tool output", move |ctx, _| {
///         saved = Some(ctx.process().temporary_file()?);
///         Ok(())
///     });
/// }
/// ```
pub struct TemporaryFile<'a> {
    path: String,
    _callback: std::marker::PhantomData<&'a ()>,
}

impl TemporaryFile<'_> {
    /// Pass this path to a tool during the current callback.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Read up to 256 KiB from the original file.
    pub fn read(&self) -> Result<String> {
        process::read_temporary_file(self.path())
    }
}

impl CanRun for crate::DocumentContext {}

impl<'a, C: CanRun> Process<'a, C> {
    /// Check for a tool on PATH in a trusted workspace.
    pub fn executable_exists(&self, name: &str) -> Result<bool> {
        process::executable_exists(name)
    }

    /// Create a file for a tool that requires an output path.
    ///
    /// ```no_run
    /// # use mitos_plugin::{CommandContext, Result};
    /// # fn collect(ctx: &CommandContext) -> Result<String> {
    /// let output = ctx.process().temporary_file()?;
    /// let result = ctx.process().run(&["my-tool", "--output", output.path()])?;
    /// if !result.success() {
    ///     return Err(result.stderr);
    /// }
    /// output.read()
    /// # }
    /// ```
    pub fn temporary_file(&self) -> Result<TemporaryFile<'a>> {
        Ok(TemporaryFile {
            path: process::temporary_file()?,
            _callback: std::marker::PhantomData,
        })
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
    fn only_a_zero_exit_code_is_successful() {
        for (exit_code, expected) in [(Some(0), true), (Some(1), false), (None, false)] {
            let output = ProcessOutput {
                exit_code,
                stdout: String::new(),
                stderr: String::new(),
            };
            assert_eq!(output.success(), expected);
        }
    }
}
