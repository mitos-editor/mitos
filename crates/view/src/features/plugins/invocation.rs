//! Capture invocation context and apply effects returned by plugins.

use std::{path::Path, sync::Arc, time::SystemTime};

use anyhow::{Context as _, Result};
use event::cancelable_future;
use plugins::{
    CommandOptions, CommandOutput, Completion, DocumentContext, DocumentEffect, ExecutionContext,
    Invocation, PluginEvent,
};

use super::tool::ToolTarget;
use super::PluginPicker;
use crate::features::diagnostics::FileReport;
use crate::{editing, features::request::CommandTarget, Document, DocumentId, Editor, ViewId};

/// A command or hook with the editor context it needs to run on a worker.
pub struct PluginTask {
    pub(super) target: ToolTarget,
    command: Option<CommandTarget>,
    pub(super) document: Option<DocumentContext>,
    invocation: Invocation,
}

struct SyntaxContext {
    syntax: language::Syntax,
    loader: Arc<language::syntax::Loader>,
}

impl Document {
    pub(super) fn plugin_syntax(&self) -> Option<Box<dyn plugins::SyntaxProvider>> {
        Some(Box::new(SyntaxContext {
            syntax: self.syntax()?.clone(),
            loader: self.plugin_syntax_loader(),
        }))
    }
}

impl plugins::SyntaxProvider for SyntaxContext {
    fn nodes(
        &self,
        text: editor_core::RopeSlice<'_>,
        kind: &str,
        span: std::ops::Range<usize>,
    ) -> Result<Vec<plugins::SyntaxNode>> {
        let start = text.char_to_byte_idx(span.start) as u32;
        let end = text.char_to_byte_idx(span.end) as u32;
        let tree = self.syntax.tree_for_byte_range(start, end);
        let mut cursor = tree.root_node().walk();
        let mut matches = Vec::new();
        // Walk only intersecting subtrees. Bound native work independently of Wasm fuel.
        for _ in 0..65536 {
            let node = cursor.node();
            if node.start_byte() >= end {
                return Ok(matches);
            }
            if node.end_byte() > start {
                if node.is_named()
                    && node.kind() == kind
                    && node.start_byte() >= start
                    && node.end_byte() <= end
                {
                    anyhow::ensure!(
                        matches.len() < 1024,
                        "more than 1024 syntax matches, narrow the range"
                    );
                    matches.push(plugins::SyntaxNode {
                        kind: kind.into(),
                        range: plugins::TextRange {
                            start: text.byte_to_char_idx(node.start_byte() as usize) as u32,
                            end: text.byte_to_char_idx(node.end_byte() as usize) as u32,
                        },
                    });
                }
                // Skip siblings before the range so a narrow query near the end
                // of a long list does not spend its visit budget on the prefix.
                if cursor.goto_first_child_for_byte(start).is_some() {
                    continue;
                }
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    return Ok(matches);
                }
            }
        }
        anyhow::bail!("syntax query too large, narrow the range")
    }

    fn syntax_path(
        &self,
        text: editor_core::RopeSlice<'_>,
        offset: usize,
    ) -> Vec<plugins::SyntaxNode> {
        let byte = text.char_to_byte_idx(offset) as u32;
        let node = self
            .syntax
            .named_descendant_for_byte_range(byte, byte.saturating_add(1));
        std::iter::successors(node, |node| node.parent())
            .filter(|node| node.is_named())
            .take(64)
            .map(|node| plugins::SyntaxNode {
                kind: node.kind().to_owned(),
                range: plugins::TextRange {
                    start: text.byte_to_char_idx(node.start_byte() as usize) as u32,
                    end: text.byte_to_char_idx(node.end_byte() as usize) as u32,
                },
            })
            .collect()
    }

    fn tag_at_cursor(
        &self,
        text: editor_core::RopeSlice<'_>,
        cursor: usize,
        kind: &str,
        pattern: &editor_core::regex::Regex,
    ) -> Option<plugins::SyntaxTag> {
        let byte = text.char_to_byte_idx(cursor) as u32;
        language::tags::tags_in_range(&self.syntax, &self.loader, text, None, byte..=byte)
            .filter(|tag| {
                tag.start <= cursor
                    && cursor < tag.end
                    && tag.kind.as_str() == kind
                    && pattern.is_match(&tag.name)
            })
            .min_by_key(|tag| tag.end - tag.start)
            .map(|tag| plugins::SyntaxTag {
                name: tag.name,
                kind: kind.to_owned(),
                range: plugins::TextRange {
                    start: tag.start as u32,
                    end: tag.end as u32,
                },
            })
    }
}

struct Report {
    files: FileReport,
    completion: Completion,
}

