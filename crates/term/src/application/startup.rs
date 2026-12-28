//! Construct the frontend, bind editor services, and open initial documents.
use super::configuration::terminal_config;
use super::session::SessionStore;
#[cfg(windows)]
use super::CrosstermBackend;
#[cfg(not(windows))]
use super::TerminaBackend;
use super::TestBackend;
use super::{render, App, Application, TestApplication};
use crate::{
    args::{Args, FileSelection},
    compositor::Compositor,
    config::Config,
    handlers,
    job::Jobs,
    keymap::Keymaps,
    ui::{self, overlay::overlaid},
};
#[cfg(not(windows))]
use anyhow::Context as _;
use anyhow::Error;
use arc_swap::{access::Map, ArcSwap};
use editor_core::{pos_at_coords, Selection};
use futures_util::StreamExt;
use language::syntax;
#[cfg(not(windows))]
use signal_hook::consts::signal;
#[cfg(not(windows))]
use signal_hook_tokio::Signals;
use std::{
    io::{stdin, IsTerminal},
    path::Path,
    sync::Arc,
};
use view::{align_view, document::DocumentOpenError, graphics::Rect, tree::Layout, Align, Editor};

/// The packages shared by the startup resource loaders and the editor.
#[derive(Default)]
pub struct StartupPlugins {
    discovered: plugins::Discovery,
}

impl StartupPlugins {
    /// Discover assets and component paths before opening the initial documents.
    pub fn discover() -> Self {
        Self {
            discovered: plugins::discover(&crate::commands::plugins::plugin_dir()).unwrap_or_else(
                |error| plugins::Discovery {
                    errors: vec![error],
                    ..Default::default()
                },
            ),
        }
    }

    /// Add language defaults and fallback queries from the installed packages.
    pub fn language_resources(&self) -> loader::syntax::Resources {
        let (roots, mut layers): (Vec<_>, Vec<_>) = self
            .discovered
            .assets
            .iter()
            .filter_map(|asset| {
                asset
                    .languages
                    .as_ref()
                    .map(|table| (asset.directory.clone(), table.clone()))
            })
            .unzip();
        // Query lookup uses the first match. Later defaults override earlier ones.
        layers.reverse();
        loader::syntax::Resources::default().with_language_overlays(roots, layers)
    }

    fn extend_theme_roots(&self, roots: &mut Vec<std::path::PathBuf>) {
        roots.extend(
            self.discovered
                .assets
                .iter()
                .filter(|asset| asset.themes)
                .map(|asset| asset.directory.clone()),
        );
    }
}

impl Application {
    /// Start the terminal editor with a language loader built from the same
    /// plugin discovery result.
    pub fn new(
        args: Args,
        config: Config,
        lang_loader: syntax::Loader,
        workspace_trust: workspace::trust::WorkspaceTrust,
        startup_plugins: StartupPlugins,
    ) -> Result<Self, Error> {
        Self::new_with_handler_setup(
            args,
            config,
            lang_loader,
            workspace_trust,
            startup_plugins,
            event::EventHub::default(),
            |_, _| {},
        )
    }

    /// Configure shared services before the editor owns them or opens any documents.
    fn new_with_handler_setup(
        args: Args,
        config: Config,
        lang_loader: syntax::Loader,
        workspace_trust: workspace::trust::WorkspaceTrust,
        startup_plugins: StartupPlugins,
        events: event::EventHub,
        setup: impl FnOnce(&mut view::handlers::Handlers, &editor_config::Config),
    ) -> Result<Self, Error> {
        #[cfg(not(windows))]
        let backend = TerminaBackend::new(terminal_config(&config))
            .context("failed to create terminal backend")?;
        #[cfg(windows)]
        let backend = CrosstermBackend::new(std::io::stdout(), terminal_config(&config));
        let workspace = workspace::ResolvedWorkspace::current();
        let restore_layout = config
            .editor
            .restore_session
            .unwrap_or_else(|| workspace.is_workspace());
        let recover_unsaved = config.editor.files.recover_unsaved.unwrap_or(true);
        let workspace_session = if (restore_layout || recover_unsaved)
            && !args.no_restore
            && !args.load_tutor
            && stdin().is_terminal()
        {
            SessionStore::new(&loader::state_dir(), workspace.root())
                .inspect_err(|error| log::warn!("Could not locate workspace session: {error}"))
                .ok()
        } else {
            None
        };
        let recovery = workspace_session.as_ref().and_then(|session| {
            super::recovery::Recovery::new(session, restore_layout, recover_unsaved)
                .inspect_err(|error| log::warn!("Could not create workspace checkpoint: {error}"))
                .ok()
        });
        let session = workspace_session.filter(|_| restore_layout && args.files.is_empty());
        Self::build(
            backend,
            args,
            config,
            lang_loader,
            workspace_trust,
            events,
            setup,
            startup_plugins,
            Some(super::input::Control::default()),
            session,
            recovery,
        )
    }
}

