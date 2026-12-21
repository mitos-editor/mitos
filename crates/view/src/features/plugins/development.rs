//! Editor policy for building a local package.
use crate::{features::process, Editor};
use anyhow::{ensure, Context as _, Result};
use plugins::PreparedPackage;
use std::path::Path;
use workspace::{trust::TrustQuery, ResolvedWorkspace};

impl Editor {
    /// Check trust for the source workspace, which may differ from the active workspace.
    pub fn prepare_plugin_development(
        &self,
        source: &Path,
        id: Option<&str>,
    ) -> Result<impl std::future::Future<Output = Result<PreparedPackage>> + Send + use<>> {
        let directory = stdx::path::canonicalize_existing(source);
        ensure!(directory.is_dir(), "expected a plugin source directory");
        let id = match id {
            Some(id) => {
                ensure!(plugins::is_package_name(id), "invalid plugin package name");
                id
            }
            None => plugins::package_name(&directory)?,
        };
        let workspace = ResolvedWorkspace::resolve(&directory);
        ensure!(
            self.workspace_trust
                .query(workspace.root(), TrustQuery::PluginProcess)
                .is_trusted(),
            "trust the plugin source workspace before building it"
        );
        let id = id.to_owned();
        let build = self.plugin_package_loader()?.build(directory, id);
        Ok(async move {
            let output = process::limited_output(
                build.command().into(),
                process::OutputLimits::capture(plugins::BUILD_OUTPUT_LIMIT),
            )
            .await
            .context("building Rust plugin with cargo")?;
            tokio::task::spawn_blocking(move || build.finish(output)).await?
        })
    }
}