/// A completed or cancelled task to finish on the editor thread.
pub struct FinishedPlugin {
    target: ToolTarget,
    command: Option<CommandTarget>,
    report: Option<Result<Report>>,
}

/// The UI request returned after the editor applies a plugin's effects.
pub struct PluginOutcome {
    pub prompt: Option<plugins::PromptRequest>,
    pub picker: Option<PluginPicker>,
}

impl PluginTask {
    /// Run the callback off the editor thread and collect its effects for later application.
    pub async fn run(self) -> FinishedPlugin {
        let report = cancelable_future(
            execute(&self.target, self.document, self.invocation),
            &self.target.cancel,
        )
        .await;
        FinishedPlugin {
            target: self.target,
            command: self.command,
            report,
        }
    }
}

impl Editor {
    /// Check the same constraints for discovery, bindings and invocation.
    pub fn plugin_command_available(&self, command: &plugins::Command) -> bool {
        let (view, doc) = current_ref!(self);
        let rules = &command.rules;
        rules
            .language
            .as_deref()
            .is_none_or(|lang| doc.language_name() == Some(lang))
            && rules.filename.as_ref().is_none_or(|pattern| {
                doc.path().and_then(Path::file_name).is_some_and(|name| {
                    globset::Glob::new(pattern)
                        .is_ok_and(|glob| glob.compile_matcher().is_match(name))
                })
            })
            && rules.inside.as_deref().is_none_or(|kind| {
                let text = doc.text().slice(..);
                let pos = doc.selection(view.id).primary().cursor(text);
                let byte = text.char_to_byte_idx(pos) as u32;
                doc.syntax().is_some_and(|syntax| {
                    let node = syntax.named_descendant_for_byte_range(byte, byte.saturating_add(1));
                    std::iter::successors(node, |n| n.parent())
                        .take(64)
                        .any(|n| n.is_named() && n.kind() == kind)
                })
            })
            && (!rules.selection || doc.selection(view.id).iter().any(|r| !r.is_empty()))
    }

    /// Capture the focused document and selections for an interactive command.
    pub fn prepare_plugin_command(
        &mut self,
        name: String,
        args: Vec<String>,
    ) -> Result<PluginTask> {
        self.prepare_plugin_command_with(name, args, CommandOptions::EMPTY)
    }

    pub fn prepare_plugin_command_with(
        &mut self,
        name: String,
        args: Vec<String>,
        options: CommandOptions,
    ) -> Result<PluginTask> {
        if let Some(command) = self.plugin_commands().get(&name) {
            anyhow::ensure!(
                self.plugin_command_available(command),
                "'{name}' is unavailable for this document or selection"
            );
        }
        let invocation = self
            .plugins
            .registry
            .prepare_command(&name, args, options)?;
        self.prepare_plugin_command_task(name, invocation)
    }

    pub fn prepare_plugin_response(
        &mut self,
        name: String,
        handler: u32,
        value: String,
    ) -> Result<PluginTask> {
        let command = self
            .plugin_commands()
            .get(&name)
            .context("unknown plugin command")?;
        anyhow::ensure!(
            self.plugin_command_available(command),
            "command no longer available"
        );
        let invocation = self
            .plugins
            .registry
            .prepare_response(&name, handler, value)?;
        self.prepare_plugin_command_task(name, invocation)
    }

    /// Use the triggering document for a document hook and the workspace for a workspace hook.
    pub(super) fn prepare_plugin_hook(
        &mut self,
        name: String,
        document: Option<DocumentId>,
        event: PluginEvent,
    ) -> Result<PluginTask> {
        let invocation = self.plugins.registry.prepare_hook(&name, event)?;
        if let Some(document) = document {
            let focus = self
                .tree
                .try_get(self.tree.focus())
                .filter(|v| {
                    v.document_id() == document
                        && !matches!(event, PluginEvent::DocumentOpen | PluginEvent::PostSave)
                })
                .map(|v| v.id);
            let mut task = self.prepare_plugin_task(name, invocation, document, focus)?;
            // Document-wide results remain valid when the cursor moves.
            if event == PluginEvent::DocumentChange {
                task.command = None;
            }
            Ok(task)
        } else {
            Ok(PluginTask {
                target: {
                    let mut target = self.prepare_plugin_tool_target(name, None);
                    if event == PluginEvent::WorkspaceOpen {
                        target.directory = Some(target.workspace.clone());
                    }
                    target
                },
                command: None,
                document: None,
                invocation,
            })
        }
    }

