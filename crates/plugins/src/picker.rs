//! Run picker callbacks with the same worker limits as commands and hooks.

use std::{collections::HashSet, sync::Arc};

use crate::runtime::ui::{PickerSource, Provider};
use anyhow::{ensure, Context as _, Result};

use crate::{
    check_strings, package::Package, runtime::Runtime, valid_identifier, ExecutionContext, Runner,
    MAX_ARGUMENTS, MAX_STATUS_BYTES, MAX_TEXT_BYTES,
};

pub(super) use crate::runtime::ui::PickerSpec;
pub use crate::runtime::ui::{PickerAction, PickerItem, PickerTone};

const MAX_ITEMS: usize = 256;
const MAX_DETAILS: usize = 6;
pub type PickerRow = PickerItem;

fn validate_layout(columns: &[String]) -> Result<()> {
    ensure!(
        columns.len() <= 3
            && columns.iter().enumerate().all(|(i, c)| valid_field(c)
                && c.len() <= 48
                && !columns[..i].contains(c)
                && !matches!(c.as_str(), "detail" | "result" | "query")),
        "invalid picker columns"
    );
    Ok(())
}

fn validate_preview(text: &str) -> Result<()> {
    ensure!(
        text.len() <= MAX_TEXT_BYTES
            && !text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')),
        "invalid picker preview"
    );
    Ok(())
}

fn validate_details(options: &PickerItem) -> Result<usize> {
    ensure!(
        options.cells.len() <= 3
            && options.cells.iter().all(|c| !c.contains(char::is_control))
            && options.actions.len() <= 8,
        "invalid picker cells or actions"
    );
    let preview = options.preview.as_deref().unwrap_or_default();
    validate_preview(preview)?;
    let mut bytes = preview.len() + options.cells.iter().map(String::len).sum::<usize>();
    for (label, action) in &options.actions {
        ensure!(valid_field(label), "invalid picker action title");
        bytes += label.len() + validate_action(action)?;
    }
    if let Some(target) = &options.location {
        bytes += validate_action(&PickerAction::OpenFile(target.clone()))?;
    }
    Ok(bytes)
}

/// A provider bound to the package instance and arguments that opened the picker.
/// The frontend owns cancellation and decides whether a result is still current.
#[derive(Clone)]
pub struct PickerSession {
    package: Arc<Package>,
    runner: Arc<Runner>,
    spec: Arc<PickerSpec>,
}

impl crate::Plugins {
    /// Look up the provider now, and acquire a worker only when the prompt actually needs it.
    pub fn argument_suggestions(
        &self,
        command: &str,
        argument: &str,
        input: &str,
        context: ExecutionContext,
    ) -> Option<impl FnOnce() -> Result<Vec<String>> + Send + use<>> {
        let command_spec = self.commands.get(command)?;
        let crate::ArgumentCompletion::Custom(name) = &command_spec
            .required
            .iter()
            .chain(&command_spec.optional)
            .find(|arg| arg.name == argument)?
            .completion
        else {
            return None;
        };
        let name = name.clone();
        let package = self.packages.get(command.split_once('.')?.0)?.clone();
        let runner = self.runner.clone();
        let input = input.to_owned();
        Some(move || {
            ensure!(input.len() <= MAX_STATUS_BYTES, "completion input too long");
            let _package = package.available.clone().try_acquire_owned()?;
            let _worker = runner.available.clone().try_acquire_owned()?;
            let values = package.call(|runtime| runtime.complete(&name, &input, context))?;
            check_strings(&values, MAX_ITEMS, "suggestions")?;
            ensure!(values.iter().all(|v| valid_field(v)), "invalid suggestion");
            Ok(values)
        })
    }
}

impl PickerSession {
    pub(super) fn new(package: Arc<Package>, runner: Arc<Runner>, spec: PickerSpec) -> Self {
        Self {
            package,
            runner,
            spec: Arc::new(spec),
        }
    }

    pub fn select_handler(&self) -> Option<u32> {
        self.spec.select
    }

    pub fn action_handlers(&self) -> &[(String, u32)] {
        &self.spec.actions
    }

    pub fn package_id(&self) -> &str {
        &self.package.id
    }

    pub fn title(&self) -> &str {
        &self.spec.title
    }

    /// Fixed choices use the native picker matcher and never start a worker.
    pub fn columns(&self) -> &[String] {
        &self.spec.columns
    }
    pub fn preview(&self) -> Option<&crate::PreviewMode> {
        self.spec.preview.as_ref()
    }

