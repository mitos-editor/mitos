//! Formatter execution and provider selection for explicit formatting and saves.
use std::{path::Path, sync::Arc};

use command_line::Token;
use editor_core::{Rope, Transaction};
use futures_util::{future::BoxFuture, FutureExt};
use language_config::LanguageServerFeature;
use lsp_client::LanguageServerId;

use super::formatting_options;
use crate::{
    expansion,
    features::process::{self, Error as ProcessError},
    Document, Editor, ViewId,
};

/// The selected provider travels with its request so publication can validate it.
pub(crate) struct PreparedFormat {
    pub plugin: Option<String>,
    pub server: Option<LanguageServerId>,
    pub future: BoxFuture<'static, Result<Transaction, FormatterError>>,
}

impl Document {
    /// The same as [`Self::format`], but only returns formatting changes if auto-formatting
    /// is configured.
    pub fn auto_format(
        &self,
        editor: &Editor,
    ) -> Option<BoxFuture<'static, Result<Transaction, FormatterError>>> {
        self.auto_format_for_view(editor, self.focused_view(editor))
            .map(|format| format.future)
    }

    pub(crate) fn auto_format_for_view(
        &self,
        editor: &Editor,
        origin: Option<ViewId>,
    ) -> Option<PreparedFormat> {
        if self
            .language_config()?
            .auto_format
            .unwrap_or(editor.config().format.on_save)
        {
            self.format_snapshot(editor, self.snapshot(), origin)
        } else {
            None
        }
    }

    /// Compute edits using the configured formatter or the first capable language server.
    pub fn format(
        &self,
        editor: &Editor,
    ) -> Option<BoxFuture<'static, Result<Transaction, FormatterError>>> {
        self.format_snapshot(editor, self.snapshot(), self.focused_view(editor))
            .map(|format| format.future)
    }

    fn focused_view(&self, editor: &Editor) -> Option<ViewId> {
        editor
            .tree
            .try_get(editor.tree.focus())
            .filter(|view| view.doc == self.id())
            .map(|view| view.id)
    }

    pub(crate) fn format_snapshot(
        &self,
        editor: &Editor,
        snapshot: buffer::Snapshot,
        origin: Option<ViewId>,
    ) -> Option<PreparedFormat> {
        if self.is_content_readonly() {
            return None;
        }
        let text = snapshot.text().clone();
        if let Some((fmt_cmd, fmt_args, timeout)) = self
            .language_config()
            .and_then(|c| c.formatter.as_ref())
            .and_then(|formatter| {
                Some((
                    stdx::env::which(&formatter.command).ok()?,
                    &formatter.args,
                    formatter.timeout,
                ))
            })
        {
            log::debug!(
                "formatting '{}' with command '{}', args {fmt_args:?}",
                self.display_name(),
                fmt_cmd.display(),
            );

            let mut process = tokio::process::Command::new(&fmt_cmd);

            let directory = self
                .path()
                .and_then(|path| path.parent())
                .map(Path::to_path_buf)
                .unwrap_or_else(stdx::env::current_working_dir);
            process.current_dir(&directory);

            let expansion = expansion::Context::capture_document(
                editor,
                self,
                origin.and_then(|view| self.try_selection(view)),
                directory,
                &fmt_args.join(" "),
            );
            let fmt_args = fmt_args.clone();
            let formatting_future = async move {
                let expansion = expansion
                    .map_err(|error| FormatterError::ExpansionFailed(error.to_string()))?;
                for content in &fmt_args {
                    let arg = expansion
                        .expand(Token::expand(content), &[])
                        .await
                        .map_err(|error| FormatterError::ExpansionFailed(error.to_string()))?;
                    process.arg(arg.as_ref());
                }
                let output = process::output(process, Some(&text))
                    .await
                    .map_err(|error| match error {
                        ProcessError::Spawn(error) => FormatterError::SpawningFailed {
                            command: fmt_cmd.to_string_lossy().into(),
                            error: error.kind(),
                        },
                        ProcessError::Input(_) => FormatterError::BrokenStdin,
                        ProcessError::Wait(_) => FormatterError::WaitForOutputFailed,
                    })?;

                if !output.status.success() {
                    if !output.stderr.is_empty() {
                        let err = String::from_utf8_lossy(&output.stderr).to_string();
                        log::error!("Formatter error: {}", err);
                        return Err(FormatterError::NonZeroExitStatus(Some(err)));
                    }

                    return Err(FormatterError::NonZeroExitStatus(None));
                } else if !output.stderr.is_empty() {
                    log::debug!(
                        "Formatter printed to stderr: {}",
                        String::from_utf8_lossy(&output.stderr)
                    );
                }

                let str = std::str::from_utf8(&output.stdout)
                    .map_err(|_| FormatterError::InvalidUtf8Output)?;

                Ok(text_diff::compare_ropes(&text, &Rope::from(str)))
            };
            return Some(PreparedFormat {
                plugin: None,
                server: None,
                future: async move {
                    tokio::time::timeout(std::time::Duration::from_secs(timeout), formatting_future)
                        .await
                        .map_err(|_| FormatterError::Timeout(timeout))?
                }
                .boxed(),
            });
        };

        // An explicitly configured external formatter has priority over plugin defaults.
        if let Some(request) = editor.plugin_formatter(self, text.clone()) {
            return Some(PreparedFormat {
                plugin: Some(request.name.clone()),
                server: None,
                future: async move {
                    let result =
                        tokio::time::timeout(std::time::Duration::from_secs(10), request.run())
                            .await
                            .map_err(|_| FormatterError::Timeout(10))?
                            .map_err(|error| FormatterError::Plugin(error.to_string()))?;
                    let plugins::ProviderOutput::Formatted(text_out) = result else {
                        unreachable!("validated formatter")
                    };
                    let formatted = Rope::from(text_out.as_str());
                    Ok(text_diff::compare_ropes(&text, &formatted))
                }
                .boxed(),
            });
        }

        // finds first language server that supports formatting and then formats
        let language_server = self
            .language_servers_with_feature(LanguageServerFeature::Format)
            .next()?;
        let offset_encoding = language_server.offset_encoding();
        let server = language_server.name().to_owned();
        let request = language_server.text_document_formatting(
            self.identifier(),
            formatting_options(self),
            None,
        )?;

        let fut = async move {
            let edits = request
                .await
                .map_err(|error| FormatterError::LanguageServer {
                    server,
                    error: Arc::new(error),
                })?
                .unwrap_or_default();
            crate::language_servers::edits::generate_transaction_from_edits(
                &text,
                edits,
                offset_encoding,
            )
            .map_err(FormatterError::InvalidEdits)
        };
        Some(PreparedFormat {
            plugin: None,
            server: Some(language_server.id()),
            future: fut.boxed(),
        })
    }
}

#[derive(Clone, Debug, thiserror::Error)]
pub enum FormatterError {
    #[error("Plugin formatter failed: {0}")]
    Plugin(String),
    #[error("Language server '{server}' failed to format: {error}")]
    LanguageServer {
        server: String,
        #[source]
        error: Arc<lsp_client::Error>,
    },
    #[error("Failed to expand formatter arguments: {0}")]
    ExpansionFailed(String),
    #[error("Invalid formatter edits: {0}")]
    InvalidEdits(#[source] crate::language_servers::edits::TextEditError),
    #[error("Failed to spawn formatter {command}: {error:?}")]
    SpawningFailed {
        command: String,
        error: std::io::ErrorKind,
    },
    #[error("Formatter timed out after {0} seconds")]
    Timeout(u64),
    #[error("Could not write to formatter stdin")]
    BrokenStdin,
    #[error("Waiting for formatter output failed")]
    WaitForOutputFailed,
    #[error("Invalid UTF-8 formatter output")]
    InvalidUtf8Output,
    #[error("{}", .0.as_ref().map_or_else(|| "Formatter exited with non zero exit status".to_owned(), |output| format!("Formatter error: {output}")))]
    NonZeroExitStatus(Option<String>),
}