    /// Capture sibling files for commands and their responses, never for document hooks.
    fn prepare_plugin_command_task(
        &mut self,
        name: String,
        invocation: Invocation,
    ) -> Result<PluginTask> {
        let (view, doc) = current_ref!(self);
        let mut task = self.prepare_plugin_task(name, invocation, doc.id(), Some(view.id))?;
        if let Some(context) = &mut task.document {
            context.open_files =
                self.open_plugin_files(&task.target.workspace, &mut task.target.open_files);
        }
        Ok(task)
    }

    fn open_plugin_files(
        &self,
        root: &Path,
        versions: &mut std::collections::BTreeMap<String, (DocumentId, i32)>,
    ) -> std::collections::BTreeMap<String, plugins::OpenFileSnapshot> {
        self.documents()
            .filter_map(|doc| {
                let path = doc.path()?.strip_prefix(root).ok()?.to_str()?;
                if doc.is_binary() || doc.is_virtual() || doc.workspace_root() != root {
                    return None;
                }
                versions.insert(path.to_owned(), (doc.id(), doc.version()));
                Some((
                    path.to_owned(),
                    plugins::OpenFileSnapshot {
                        text: doc.text().clone(),
                        language: doc.language_name().map(str::to_owned),
                        modified: doc.is_modified(),
                    },
                ))
            })
            // Leave the command usable, but reject reads rather than returning a partial list.
            .take(plugins::MAX_OPEN_FILES + 1)
            .collect()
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
        let context = DocumentContext {
            mode: view.map(|_| self.mode().to_string()),
            syntax: selection.as_ref().and_then(|_| doc.plugin_syntax()),
            ..doc.plugin_document(doc.text(), selection)
        };
        let target = self.prepare_plugin_tool_target(name, Some(document));
        Ok(PluginTask {
            command: view.map(|_| CommandTarget::capture(self, target.cancel.clone())),
            target,
            document: Some(context),
            invocation,
        })
    }

    /// Only a current command may update the selection or resume its caller.
    /// Saved-file diagnostics have their own version checks even after focus changes.
    pub fn finish_plugin_command(
        &mut self,
        finished: FinishedPlugin,
    ) -> Result<Option<PluginOutcome>> {
        let command = finished.command.as_ref().expect("interactive command");
        let current = command.is_current(self);
        let document = current.then(|| command.document_id());
        let outcome = self.finish_plugin_task(finished, document, current);
        if current {
            outcome
        } else {
            Ok(None)
        }
    }

    pub(super) fn finish_plugin_hook(
        &mut self,
        finished: FinishedPlugin,
        document: Option<DocumentId>,
    ) -> Result<bool> {
        if finished
            .command
            .as_ref()
            .is_some_and(|target| !target.is_current(self))
        {
            return Ok(false);
        }
        self.finish_plugin_task(finished, document, false)
            .map(|outcome| outcome.is_some())
    }

    fn apply_plugin_file_edits(
        &mut self,
        target: &ToolTarget,
        changes: std::collections::BTreeMap<String, editor_core::Transaction>,
    ) -> Result<()> {
        anyhow::ensure!(target.is_trusted(), "workspace is no longer trusted");
        // Validate the entire batch before touching the first document.
        let mut prepared = Vec::with_capacity(changes.len());
        for (path, transaction) in changes {
            let &(id, version) = target
                .open_files
                .get(&path)
                .context("unknown workspace file")?;
            let doc = self.document(id).context("workspace file was closed")?;
            anyhow::ensure!(
                doc.path() == Some(target.workspace.join(&path).as_path())
                    && doc.workspace_root() == target.workspace
                    && doc.version() == version,
                "workspace file changed: {path}"
            );
            doc.validate_changes(transaction.changes())?;
            prepared.push((id, version, transaction));
        }
        for (id, version, transaction) in prepared {
            self.apply_document_changes(id, version, transaction.changes())?;
        }
        Ok(())
    }

