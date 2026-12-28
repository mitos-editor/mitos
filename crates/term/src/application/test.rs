//! Headless fixtures for frontend tests that do not exercise workspace trust.
use super::{Config, TestApplication};

pub(crate) fn with_config(config: Config) -> anyhow::Result<TestApplication> {
    TestApplication::new(
        Default::default(),
        config,
        language::syntax::Loader::default(),
        workspace::WorkspaceTrust::fully_trusted(loader::workspace_trust_dir()),
    )
}

/// Use polling only when the scenario needs it. File watcher events are supplied by tests.
pub(crate) fn with_polling(poll: bool) -> anyhow::Result<TestApplication> {
    let mut config = Config::default();
    config.editor.lsp.enable = false;
    config.editor.files.watch.enable = false;
    config.editor.files.watch.watch_vcs = false;
    config.editor.files.reload.enable = false;
    config.editor.files.reload.poll.enable = poll;
    config.editor.files.reload.poll.interval = 100;
    with_config(config)
}

impl TestApplication {
    /// Isolated components own the cursor and use the test's job and config channels.
    pub(crate) fn component_context<'a>(
        &'a mut self,
        current: &'a Config,
        updates: &'a tokio::sync::mpsc::UnboundedSender<crate::config::ConfigEvent>,
        jobs: &'a mut crate::job::Jobs,
    ) -> crate::compositor::Context<'a> {
        crate::compositor::Context {
            config: crate::config::Context { current, updates },
            editor: &mut self.editor,
            interaction: &mut self.interaction,
            jobs,
            scroll: None,
            image_picker: None,
            is_cursor_owner: true,
        }
    }
}