    pub fn items(&self) -> Option<Vec<PickerRow>> {
        match &self.spec.source {
            PickerSource::Items(choices) => Some(
                choices
                    .iter()
                    .map(|choice| {
                        let mut row = choice.item.clone();
                        if row.location.is_none()
                            && let PickerAction::OpenFile(file) = &choice.action
                        {
                            row.location = Some(file.clone());
                        }
                        row
                    })
                    .collect(),
            ),
            PickerSource::Dynamic(_) => None,
        }
    }

    /// Wait for a worker and validate the returned batch before passing it to the frontend.
    pub async fn search(
        &self,
        query: String,
        page: u32,
        context: ExecutionContext,
    ) -> Result<(Vec<PickerRow>, bool)> {
        ensure!(
            query.len() <= MAX_STATUS_BYTES,
            "plugin picker query is too long"
        );
        let workspace = if matches!(self.spec.preview, Some(crate::PreviewMode::Files)) {
            ensure!(
                context.workspace_trusted,
                "file previews require a trusted workspace"
            );
            Some(
                context
                    .workspace
                    .clone()
                    .context("missing preview workspace")?,
            )
        } else {
            None
        };
        let mut page = self
            .run(move |runtime, spec| runtime.search_picker(spec, &query, page, context))
            .await?;
        validate_rows(page.items.iter())?;
        if let Some(workspace) = workspace {
            page.items = tokio::task::spawn_blocking(move || -> Result<_> {
                let root = std::fs::canonicalize(workspace)?;
                for item in &mut page.items {
                    resolve_preview(&root, item)?;
                }
                Ok(page.items)
            })
            .await??;
        }
        let more = page.has_more && !page.items.is_empty();
        Ok((page.items, more))
    }

    /// Recover the arguments from this picker instance even if another picker uses the same ID.
    pub fn selection(&self, id: String) -> crate::PickerSelection {
        let args = match &self.spec.source {
            PickerSource::Dynamic(provider) => provider.args.clone(),
            PickerSource::Items(_) => Vec::new(),
        };
        crate::PickerSelection { id, args }
    }

    /// Resolve a row by its plugin-supplied ID. The frontend applies any returned action.
    pub async fn accept(
        &self,
        id: String,
        context: ExecutionContext,
    ) -> Result<Option<PickerAction>> {
        if let PickerSource::Items(choices) = &self.spec.source {
            let choice = choices
                .iter()
                .find(|choice| choice.item.id == id)
                .context("unknown plugin picker row")?;
            return Ok(Some(choice.action.clone()));
        }
        let selection = self.selection(id);
        let action = self
            .run(move |runtime, spec| runtime.accept_picker(&spec.name, &selection, context))
            .await?;
        if let Some(action) = &action {
            validate_action(action)?;
        }
        Ok(action)
    }

    async fn run<T: Send + 'static>(
        &self,
        callback: impl FnOnce(&mut Runtime, &Provider) -> wasmtime::Result<std::result::Result<T, String>>
            + Send
            + 'static,
    ) -> Result<T> {
        let spec = self.spec.clone();
        self.on_worker(move |runtime| {
            let PickerSource::Dynamic(provider) = &spec.source else {
                return Ok(Err("fixed plugin choices are filtered locally".into()));
            };
            callback(runtime, provider)
        })
        .await
    }

    pub async fn load_preview(&self, id: String, context: ExecutionContext) -> Result<String> {
        let Some(crate::PreviewMode::Lazy(provider)) = &self.spec.preview else {
            anyhow::bail!("missing preview provider");
        };
        let handler = provider.handler;
        let selection = self.selection(id);
        let text = self
            .on_worker(move |runtime| runtime.preview(handler, &selection, context))
            .await?;
        validate_preview(&text)?;
        Ok(text)
    }

    async fn on_worker<T: Send + 'static>(
        &self,
        callback: impl FnOnce(&mut Runtime) -> wasmtime::Result<std::result::Result<T, String>>
            + Send
            + 'static,
    ) -> Result<T> {
        let package = self.package.clone();
        let runner = self.runner.clone();
        let package_permit = package.available.clone().acquire_owned().await?;
        let editor_permit = runner.available.clone().acquire_owned().await?;
        tokio::task::spawn_blocking(move || {
            // Hold the slots until Wasm returns, even if the request is dropped.
            let _permits = (package_permit, editor_permit);
            package.call(callback)
        })
        .await?
    }
}

/// Row metadata is validated before this worker resolves paths. Never forward a
/// relative preview path to the terminal, which can have a different working directory.
pub(super) fn resolve_preview(root: &std::path::Path, item: &mut PickerItem) -> Result<()> {
    let Some(file) = &mut item.location else {
        return Ok(());
    };
    let path = root.join(&file.path).canonicalize()?;
    ensure!(
        path.starts_with(root) && path.is_file(),
        "expected a file in the current workspace"
    );
    file.path = path
        .into_os_string()
        .into_string()
        .map_err(|_| anyhow::anyhow!("preview path is not UTF-8"))?;
    Ok(())
}

