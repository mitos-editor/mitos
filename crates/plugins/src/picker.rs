//! Run picker callbacks with the same worker limits as commands and hooks.

use std::{collections::HashSet, sync::Arc};

use anyhow::{ensure, Result};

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
        validate_rows(&rows)?;
        Ok(rows)
    }

    /// Resolve a row by its plugin-supplied ID. The frontend applies any returned action.
    pub async fn accept(
        &self,
        id: String,
        context: ExecutionContext,
    ) -> Result<Option<PickerAction>> {
        let action = self
            .run(move |runtime, spec| runtime.accept_picker(spec, &id, context))
            .await?;
        match &action {
            Some(PickerAction::Message(text) | PickerAction::OpenUrl(text)) => {
                ensure!(valid_field(text), "invalid plugin picker action");
            }
            None => (),
        }
        Ok(action)
    }

    async fn run<T: Send + 'static>(
        &self,
        callback: impl FnOnce(&mut Runtime, &PickerSpec) -> wasmtime::Result<std::result::Result<T, String>>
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
            package.call(&runner, |runtime| callback(runtime, &spec))
        })
        .await?
    }
}

pub(super) fn validate_spec(spec: &PickerSpec) -> Result<()> {
    ensure!(
        valid_identifier(&spec.provider) && spec.provider.len() <= MAX_STATUS_BYTES,
        "invalid plugin picker name"
    );
    ensure!(valid_field(&spec.title), "invalid plugin picker title");
    check_strings(&spec.args, MAX_ARGUMENTS, "picker arguments")
}

fn validate_rows(rows: &[PickerItem]) -> Result<()> {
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
    Ok(())
}

fn valid_field(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_STATUS_BYTES && !text.chars().any(char::is_control)
}
