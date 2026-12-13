//! Own the processes requested by workspace-open hooks.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use anyhow::{ensure, Result};
use event::{cancelable_future, TaskController};
use futures_util::future::join_all;
use plugins::BackgroundProcess;
use tokio::{process::Command, sync::Semaphore};
use workspace::trust::{TrustQuery, WorkspaceTrust};

use crate::features::process;

const MAX_BACKGROUND_PROCESSES: usize = 8;
const OUTPUT_BYTES: u64 = 512 * 1024;

pub(in crate::editor) struct BackgroundJobs {
    jobs: BTreeMap<String, TaskController>,
    available: Arc<Semaphore>,
}

impl Default for BackgroundJobs {
    fn default() -> Self {
        Self {
            jobs: BTreeMap::new(),
            available: Arc::new(Semaphore::new(MAX_BACKGROUND_PROCESSES)),
        }
    }
}

impl BackgroundJobs {
    pub(super) fn clear(&mut self) {
        self.jobs.clear();
    }

    pub(super) fn remove_package(&mut self, id: &str) {
        self.jobs
            .retain(|name, _| name.split_once('.').is_none_or(|(prefix, _)| prefix != id));
    }

    pub(super) fn start(
        &mut self,
        name: &str,
        workspace: &Path,
        trust: WorkspaceTrust,
        processes: Vec<BackgroundProcess>,
    ) -> Result<()> {
        ensure!(
            trust
                .query(workspace, TrustQuery::PluginProcess)
                .is_trusted(),
            "trust this workspace with :workspace-trust to start plugin processes"
        );
        let available = self.available.clone();
        let cancel = self.jobs.entry(name.to_owned()).or_default().restart();
        let workspace = workspace.to_path_buf();
        let name = name.to_owned();
        tokio::spawn(async move {
            cancelable_future(
                async {
                    let Ok(_permit) = available.acquire_many_owned(processes.len() as u32).await
                    else {
                        return;
                    };
                    if trust
                        .query(&workspace, TrustQuery::PluginProcess)
                        .is_trusted()
                    {
                        let jobs = processes
                            .into_iter()
                            .map(|spec| run(&name, &workspace, spec));
                        join_all(jobs).await;
                    }
                },
                &cancel,
            )
            .await;
        });
        Ok(())
    }
}

async fn run(name: &str, workspace: &Path, spec: BackgroundProcess) {
    let mut command = Command::new(&spec.program);
    command.current_dir(workspace).args(spec.args);
    match process::limited_output(command, OUTPUT_BYTES).await {
        Ok(output) if output.status.success() => (),
        Ok(output) => log::warn!(
            "Plugin hook '{name}': {} exited with {}",
            spec.program,
            output.status
        ),
        Err(error) => log::warn!("Plugin hook '{name}': {}: {error:#}", spec.program),
    }
}