pub(super) fn validate_spec(spec: &PickerSpec) -> Result<()> {
    validate_layout(&spec.columns)?;
    if let Some(
        crate::PreviewMode::Syntax(language)
        | crate::PreviewMode::Lazy(crate::runtime::ui::PreviewProvider {
            language: Some(language),
            ..
        }),
    ) = &spec.preview
    {
        ensure!(
            !language.trim().is_empty()
                && language.len() <= 128
                && !language.contains(char::is_control),
            "invalid preview language"
        );
    }
    ensure!(spec.actions.len() <= 8, "too many picker callbacks");
    for (index, (title, _)) in spec.actions.iter().enumerate() {
        ensure!(
            valid_field(title) && !title.trim().is_empty(),
            "invalid action title"
        );
        ensure!(
            !spec.actions[..index]
                .iter()
                .any(|(label, _)| label == title),
            "duplicate action title"
        );
    }

    ensure!(valid_field(&spec.title), "invalid plugin picker title");
    match &spec.source {
        PickerSource::Dynamic(provider) => {
            ensure!(
                valid_identifier(&provider.name) && provider.name.len() <= MAX_STATUS_BYTES,
                "invalid plugin picker name"
            );
            check_strings(&provider.args, MAX_ARGUMENTS, "picker arguments")
        }
        PickerSource::Items(choices) => {
            let mut bytes = validate_rows(choices.iter().map(|choice| &choice.item))?;
            for choice in choices {
                bytes += validate_action(&choice.action)?;
                ensure!(
                    bytes <= MAX_TEXT_BYTES,
                    "plugin picker choices exceed their byte limit"
                );
            }
            Ok(())
        }
    }
}

/// Resolve the whole batch on the worker so one invalid row leaves the old list intact.
pub(super) fn quicklist(
    workspace: &str,
    files: Vec<crate::runtime::ui::FileTarget>,
) -> Result<Vec<(std::path::PathBuf, usize)>> {
    ensure!(files.len() <= MAX_ITEMS, "too many quicklist entries");
    let root = std::fs::canonicalize(workspace)?;
    let mut bytes = 0;
    let mut entries = Vec::with_capacity(files.len());
    for file in files {
        bytes += file_path(&file)?.len();
        ensure!(bytes <= MAX_TEXT_BYTES, "quicklist exceeds its byte limit");

        let path = root.join(file.path).canonicalize()?;
        ensure!(
            path.starts_with(&root) && path.is_file(),
            "expected a file in the current workspace"
        );
        entries.push((path, file.line.unwrap_or(1) as usize - 1));
    }
    Ok(entries)
}

fn file_path(target: &crate::runtime::ui::FileTarget) -> Result<&str> {
    ensure!(
        valid_field(&target.path)
            && target.line != Some(0)
            && std::path::Path::new(&target.path)
                .components()
                .all(|part| matches!(
                    part,
                    std::path::Component::Normal(_) | std::path::Component::CurDir
                )),
        "expected a workspace-relative file and one-based line"
    );
    Ok(&target.path)
}

fn validate_action(action: &PickerAction) -> Result<usize> {
    let field = match action {
        PickerAction::Message(text) | PickerAction::OpenUrl(text) | PickerAction::Copy(text) => {
            text
        }
        PickerAction::OpenFile(target) => file_path(target)?,
    };
    ensure!(valid_field(field), "invalid plugin picker action");
    Ok(field.len())
}

fn validate_rows<'a>(rows: impl ExactSizeIterator<Item = &'a PickerItem>) -> Result<usize> {
    ensure!(rows.len() <= MAX_ITEMS, "too many plugin picker rows");
    let mut ids = HashSet::new();
    let mut bytes = 0;
    for row in rows {
        bytes += validate_details(row)?;
        ensure!(
            ids.insert(row.id.as_str()),
            "duplicate plugin picker row id"
        );
        ensure!(
            row.details.len() <= MAX_DETAILS,
            "too many plugin picker details"
        );
        for field in [&row.id, &row.label]
            .into_iter()
            .chain(row.details.iter().map(|detail| &detail.text))
        {
            ensure!(valid_field(field), "invalid plugin picker row text");
            bytes += field.len();
        }
        ensure!(
            bytes <= MAX_TEXT_BYTES,
            "plugin picker rows exceed their byte limit"
        );
    }
    Ok(bytes)
}

fn valid_field(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_STATUS_BYTES && !text.chars().any(char::is_control)
}