impl TestApplication {
    pub fn new(
        args: Args,
        config: Config,
        lang_loader: syntax::Loader,
        workspace_trust: workspace::trust::WorkspaceTrust,
    ) -> Result<Self, Error> {
        Self::new_with_handler_setup(
            args,
            config,
            lang_loader,
            workspace_trust,
            event::EventHub::default(),
            |_, _| {},
        )
    }

    /// Configure shared services before the editor owns them or opens any documents.
    pub fn new_with_handler_setup(
        args: Args,
        config: Config,
        lang_loader: syntax::Loader,
        workspace_trust: workspace::trust::WorkspaceTrust,
        events: event::EventHub,
        setup: impl FnOnce(&mut view::handlers::Handlers, &editor_config::Config),
    ) -> Result<Self, Error> {
        Self::with_startup_plugins(
            args,
            config,
            lang_loader,
            workspace_trust,
            StartupPlugins::default(),
            events,
            setup,
        )
    }

    /// Test applications start without installed plugins unless a fixture supplies them.
    pub fn with_startup_plugins(
        args: Args,
        config: Config,
        lang_loader: syntax::Loader,
        workspace_trust: workspace::trust::WorkspaceTrust,
        startup_plugins: StartupPlugins,
        events: event::EventHub,
        setup: impl FnOnce(&mut view::handlers::Handlers, &editor_config::Config),
    ) -> Result<Self, Error> {
        setup_integration_logging();
        Self::build(
            TestBackend::new(120, 150),
            args,
            config,
            lang_loader,
            workspace_trust,
            events,
            setup,
            startup_plugins,
            None,
            None,
            None,
        )
    }
}

