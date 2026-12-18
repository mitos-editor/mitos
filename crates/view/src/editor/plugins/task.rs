//! Capture invocation context and apply effects returned by plugins.

use std::{path::Path, sync::Arc};

use anyhow::{Context as _, Result};
use event::cancelable_future;
use plugins::{
    CommandOutput, Completion, DiagnosticUpdate, DocumentContext, ExecutionContext, Invocation,
    PluginEvent, ToolContext,
};

use super::tool::{FileStamps, ToolTarget};
use super::PluginPicker;
use crate::{editing, DocumentId, Editor, ViewId};

/// A command or hook with the editor context it needs to run on a worker.
pub struct PluginTask {
    target: ToolTarget,
    document: Option<DocumentContext>,
    syntax: Option<SyntaxContext>,
    invocation: Invocation,
}

struct SyntaxContext {
    syntax: language::Syntax,
    loader: Arc<language::syntax::Loader>,
    cursor: usize,
}

struct Report {
    stamps: FileStamps,
    completion: Completion,
}

/// A completed or cancelled task to finish on the editor thread.
pub struct FinishedPlugin {
    target: ToolTarget,
    report: Option<Result<Report>>,
}

/// The UI request returned after the editor applies a plugin's effects.
pub struct PluginOutcome {
    pub picker: Option<PluginPicker>,
}

impl PluginTask {
    /// Run the callback off the editor thread and collect its effects for later application.
    pub async fn run(self) -> FinishedPlugin {
        let report = cancelable_future(
            execute(&self.target, self.document, self.syntax, self.invocation),
            &self.target.cancel,
        )
        .await;
        FinishedPlugin {
            target: self.target,
            report,
        }
    }
}

impl Editor {
    /// Capture the focused document and selections for an interactive command.
    pub fn prepare_plugin_command(
        &mut self,
        name: String,
        args: Vec<String>,
    ) -> Result<PluginTask> {
        let invocation = self.plugins.prepare(&name, args)?;
        let (view, doc) = current_ref!(self);
        self.prepare_plugin_task(name, invocation, doc.id(), Some(view.id))
    }

    /// Use the triggering document for a document hook and the workspace for a workspace hook.
    pub(super) fn prepare_plugin_hook(
        &mut self,
        name: String,
        document: Option<DocumentId>,
        event: PluginEvent,
    ) -> Result<PluginTask> {
        let invocation = self.plugins.prepare_hook(&name, event)?;
        if let Some(document) = document {
            self.prepare_plugin_task(name, invocation, document, None)
        } else {
            Ok(PluginTask {
                target: self.prepare_plugin_tool_target(name, None),
                document: None,
                syntax: None,
                invocation,
            })
        }
    }

    fn prepare_plugin_task(
        &mut self,
        name: String,
        invocation: Invocation,
        document: DocumentId,
        view: Option<ViewId>,
    ) -> Result<PluginTask> {
        let doc = self
            .document(document)
            .context("plugin document is closed")?;
        let selection = view.map(|view| doc.selection(view).clone());
        let syntax = selection.as_ref().and_then(|selection| {
            let syntax = doc.syntax()?.clone();
            Some(SyntaxContext {
                syntax,
                loader: doc.plugin_syntax_loader(),
                cursor: selection.primary().cursor(doc.text().slice(..)),
            })
        });
        let context = DocumentContext {
            text: doc.text().clone(),
            selection,
            language: doc.language_name().map(str::to_owned),
            file_name: doc
                .path()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
                .map(str::to_owned),
            binary: doc.is_binary(),
        };
        let target = self.prepare_plugin_tool_target(name, Some(document));
        Ok(PluginTask {
            target,
            document: Some(context),
            syntax,
            invocation,
        })
    }

    /// Apply the command's effects. Set `current` when the original view, text,
    /// and selections still match. File findings have their own validity checks.
    pub fn finish_plugin_command(
        &mut self,
        finished: FinishedPlugin,
        current: bool,
    ) -> Result<Option<PluginOutcome>> {
        let document = current.then(|| current_ref!(self).1.id());
        self.finish_plugin_task(finished, document, current)
    }

