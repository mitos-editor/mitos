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

/// A provider bound to the package instance and arguments that opened the picker.
/// The frontend owns cancellation and decides whether a result is still current.
#[derive(Clone)]
pub struct PickerSession {
    package: Arc<Package>,
    runner: Arc<Runner>,
    spec: Arc<PickerSpec>,
}

impl PickerSession {
    pub(super) fn new(package: Arc<Package>, runner: Arc<Runner>, spec: PickerSpec) -> Self {
        Self {
            package,
            runner,
            spec: Arc::new(spec),
        }
    }

    pub fn package_id(&self) -> &str {
        &self.package.id
    }

    pub fn title(&self) -> &str {
        &self.spec.title
    }

    /// Fixed choices use the native picker matcher and never start a worker.
    pub fn items(&self) -> Option<Vec<PickerItem>> {
        match &self.spec.source {
            PickerSource::Items(choices) => {
                Some(choices.iter().map(|choice| choice.item.clone()).collect())
            }
            PickerSource::Dynamic(_) => None,
        }
    }

    /// Wait for a worker and validate the returned batch before passing it to the frontend.
    pub async fn search(
        &self,
        query: String,
        context: ExecutionContext,
    ) -> Result<Vec<PickerItem>> {
        ensure!(
            query.len() <= MAX_STATUS_BYTES,
            "plugin picker query is too long"
        );
        let rows = self
            .run(move |runtime, spec| runtime.search_picker(spec, &query, context))
            .await?;
        validate_rows(rows.iter())?;
        Ok(rows)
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
        let action = self
            .run(move |runtime, spec| runtime.accept_picker(spec, &id, context))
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
        let package = self.package.clone();
        let runner = self.runner.clone();
        let spec = self.spec.clone();
        let package_permit = package.available.clone().acquire_owned().await?;
        let editor_permit = runner.available.clone().acquire_owned().await?;
        tokio::task::spawn_blocking(move || {
            // Hold the slots until Wasm returns, even if the request is dropped.
            let _permits = (package_permit, editor_permit);
            let PickerSource::Dynamic(provider) = &spec.source else {
                anyhow::bail!("fixed plugin choices are filtered locally");
            };
            package.call(&runner, |runtime| callback(runtime, provider))
        })
        .await?
    }
}

pub(super) fn validate_spec(spec: &PickerSpec) -> Result<()> {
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

fn validate_action(action: &PickerAction) -> Result<usize> {
    let field = match action {
        PickerAction::Message(text) | PickerAction::OpenUrl(text) => text,
        PickerAction::OpenFile(target) => {
            ensure!(
                target.line != Some(0)
                    && std::path::Path::new(&target.path)
                        .components()
                        .all(|part| matches!(
                            part,
                            std::path::Component::Normal(_) | std::path::Component::CurDir
                        )),
                "expected a workspace-relative file and one-based line"
            );
            &target.path
        }
    };
    ensure!(valid_field(field), "invalid plugin picker action");
    Ok(field.len())
}

fn validate_rows<'a>(rows: impl ExactSizeIterator<Item = &'a PickerItem>) -> Result<usize> {
    ensure!(rows.len() <= MAX_ITEMS, "too many plugin picker rows");
    let mut ids = HashSet::new();
    let mut bytes = 0;
    for row in rows {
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