    fn finish_plugin_task(
        &mut self,
        finished: FinishedPlugin,
        document: Option<DocumentId>,
        interactive: bool,
    ) -> Result<Option<PluginOutcome>> {
        let FinishedPlugin { target, report, .. } = finished;
        if target.cancel.is_canceled() {
            return Ok(None);
        }
        let Some(report) = report else {
            return Ok(None);
        };
        let Report { files, completion } = report?;
        let Some(mut output) = self.plugins.registry.finish(completion).transpose()? else {
            return Ok(None);
        };
        let picker = if interactive {
            self.plugins
                .registry
                .take_picker(&target.name, &mut output)
                .map(|picker| (picker, target.workspace.clone()))
        } else {
            None
        };
        let prompt = output.prompt.take();
        let CommandOutput {
            status,
            document: effect,
            background_processes,
            ..
        } = output;

        if !background_processes.is_empty() {
            self.plugins.background.start(
                &target.name,
                &target.workspace,
                self.workspace_trust.clone(),
                background_processes,
            )?;
        }
        if !output.decorations.is_empty()
            && let Some(id) = document
            && let Some(doc) = self.document_mut(id)
            && let Some((package, _)) = target.name.split_once('.')
        {
            for (layer, items) in output.decorations {
                doc.set_plugin_decorations(&format!("{package}.{layer}"), items);
            }
        }
        let refresh_view = match effect {
            Some(DocumentEffect::Diagnostics { group, update }) => {
                self.publish_plugin_diagnostics(&target, document, group, update, files);
                false
            }
            None => false,
            Some(_) if !interactive => false,
            Some(DocumentEffect::ReplaceSelections(replacements)) => {
                let (view, doc) = current!(self);
                editing::replace_selection_contents(doc, view.id, &replacements, 1)?
            }
            Some(DocumentEffect::SetSelection(selection)) => {
                let (view, doc) = current!(self);
                doc.set_selection(view.id, selection);
                true
            }
            Some(DocumentEffect::EditFiles(changes)) => {
                self.apply_plugin_file_edits(&target, changes)?;
                true
            }
            Some(DocumentEffect::Edit(transaction)) => {
                let (view, doc) = current!(self);
                editing::apply(doc, &transaction, view.id)?;
                doc.commit_changes();
                true
            }
        };
        if refresh_view {
            let scroll_padding = self.config().scroll.padding;
            let (view, doc) = current!(self);
            view.sync_changes(doc);
            view.ensure_cursor_in_view(doc, scroll_padding);
        }
        if interactive && let Some(entries) = output.quicklist {
            use crate::quicklist::{QuicklistEntry, QuicklistPosition, QuicklistTarget};
            self.replace_quicklist(
                entries
                    .into_iter()
                    .map(|(path, start)| QuicklistEntry {
                        target: QuicklistTarget::Path(path),
                        position: QuicklistPosition::LineRange { start, end: start },
                    })
                    .collect(),
            );
        }
        if let Some(label) = output.statusline
            && let Some((package, _)) = target.name.split_once('.')
        {
            if label.is_empty() {
                self.plugins.statusline.remove(package);
            } else {
                self.plugins
                    .statusline
                    .insert(package.to_owned(), (target.workspace.clone(), label));
            }
        }
        if output.refresh_providers
            && let Some((package, _)) = target.name.split_once('.')
        {
            self.refresh_open_plugin_providers(Some(package));
        }
        if interactive && let Some(status) = status {
            self.set_status(status);
        }
        Ok(Some(PluginOutcome {
            prompt,
            picker: picker.map(|(picker, workspace)| {
                self.start_plugin_picker(target.name, picker, workspace)
            }),
        }))
    }
}

async fn execute(
    target: &ToolTarget,
    document: Option<DocumentContext>,
    invocation: Invocation,
) -> Result<Report> {
    let directory = target.directory.clone();
    let workspace = target.workspace.clone();
    // Dropping this future cancels tools even if the blocking Wasm worker is still running.
    let mut lifetime = event::TaskController::new();
    let cancel = lifetime.restart();

    let context = ExecutionContext {
        settings: target.settings.clone(),
        document,
        workspace: target.workspace.to_str().map(str::to_owned),
        workspace_trusted: target.is_trusted(),
        jobs: Some(target.jobs(cancel.clone())),
        run_process: target.process_runner(cancel),
    };
    Ok(tokio::task::spawn_blocking(move || {
        let started = SystemTime::now();
        let completion = invocation.run(context);
        let files = match completion.file_findings() {
            Some((base, findings)) => {
                let directory = match base {
                    plugins::WorkingDirectory::Workspace => Some(workspace.as_path()),
                    plugins::WorkingDirectory::Current => directory.as_deref(),
                };
                super::diagnostics::file_report(directory, started, findings)
            }
            None => FileReport::default(),
        };
        Report { files, completion }
    })
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use plugins::SyntaxProvider as _;

    #[test]
    fn syntax_nodes_are_contained_in_the_requested_character_range() -> Result<()> {
        let loader = Arc::new(language::loader::default_lang_loader(
            loader::syntax::Resources::default(),
        ));
        let source = editor_core::Rope::from("fn π() { first(); second(); third(); }");
        let text = source.slice(..);
        let language = loader.language_for_name("rust").unwrap();
        let syntax = language::Syntax::new(text, language, &loader).unwrap();
        let context = SyntaxContext { syntax, loader };
        let nodes = context.nodes(text, "call_expression", 10..29)?;
        assert_eq!(nodes.len(), 1);
        assert_eq!((nodes[0].range.start, nodes[0].range.end), (18, 26));
        Ok(())
    }
}