    pub(super) fn finish_plugin_hook(
        &mut self,
        finished: FinishedPlugin,
        document: Option<DocumentId>,
    ) -> Result<bool> {
        self.finish_plugin_task(finished, document, false)
            .map(|outcome| outcome.is_some())
    }

    fn finish_plugin_task(
        &mut self,
        finished: FinishedPlugin,
        document: Option<DocumentId>,
        interactive: bool,
    ) -> Result<Option<PluginOutcome>> {
        let FinishedPlugin { target, report } = finished;
        if target.cancel.is_canceled() {
            return Ok(None);
        }
        let Some(report) = report else {
            return Ok(None);
        };
        let Report { stamps, completion } = report?;
        let Some(mut output) = self.plugins.finish(completion).transpose()? else {
            return Ok(None);
        };
        let picker = if interactive {
            self.plugins
                .take_picker(&target.name, &mut output)
                .map(|picker| (picker, target.workspace.clone()))
        } else {
            None
        };
        let CommandOutput {
            status,
            replace_selections,
            diagnostics,
            background_processes,
            ..
        } = output;

        if !background_processes.is_empty() {
            self.plugin_background.start(
                &target.name,
                &target.workspace,
                self.workspace_trust.clone(),
                background_processes,
            )?;
        }
        match diagnostics {
            Some(DiagnosticUpdate::Clear) => {
                self.clear_tool_diagnostics(&target.name);
                if let Some(document) = document {
                    self.publish_buffer_plugin_diagnostics(&target.name, document, Vec::new());
                }
            }
            Some(DiagnosticUpdate::Buffer(findings)) => {
                if let Some(document) = document {
                    self.clear_tool_diagnostics(&target.name);
                    self.publish_buffer_plugin_diagnostics(&target.name, document, findings);
                }
            }
            Some(DiagnosticUpdate::Files(findings)) if target.is_trusted() => {
                if let Some(document) = document {
                    self.publish_buffer_plugin_diagnostics(&target.name, document, Vec::new());
                }
                self.publish_plugin_file_findings(target, stamps, findings);
            }
            _ => (),
        }
        if interactive {
            if let Some(replacements) = replace_selections {
                let scroll_padding = self.config().scroll.padding;
                let (view, doc) = current!(self);
                if editing::replace_selection_contents(doc, view.id, &replacements, 1)? {
                    view.sync_changes(doc);
                    view.ensure_cursor_in_view(doc, scroll_padding);
                }
            }
            if let Some(status) = status {
                self.set_status(status);
            }
        }
        Ok(Some(PluginOutcome {
            picker: picker.map(|(picker, workspace)| self.start_plugin_picker(picker, workspace)),
        }))
    }
}

async fn execute(
    target: &ToolTarget,
    document: Option<DocumentContext>,
    syntax: Option<SyntaxContext>,
    invocation: Invocation,
) -> Result<Report> {
    let source = document.as_ref().map(|doc| doc.text.clone());
    let (run_process, capture) = target.process_runner();
    let context = ExecutionContext {
        document,
        workspace: target.workspace.to_str().map(str::to_owned),
        workspace_trusted: target.is_trusted(),
        tools: ToolContext {
            find_runnable: Box::new(move |kind, pattern| {
                let ctx = syntax.as_ref()?;
                let text = source.as_ref()?.slice(..);
                let byte = text.char_to_byte_idx(ctx.cursor) as u32;
                language::tags::tags_in_range(&ctx.syntax, &ctx.loader, text, None, byte..=byte)
                    .filter(|tag| {
                        tag.start <= ctx.cursor
                            && ctx.cursor < tag.end
                            && tag.kind.as_str() == kind
                            && pattern.is_match(&tag.name)
                    })
                    .min_by_key(|tag| tag.end - tag.start)
                    .map(|tag| tag.name)
            }),
            run_process,
        },
    };
    let completion = tokio::task::spawn_blocking(move || invocation.run(context)).await?;
    let stamps = capture.unchanged_files().await?;
    Ok(Report { stamps, completion })
}
