use crate::{
    __private::bindings::mitos::plugin::{editor, process, syntax, ui},
    Picker, Result,
};

pub use editor::{BufferMetadata, Diagnostic, FilePosition, Location, Range, Severity};
pub use process::{OutputMode, ProcessOptions, ProcessOutput};

impl Default for ProcessOptions {
    /// Capture both output streams.
    fn default() -> Self {
        Self {
            stdout: OutputMode::Capture,
            stderr: OutputMode::Capture,
        }
    }
}

/// Editor context for one command, hook, or picker callback.
pub struct Context {
    _private: (),
}

impl Context {
    pub(crate) fn new() -> Self {
        Self { _private: () }
    }

    /// Return the nonempty selections in document order.
    pub fn selections(&self) -> Result<Vec<String>> {
        editor::selections()
    }

    /// Queue one replacement per nonempty selection, in the order returned by [Self::selections].
    pub fn replace_selections(&self, replacements: &[String]) -> Result {
        editor::replace_selections(replacements)
    }

    /// Transform each nonempty selection. Mitos applies the changes as one undo step.
    pub fn transform_selections(&self, mut transform: impl FnMut(&str) -> String) -> Result {
        let replacements: Vec<_> = self
            .selections()?
            .iter()
            .map(|text| transform(text))
            .collect();
        self.replace_selections(&replacements)
    }

    /// Read the invocation's language and filename without copying document text.
    pub fn buffer_info(&self) -> Option<BufferMetadata> {
        editor::buffer_info()
    }

    /// Read the document text as it was at the start of this invocation.
    pub fn buffer_text(&self) -> Result<String> {
        editor::buffer_text()
    }

    /// Show a status message after a command succeeds.
    pub fn message(&self, text: &str) -> Result {
        editor::message(text)
    }

    /// Replace this command's or hook's findings. An empty slice clears them.
    /// For file positions, run a tool first and report against its saved files.
    pub fn set_diagnostics(&self, findings: &[Diagnostic]) -> Result {
        editor::set_diagnostics(findings)
    }

    /// Return the workspace root for this invocation.
    pub fn workspace_root(&self) -> Result<String> {
        editor::workspace_root()
    }

    /// Queue a program and its arguments to start after a successful workspace-open hook.
    /// Background processes discard stdout and stderr.
    pub fn spawn_process(&self, argv: &[impl AsRef<str>]) -> Result {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::spawn(&argv)
    }

    /// Run a program in a trusted workspace. Picker callbacks run from the workspace root.
    /// Commands and document hooks run from the saved file's directory. Both output streams
    /// are captured, up to 512 KiB per stream.
    pub fn run_process(&self, argv: &[impl AsRef<str>]) -> Result<ProcessOutput> {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::run(&argv)
    }

    /// Run a program with the same limits as [Self::run_process] and choose which streams to keep.
    pub fn run_process_with(
        &self,
        argv: &[impl AsRef<str>],
        options: ProcessOptions,
    ) -> Result<ProcessOutput> {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::run_with_options(&argv, options)
    }

    /// Look up the innermost matching syntax tag at the cursor.
    pub fn find_runnable(&self, kind: &str, name_pattern: &str) -> Result<Option<String>> {
        syntax::find_runnable(kind, name_pattern)
    }

    /// Queue one picker to open after the command succeeds. Its callbacks receive `args`.
    pub fn open_picker(&self, picker: &Picker, title: &str, args: &[String]) -> Result {
        ui::open_picker(&ui::PickerSpec {
            provider: picker.provider.clone(),
            title: title.to_owned(),
            args: args.to_vec(),
        })
    }
}
