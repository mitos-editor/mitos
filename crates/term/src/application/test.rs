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
