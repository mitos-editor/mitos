//! Select a fixture and its logging convention together. Optional gates and
//! the independent --request-log apply to every scenario in the server loop.
use super::inline_values;
use std::{fs::File, path::PathBuf};

pub(super) enum Scenario {
    Basic,
    FileOperations,
    Rename,
    WorkspaceSymbols,
    DocumentSymbols,
    Formatting,
    EditingHooks,
    Diagnostics(File),
    ActionExecution,
    CodeActions(File),
    StructuralRanges,
    LinkedEditing,
    SemanticTokens,
    CodeLenses,
    InlineValues(inline_values::InlineValues),
    Navigation,
    LanguageFeatures,
    SignatureHelp(File),
    InlineCompletion(File),
    Completion(File),
    FormattingCallback,
    Lifecycle(Option<PathBuf>),
}

// Most fixtures record every message. A few expect only selected requests
// or their parameters, so those scenarios keep the file with their handlers.
pub(super) fn parse(mode: &str, args: &[String]) -> anyhow::Result<(Scenario, Option<File>)> {
    use Scenario::*;
    let log = || -> anyhow::Result<_> {
        let path = args
            .get(2)
            .ok_or_else(|| anyhow::anyhow!("{mode} needs a log path"))?;
        Ok(File::create(path)?)
    };
    let record = |scenario| Ok((scenario, Some(log()?)));
    match mode {
        "--file-operations" => record(FileOperations),
        "--rename" => record(Rename),
        "--workspace-symbols" => record(WorkspaceSymbols),
        "--document-symbols" => Ok((DocumentSymbols, None)),
        "--formatting" => record(Formatting),
        "--editing-hooks" => record(EditingHooks),
        "--diagnostics" => Ok((Diagnostics(log()?), None)),
        "--action-execution" => record(ActionExecution),
        "--code-actions" => Ok((CodeActions(log()?), None)),
        "--structural-ranges" => record(StructuralRanges),
        "--linked-editing" => record(LinkedEditing),
        "--semantic-tokens" => record(SemanticTokens),
        "--code-lenses" => record(CodeLenses),
        "--inline-values" => record(InlineValues(inline_values::InlineValues::new(args))),
        "--navigation" => record(Navigation),
        "--language-features" => record(LanguageFeatures),
        "--signature-help" => Ok((SignatureHelp(log()?), None)),
        "--inline-completion" => Ok((InlineCompletion(log()?), None)),
        "--completion" => Ok((Completion(log()?), None)),
        "--formatting-callback" => Ok((FormattingCallback, None)),
        "--lifecycle" => {
            // The legacy positional gate is optional. Named modifiers may follow
            // the log path directly.
            let gate = args
                .get(3)
                .filter(|arg| !arg.starts_with("--"))
                .map(PathBuf::from);
            record(Lifecycle(gate))
        }
        _ => Ok((Basic, None)),
    }
}
