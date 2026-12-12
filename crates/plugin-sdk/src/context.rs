use crate::{
    __private::bindings::mitos::plugin::{editor, process, syntax},
    Result,
};

pub use editor::{BufferSnapshot, Diagnostic, FilePosition, Location, Range, Severity};
pub use process::ProcessOutput;

/// Editor context for one command or hook invocation.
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

    /// Queue a replacement for a zero-based index into the selections.
    pub fn replace_selection(&self, index: usize, text: &str) -> Result {
        editor::replace_selection(
            u32::try_from(index).map_err(|_| "invalid selection index")?,
            text,
        )
    }

    /// Read the document at the start of this invocation.
    pub fn buffer(&self) -> Result<BufferSnapshot> {
        editor::buffer()
    }

    /// Show a status message after a command succeeds.
    pub fn message(&self, text: &str) -> Result {
        editor::message(text)
    }

    /// Remove earlier diagnostic findings from this command or hook.
    pub fn clear_diagnostics(&self) -> Result {
        editor::clear_diagnostics()
    }

    /// Queue a diagnostic for publication.
    pub fn report_diagnostic(&self, finding: &Diagnostic) -> Result {
        editor::report_diagnostic(finding)
    }

    /// Return the workspace root for this invocation.
    pub fn workspace_root(&self) -> Result<String> {
        editor::workspace_root()
    }

    /// Queue a process to start after a successful workspace-open hook.
    pub fn spawn_process(&self, program: &str, args: &[String]) -> Result {
        process::spawn(program, args)
    }

    /// Run a program from the saved file's directory in a trusted workspace.
    pub fn run_process(&self, program: &str, args: &[String]) -> Result<ProcessOutput> {
        process::run(program, args)
    }

    /// Look up the innermost matching syntax tag at the cursor.
    pub fn find_runnable(&self, kind: &str, name_pattern: &str) -> Result<Option<String>> {
        syntax::find_runnable(kind, name_pattern)
    }
}
