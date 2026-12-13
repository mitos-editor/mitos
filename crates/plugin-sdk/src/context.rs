use crate::{
    __private::bindings::mitos::plugin::{editor, process, syntax},
    Result,
};

pub use editor::{BufferMetadata, Diagnostic, FilePosition, Location, Range, Severity};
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

    /// Queue one replacement per nonempty selection, in document order.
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

    /// Replace the diagnostic findings from this command or hook. An empty slice clears them.
    pub fn set_diagnostics(&self, findings: &[Diagnostic]) -> Result {
        editor::set_diagnostics(findings)
    }

    /// Return the workspace root for this invocation.
    pub fn workspace_root(&self) -> Result<String> {
        editor::workspace_root()
    }

    /// Queue a program and its arguments to start after a successful workspace-open hook.
    pub fn spawn_process(&self, argv: &[impl AsRef<str>]) -> Result {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::spawn(&argv)
    }

    /// Run a program and its arguments from the saved file's directory in a trusted workspace.
    pub fn run_process(&self, argv: &[impl AsRef<str>]) -> Result<ProcessOutput> {
        let argv: Vec<_> = argv.iter().map(|arg| arg.as_ref().to_owned()).collect();
        process::run(&argv)
    }

    /// Look up the innermost matching syntax tag at the cursor.
    pub fn find_runnable(&self, kind: &str, name_pattern: &str) -> Result<Option<String>> {
        syntax::find_runnable(kind, name_pattern)
    }
}