impl<B: tui::backend::Backend + tui::backend::BackendExt> App<B>
where
    B::Error: std::error::Error + Send + Sync + 'static,
{
    /// Construct the same frontend loop with a supplied backend and no process terminal input.
    #[allow(clippy::too_many_arguments)]
    pub fn with_backend(
        backend: B,
        args: Args,
        config: Config,
        lang_loader: syntax::Loader,
        workspace_trust: workspace::trust::WorkspaceTrust,
        events: event::EventHub,
        setup: impl FnOnce(&mut view::handlers::Handlers, &editor_config::Config),
    ) -> Result<Self, Error> {
        Self::build(
            backend,
            args,
            config,
            lang_loader,
            workspace_trust,
            events,
            setup,
            StartupPlugins::default(),
            None,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        backend: B,
        args: Args,
        config: Config,
        lang_loader: syntax::Loader,
        workspace_trust: workspace::trust::WorkspaceTrust,
        events: event::EventHub,
        setup: impl FnOnce(&mut view::handlers::Handlers, &editor_config::Config),
        startup_plugins: StartupPlugins,
        terminal_input: Option<super::input::Control>,
        session: Option<SessionStore>,
        recovery: Option<super::recovery::Recovery>,
    ) -> Result<Self, Error> {
        use view::editor::Action;
        let session = session.filter(|_| !args.no_restore);
        let mut recovery = recovery.filter(|_| !args.no_restore);

        let mut theme_parent_dirs = vec![loader::config_dir()];
        theme_parent_dirs.extend(loader::runtime_dirs().iter().cloned());
        startup_plugins.extend_theme_roots(&mut theme_parent_dirs);
        let theme_loader = theme::Loader::new(loader::theme::Resources::new(theme_parent_dirs));

        let theme_mode = backend.get_theme_mode();
        let terminal = tui::Terminal::new(backend)?;
        let area = Rect::from(terminal.size()?);
        let mut compositor = Compositor::new(area);
        let config = Arc::new(ArcSwap::from_pointee(config));
        let jobs = Jobs::new();
        let config_updates = tokio::sync::mpsc::unbounded_channel();
        let mut handlers = view::handlers::Handlers::with_events(
            &config.load().editor,
            jobs.editor_callback_sender(),
            events,
        );
        setup(&mut handlers, &config.load().editor);
        let requests = config_updates.0.clone();
        handlers.config_requests = Some(view::editor::ConfigRequests::new(move |request| {
            Ok(requests.send(crate::config::ConfigEvent::Shared(request))?)
        }));
        handlers::register_hooks(handlers.events());
        let mut editor = Editor::new(
            area,
            Arc::new(theme_loader),
            Arc::new(ArcSwap::from_pointee(lang_loader)),
            Arc::new(Map::new(Arc::clone(&config), |config: &Config| {
                &config.editor
            })),
            handlers,
            workspace_trust,
        );
        let plugin_errors = startup_plugins.discovered.errors;
        editor.load_startup_plugins(startup_plugins.discovered.components)?;
        if terminal_input.is_some() {
            let state_dir = loader::state_dir();
            editor.enable_file_history(&state_dir);
            if editor.config().files.persistent_undo {
                editor.enable_persistent_undo(&state_dir);
            }
            let history = editor.config().history.clone();
            editor.registers.enable_prompt_history(&state_dir, history);
        }
        let presentation_hooks =
            handlers::bind_editor(&editor, jobs.sender(), compositor.prompt_sessions());
        editor
            .registers
            .set_clipboard_backend(Box::new(crate::clipboard::TerminalClipboard));
        let theme = Self::configured_theme(&editor, &config.load(), &terminal, theme_mode);
        let _ = editor.set_theme(theme);
        editor.debugger_mut().set_terminal_launcher(
            crate::terminal_launcher::ExternalTerminal::new(config.clone())?,
        )?;

        let keys = Box::new(Map::new(Arc::clone(&config), |config: &Config| {
            &config.keys
        }));
        let editor_view = Box::new(ui::EditorView::new(Keymaps::new(keys)));
        compositor.push(editor_view);

        if args.load_tutor {
            let path = loader::runtime_file(Path::new("tutor"));
            editor.open_scratch(&path, Action::VerticalSplit)?;
        } else if !args.files.is_empty() {
            let mut files_it = args.files.into_iter().peekable();

            // If the first file is a directory, skip it and open a picker
            if let Some((first, _)) = files_it.next_if(|(p, _)| p.is_dir()) {
                let picker = ui::file_picker(&editor, first);
                compositor.push(Box::new(overlaid(picker)));
            }

            // If there are any more files specified, open them
            if files_it.peek().is_some() {
                let mut nr_of_files = 0;
                let mut first_view = None;
                for (file, selections) in files_it {
                    nr_of_files += 1;
                    if file.is_dir() {
                        return Err(anyhow::anyhow!(
                            "expected a path to file, but found a directory: {file:?}. (to open a directory pass it as first argument)"
                        ));
                    } else {
                        // If the user passes in either `--vsplit` or
                        // `--hsplit` as a command line argument, all the given
                        // files will be opened according to the selected
                        // option. If neither of those two arguments are passed
                        // in, just load the files normally.
                        let action = match args.split {
                            _ if nr_of_files == 1 => Action::VerticalSplit,
                            Some(Layout::Vertical) => Action::VerticalSplit,
                            Some(Layout::Horizontal) => Action::HorizontalSplit,
                            None => Action::Load,
                        };
                        let old_id = editor.document_id_by_path(&file);
                        let doc_id = match editor.open(&file, action) {
                            // Ignore irregular files during application init.
                            Err(DocumentOpenError::IrregularFile) => {
                                nr_of_files -= 1;
                                continue;
                            }
                            Err(err) => return Err(anyhow::anyhow!(err)),
                            // We can't open more than 1 buffer for 1 file, in this case we already have opened this file previously
                            Ok(doc_id) if old_id == Some(doc_id) => {
                                nr_of_files -= 1;
                                doc_id
                            }
                            Ok(doc_id) => doc_id,
                        };
                        // with Action::Load all documents have the same view
                        let view_id = current_ref!(editor).0.id;
                        first_view.get_or_insert(view_id);
                        let doc = doc_mut!(editor, &doc_id);
                        if selections
                            .iter()
                            .any(|selection| *selection != FileSelection::Unspecified)
                        {
                            let text = doc.text().slice(..);
                            let selection = selections
                                .into_iter()
                                .map(|selection| selection.into_range(text))
                                .collect();
                            doc.set_open_selection(view_id, selection);
                        }
                    }
                }

                if let Some(first_view) = first_view {
                    editor.focus(first_view);
                }

                // if all files were invalid, replace with empty buffer
                if nr_of_files == 0 {
                    editor.new_file(Action::VerticalSplit);
                } else {
                    editor.set_status(format!(
                        "Loaded {} file{}.",
                        nr_of_files,
                        if nr_of_files == 1 { "" } else { "s" } // avoid "Loaded 1 files." grammo
                    ));
                    // align the view to center after all files are loaded,
                    // does not affect views without pos since it is at the top
                    let (view, doc) = current!(editor);
                    align_view(doc, view, Align::Center);
                }
            } else {
                editor.new_file(Action::VerticalSplit);
            }
        } else if stdin().is_terminal() || terminal_input.is_none() {
            let resumed = args.resume_session.is_some_and(|id| {
                let directory = super::program_resume::directory(&loader::state_dir());
                SessionStore::resume(&directory, id).restore(&mut editor)
            });
            if !resumed {
                let offer = session
                    .as_ref()
                    .and_then(|session| recovery.as_ref()?.offer(session.clone(), &mut editor));
                if let Some(offer) = offer {
                    compositor.push(Box::new(offer));
                } else if !session
                    .as_ref()
                    .is_some_and(|session| session.restore(&mut editor))
                {
                    editor.new_file_welcome();
                }
            }
        } else {
            match editor.new_file_from_stdin(Action::VerticalSplit) {
                Ok(_) => {
                    let (view, doc) = current!(editor);
                    let position = pos_at_coords(doc.text().slice(..), args.stdin_position, true);
                    doc.set_selection(view.id, Selection::point(position));
                    align_view(doc, view, Align::Center);
                }
                Err(_) => {
                    editor.new_file_welcome();
                }
            }
        }

        if let Some(error) = plugin_errors.first() {
            editor.set_error(|| format!("Plugins: {error:#}"));
        }
        for error in plugin_errors {
            log::warn!("Plugins: {error:#}");
        }

        #[cfg(windows)]
        let signals = futures_util::stream::pending().boxed();
        #[cfg(not(windows))]
        let signals = if terminal_input.is_some() {
            Signals::new([
                signal::SIGTSTP,
                signal::SIGCONT,
                signal::SIGUSR1,
                signal::SIGTERM,
                signal::SIGINT,
            ])
            .context("build signal handler")?
            .boxed()
        } else {
            futures_util::stream::pending().boxed()
        };

        let session_hook = session.map(|session| session.bind(&editor));
        let draft_access = recovery
            .as_mut()
            .and_then(|recovery| recovery.bind_drafts(&editor));
        let app = Self {
            compositor,
            terminal,
            render_state: render::RenderState::default(),
            editor,
            interaction: crate::compositor::InteractionState {
                draft_access,
                ..Default::default()
            },
            image_picker: None,
            config,
            config_updates,
            signals,
            jobs,
            terminal_input,
            _presentation_hooks: presentation_hooks,
            session_hook,
            program_resume: None,
            recovery,
            theme_mode,
        };

        Ok(app)
    }
}

fn setup_integration_logging() {
    let level = std::env::var("MITOS_LOG_LEVEL")
        .map(|lvl| lvl.parse().unwrap())
        .unwrap_or(log::LevelFilter::Info);

    crate::logging::init_stdout(level);
}

#[cfg(test)]
mod tests {
    use super::super::TerminalEvent;
    use super::*;
    use editor_core::{Range, Transaction};
    use std::{fs, path::Path};
    use view::{editor::Action, tree::Dimension, view::ViewPosition};

    async fn press(app: &mut TestApplication, keys: &str) -> anyhow::Result<()> {
        for key in ui_core::input::parse_macro(keys)? {
            let key = TerminalEvent::Key(tui::backend::native::adapt(key));
            app.handle_terminal_events(Ok(key)).await;
        }
        Ok(())
    }

    fn workspace_app(
        directory: &Path,
        width: u16,
        height: u16,
        no_restore: bool,
    ) -> anyhow::Result<TestApplication> {
        let mut config = Config::default();
        config.editor.restore_session = Some(true);
        config.editor.lsp.enable = false;
        config.editor.files.watch.enable = false;
        config.editor.files.reload.poll.enable = false;
        config.editor.scroll.padding = 0;
        TestApplication::build(
            TestBackend::new(width, height),
            Args {
                no_restore,
                ..Args::default()
            },
            config,
            syntax::Loader::new(
                toml::from_str("language = []")?,
                loader::syntax::Resources::default(),
            )?,
            workspace::WorkspaceTrust::fully_trusted(directory.join("trust")),
            event::EventHub::default(),
            |_, _| {},
            StartupPlugins::default(),
            None,
            Some(SessionStore::new(
                &directory.join("state"),
                &directory.join("workspace"),
            )?),
            None,
        )
    }

    #[tokio::test]
    async fn supplied_backend_controls_the_frame_without_process_input() -> anyhow::Result<()> {
        let mut config = Config::default();
        config.editor.lsp.enable = false;
        config.editor.files.watch.enable = false;
        config.editor.files.reload.poll.enable = false;
        let app = App::with_backend(
            TestBackend::new(37, 9),
            Args::default(),
            config,
            syntax::Loader::new(
                toml::from_str("language = []")?,
                loader::syntax::Resources::default(),
            )?,
            workspace::trust::WorkspaceTrust::fully_trusted(loader::workspace_trust_dir()),
            event::EventHub::default(),
            |_, _| {},
        )?;
        assert_eq!(app.terminal_backend().buffer().area, Rect::new(0, 0, 37, 9));
        assert!(app.terminal_input.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn quitting_retains_the_checkpoint_if_the_session_save_fails() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let workspace = directory.path().join("workspace");
        fs::create_dir(&workspace)?;
        let path = workspace.join("notes.txt");
        fs::write(&path, "notes\n")?;
        let session = SessionStore::new(&directory.path().join("state"), &workspace)?;
        let mut app = workspace_app(directory.path(), 80, 24, false)?;
        app.editor.open(&path, Action::Replace)?;

        let mut recovery = super::super::recovery::Recovery::new(&session, true, false)?;
        recovery.checkpoint(&app.editor);
        let recovery_root = session.recovery_directory();
        let instance = fs::read_dir(&recovery_root)?.next().unwrap()?.path();
        let checkpoint = session.checkpoint(instance.join("layout.json"));
        assert!(checkpoint.load()?.is_some());

        let session_path = recovery_root.with_extension("json");
        // A directory at the destination makes atomic replacement fail on every platform.
        fs::create_dir(&session_path)?;
        app.recovery = Some(recovery);
        app.editor.quit();
        assert!(app.close().await.is_empty());
        app.finish_workspace_recovery().await;
        assert!(checkpoint.load()?.is_some());

        fs::remove_dir(session_path)?;
        let mut app = workspace_app(directory.path(), 80, 24, false)?;
        app.editor.open(&path, Action::Replace)?;
        let mut recovery = super::super::recovery::Recovery::new(&session, true, false)?;
        recovery.checkpoint(&app.editor);
        assert_eq!(fs::read_dir(&recovery_root)?.count(), 2);
        app.recovery = Some(recovery);
        app.editor.quit();
        assert!(app.close().await.is_empty());
        app.finish_workspace_recovery().await;
        assert!(session.load()?.is_some());
        assert_eq!(fs::read_dir(recovery_root)?.count(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn workspace_restores_sidebar_without_taking_focus() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        fs::create_dir(directory.path().join("workspace"))?;
        let start = |width| workspace_app(directory.path(), width, 24, false);
        let mut app = start(80)?;
        press(&mut app, "<C-e>").await?;
        app.editor.quit();
        assert!(app.close().await.is_empty());

        let mut app = start(30)?;
        app.update_components();
        assert!(!app.interaction.sidebar_visible);
        app.editor.quit();
        assert!(app.close().await.is_empty());

        let mut app = start(80)?;
        app.update_components();
        assert!(app.interaction.sidebar_visible);
        press(&mut app, "<C-e>q").await?;
        assert!(!app.editor.sidebar_open);
        app.editor.quit();
        assert!(app.close().await.is_empty());

        let mut app = start(80)?;
        app.update_components();
        assert!(!app.interaction.sidebar_visible);
        assert!(app.close().await.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn quitting_an_empty_session_keeps_the_saved_layout() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("workspace");
        fs::create_dir(&root)?;
        let path = stdx::path::canonicalize(root.canonicalize()?).join("notes.txt");
        fs::write(&path, "notes\n")?;

        let start = || workspace_app(directory.path(), 80, 24, false);
        let mut app = start()?;
        app.editor.open(&path, Action::Replace)?;
        app.editor.quit();
        assert!(app.close().await.is_empty());

        fs::remove_file(&path)?;
        let mut empty = start()?;
        assert!(doc!(empty.editor).path().is_none());
        empty.editor.quit();
        assert!(empty.close().await.is_empty());

        fs::write(&path, "notes\n")?;
        let mut app = start()?;
        assert_eq!(doc!(app.editor).path(), Some(path.as_path()));
        assert!(app.close().await.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn workspace_restores_only_completed_macro_recordings() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        fs::create_dir(directory.path().join("workspace"))?;
        let start = || workspace_app(directory.path(), 80, 24, false);
        let mut app = start()?;
        press(&mut app, r#"Qiabc<esc>Q"aQhQ"bQjQ"cQkQ"dQj"#).await?;
        app.editor.registers.write('b', vec!["yank".into()])?;
        app.editor.registers.remove('c');
        app.editor.quit();
        assert!(app.close().await.is_empty());

        let mut app = start()?;
        press(&mut app, "q").await?;
        assert!(doc!(app.editor).text().to_string().starts_with("abc"));
        let registers = &mut app.editor.registers;
        assert_eq!(registers.read('a').unwrap().next().unwrap(), "h");
        for name in ['b', 'c', 'd'] {
            assert!(registers.read(name).is_none());
        }
        registers.remove('@');
        registers.remove('a');
        app.editor.quit();
        assert!(app.close().await.is_empty());

        let mut app = start()?;
        assert!(app.editor.registers.recorded_macros().next().is_none());
        assert!(app.close().await.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn quicklist_survives_without_open_files_and_skips_unavailable_targets(
    ) -> anyhow::Result<()> {
        use view::quicklist::{QuicklistEntry, QuicklistPosition, QuicklistTarget};

        let directory = tempfile::tempdir()?;
        let root = directory.path().join("workspace");
        fs::create_dir(&root)?;
        let root = stdx::path::canonicalize(root.canonicalize()?);
        let missing = root.join("missing.txt");
        let kept = root.join("kept.txt");
        let outside = directory.path().join("outside.txt");
        for path in [&missing, &kept, &outside] {
            fs::write(path, "example\n")?;
        }
        let entry = |path| QuicklistEntry {
            target: QuicklistTarget::Path(path),
            position: QuicklistPosition::Selection(Selection::single(5, 1)),
        };
        let start = || workspace_app(directory.path(), 80, 24, false);
        let mut app = start()?;
        app.editor.replace_quicklist(vec![
            entry(missing.clone()),
            entry(outside),
            entry(kept.clone()),
        ]);
        app.editor.quicklist.set_current(Some(2));
        app.editor.quit();
        assert!(app.close().await.is_empty());

        fs::remove_file(missing)?;
        let mut app = start()?;
        assert!(doc!(app.editor).path().is_none());
        assert_eq!(app.editor.quicklist.entries(), &[entry(kept)]);
        assert_eq!(app.editor.quicklist.current(), Some(0));
        app.editor.replace_quicklist(Vec::new());
        app.editor.quit();
        assert!(app.close().await.is_empty());

        let mut app = start()?;
        assert!(app.editor.quicklist.entries().is_empty());
        assert!(app.close().await.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn quit_restores_split_proportions_and_positions_in_a_smaller_terminal(
    ) -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path().join("workspace");
        fs::create_dir(&root)?;
        let root = stdx::path::canonicalize(root.canonicalize()?);
        let start =
            |width, height, no_restore| workspace_app(directory.path(), width, height, no_restore);
        let shared = root.join("shared.txt");
        let missing = root.join("missing.txt");
        let hidden = root.join("hidden.txt");
        let outside = directory.path().join("outside.txt");
        let line = format!("{}\n", "abcdefghij".repeat(7));
        fs::write(&shared, line.repeat(70))?;
        fs::write(&missing, "")?;
        fs::write(&hidden, "abcdef\n")?;
        fs::write(&outside, "outside\n")?;

        let mut app = start(100, 36, false)?;
        let shared_id = app.editor.open(&shared, Action::Replace)?;
        let left = app.editor.tree.focus();
        app.editor.open(&shared, Action::VerticalSplit)?;
        let right = app.editor.tree.focus();
        app.editor.open(&missing, Action::HorizontalSplit)?;
        let hidden_id = app.editor.open(&hidden, Action::Load)?;
        app.editor.open(&outside, Action::Load)?;
        app.editor.new_file(Action::Load);
        app.editor.resize_view(Dimension::Width, -10);
        app.editor.focus(right);
        doc_mut!(app.editor, &hidden_id).set_selection(right, Selection::point(5));

        let left_offset = ViewPosition {
            anchor: 10 * line.len(),
            horizontal_offset: 7,
            ..ViewPosition::default()
        };
        let right_offset = ViewPosition {
            anchor: 27 * line.len(),
            horizontal_offset: 8,
            ..ViewPosition::default()
        };
        let left_cursor = left_offset.anchor + line.len() + 14;
        let right_cursor = right_offset.anchor + line.len() + 16;
        let doc = doc_mut!(app.editor, &shared_id);
        doc.set_view_offset(left, left_offset);
        doc.set_selection(left, Selection::point(left_cursor));
        doc.set_view_offset(right, right_offset);
        doc.set_selection(right, Selection::point(right_cursor));
        let original_left_width = app.editor.tree.get(left).area.width;
        assert!(original_left_width > 50);

        let events = ui_core::input::parse_macro(":qa<ret>")?
            .into_iter()
            .map(|key| Ok(TerminalEvent::Key(tui::backend::native::adapt(key))));
        let mut events = futures_util::stream::iter(events);
        assert!(!app.event_loop_until_idle(&mut events).await);
        assert!(app.close().await.is_empty());

        let mut clean = start(70, 20, true)?;
        assert!(doc!(clean.editor).path().is_none());
        clean.editor.quit();
        assert!(clean.close().await.is_empty());

        fs::write(&hidden, "ab\n")?;
        for missing_exists in [true, false] {
            let mut app = start(70, 20, false)?;
            let paths: Vec<_> = app
                .editor
                .documents()
                .filter_map(|doc| doc.path())
                .collect();
            let expected = if missing_exists {
                vec![shared.as_path(), missing.as_path(), hidden.as_path()]
            } else {
                vec![shared.as_path(), hidden.as_path()]
            };
            assert_eq!(paths, expected);
            assert_eq!(
                app.editor.tree.views().count(),
                if missing_exists { 3 } else { 2 }
            );
            let (right, doc) = current_ref!(app.editor);
            let left = app
                .editor
                .tree
                .views()
                .find(|(view, _)| view.area.x == 0)
                .unwrap()
                .0;
            assert_eq!(right.document_id(), left.document_id());
            assert_eq!(doc.path(), Some(shared.as_path()));
            let expected_width = (u32::from(original_left_width) * 70 / 100) as u16;
            assert_eq!(left.area.width, expected_width);
            if missing_exists {
                let below = app
                    .editor
                    .tree
                    .views()
                    .find(|(view, _)| view.area.y > 0)
                    .unwrap()
                    .0;
                assert_eq!(below.area.x, right.area.x);
                assert_eq!(below.area.y, right.area.bottom());
            } else {
                assert_eq!(left.area.height, right.area.height);
            }
            let text = doc.text().slice(..);
            assert_eq!(doc.selection(left.id).primary().cursor(text), left_cursor);
            assert_eq!(doc.selection(right.id).primary().cursor(text), right_cursor);
            assert_eq!(doc.view_offset(left.id), left_offset);
            assert_eq!(doc.view_offset(right.id), right_offset);
            let hidden_doc = app.editor.document_by_path(&hidden).unwrap();
            assert_eq!(
                hidden_doc
                    .selection(right.id)
                    .primary()
                    .cursor(hidden_doc.text().slice(..)),
                2
            );
            assert!(app.close().await.is_empty());
            if missing_exists {
                fs::remove_file(&missing)?;
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn workspace_restore_keeps_each_panes_jumplist_and_navigation_cursor(
    ) -> anyhow::Result<()> {
        fn cursor(editor: &Editor) -> usize {
            let (view, doc) = current_ref!(editor);
            doc.selection(view.id)
                .primary()
                .cursor(doc.text().slice(..))
        }

        let directory = tempfile::tempdir()?;
        let root = directory.path().join("workspace");
        fs::create_dir(&root)?;
        let root = stdx::path::canonicalize(root.canonicalize()?);
        let first = root.join("first.txt");
        let missing = root.join("missing.txt");
        let second = root.join("second.txt");
        fs::write(&first, "abcdefghijklmnop\n")?;
        fs::write(&missing, "missing\n")?;
        fs::write(&second, "0123456789\n")?;

        let start = || workspace_app(directory.path(), 80, 24, false);
        let mut app = start()?;
        let editor = &mut app.editor;
        editor.open(&first, Action::Replace)?;
        let left = editor.tree.focus();
        doc_mut!(editor).set_selection(left, Selection::point(3));
        editor.open(&missing, Action::Replace)?;
        editor.open(&second, Action::Replace)?;
        let selection = Selection::new(
            [Range::new(1, 3), Range::new(8, 6)].into_iter().collect(),
            1,
        );
        doc_mut!(editor).set_selection(left, selection.clone());
        editor.open(&first, Action::Replace)?;
        doc_mut!(editor).set_selection(left, Selection::point(13));
        editor.jump_backward(left, 1);
        assert_eq!(doc!(editor).selection(left), &selection);

        editor.open(&first, Action::VerticalSplit)?;
        let right = editor.tree.focus();
        doc_mut!(editor).set_selection(right, Selection::point(1));
        editor.open(&second, Action::Replace)?;
        doc_mut!(editor).set_selection(right, Selection::point(2));
        editor.quit();
        assert!(app.close().await.is_empty());

        fs::remove_file(missing)?;
        fs::write(&first, "abcdefgh\n")?;
        let mut app = start()?;
        let left = app
            .editor
            .tree
            .views()
            .find(|(view, focused)| !focused && view.area.x == 0)
            .unwrap()
            .0
            .id;

        let hidden = app.editor.document_by_path(&first).unwrap();
        let insert = Transaction::change(hidden.text(), [(0, 0, Some("+".into()))].into_iter());
        app.editor
            .apply_document_changes(hidden.id(), hidden.version(), insert.changes())?;

        press(&mut app, "<C-o>").await?;
        assert_eq!(doc!(app.editor).path(), Some(first.as_path()));
        assert_eq!(cursor(&app.editor), 2);
        press(&mut app, "<C-i>").await?;
        assert_eq!(doc!(app.editor).path(), Some(second.as_path()));
        assert_eq!(cursor(&app.editor), 2);

        app.editor.focus(left);
        press(&mut app, "<C-o>").await?;
        assert_eq!(doc!(app.editor).path(), Some(first.as_path()));
        assert_eq!(cursor(&app.editor), 4);
        press(&mut app, "<C-i>").await?;
        assert_eq!(doc!(app.editor).path(), Some(second.as_path()));
        assert_eq!(doc!(app.editor).selection(left), &selection);
        press(&mut app, "<C-i>").await?;
        assert_eq!(doc!(app.editor).path(), Some(first.as_path()));
        assert_eq!(cursor(&app.editor), 9);
        assert!(app.close().await.is_empty());
        Ok(())
    }
}
