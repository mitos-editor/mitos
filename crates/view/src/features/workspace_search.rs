//! Workspace text requests own compiled patterns, buffer snapshots, and worker execution.
//! Frontends own display paths and result publication; the editor owns replacements.
use crate::{Document, Editor};
use anyhow::Context;
use editor_core::Rope;
use std::{collections::HashMap, ops::ControlFlow, path::PathBuf, sync::Arc};

/// Use the same traversal policy for the file picker and text search.
pub fn picker_options(config: &editor_config::FilePickerConfig) -> search::Options {
    search::Options {
        hidden: config.hidden,
        parents: config.parents,
        ignore: config.ignore,
        require_git: config.require_git,
        follow_symlinks: config.follow_symlinks,
        deduplicate_links: config.deduplicate_links,
        git_ignore: config.git_ignore,
        git_global: config.git_global,
        git_exclude: config.git_exclude,
        max_depth: config.max_depth,
        custom_ignore_files: ignore_files(),
        ..search::Options::default()
    }
}

pub fn ignore_files() -> Vec<std::path::PathBuf> {
    vec![loader::config_dir().join("ignore"), ".mitos/ignore".into()]
}

#[derive(Clone)]
pub struct WorkspaceSearch {
    pub root: PathBuf,
    pub smart_case: bool,
    pub options: search::Options,
}

/// One query's compiled pattern and open-buffer snapshots, shared by both result paths.
pub struct Request {
    search: ::search::Search,
    documents: HashMap<std::path::PathBuf, Rope>,
    config: Arc<WorkspaceSearch>,
}

/// Resolve paths at the time of each scan or validation. Aliases can change
/// between planning a replacement and applying it.
pub(crate) fn open_files(editor: &Editor) -> impl Iterator<Item = (PathBuf, &Document)> {
    editor
        .documents()
        .filter_map(|doc| Some((stdx::path::canonicalize_existing(doc.path()?), doc)))
}

impl Request {
    pub fn new(
        query: &str,
        editor: &Editor,
        config: Arc<WorkspaceSearch>,
    ) -> anyhow::Result<Option<Self>> {
        if query.is_empty() {
            return Ok(None);
        }
        anyhow::ensure!(
            config.root.exists(),
            "Current working directory does not exist"
        );
        let search = ::search::Search::new(query, config.smart_case)
            .context("Invalid regular expression")?;
        let mut documents = HashMap::new();
        for (path, doc) in open_files(editor) {
            anyhow::ensure!(
                documents.insert(path.clone(), doc.text().clone()).is_none(),
                "Multiple buffers are open for {}",
                path.display()
            );
        }
        Ok(Some(Self {
            search,
            documents,
            config,
        }))
    }

    /// Stream results on a blocking worker. Dropping the future cancels traversal.
    pub async fn run(
        self,
        cancelled: impl Fn() -> bool + Send + Sync + 'static,
        emit: impl Fn(search::Match) -> ControlFlow<()> + Send + Sync + 'static,
    ) -> anyhow::Result<()> {
        let mut task = event::TaskController::new();
        let cancel = task.restart();
        tokio::task::spawn_blocking(move || {
            self.search.run(
                &self.config.root,
                &self.config.options,
                &self.documents,
                || cancel.is_canceled() || cancelled(),
                emit,
            )
        })
        .await?;
        Ok(())
    }

    /// Collect a sorted replacement through the streaming execution path.
    pub async fn collect(
        self,
        cancelled: impl Fn() -> bool + Send + Sync + 'static,
    ) -> anyhow::Result<Vec<search::Match>> {
        let results = Arc::new(std::sync::Mutex::new(Vec::new()));
        let output = results.clone();
        self.run(cancelled, move |matched| {
            output.lock().unwrap().push(matched);
            ControlFlow::Continue(())
        })
        .await?;
        let mut results = Arc::try_unwrap(results).unwrap().into_inner().unwrap();
        results.sort_by(|a, b| {
            (&a.path, a.line_start, a.match_start_col).cmp(&(
                &b.path,
                b.line_start,
                b.match_start_col,
            ))
        });
        Ok(results)
    }
}
