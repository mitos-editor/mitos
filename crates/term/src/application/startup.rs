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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Terminal,
    Pipe,
    Headless,
}

#[derive(Debug, PartialEq, Eq)]
enum Open {
    Tutor,
    Files,
    Stdin,
    Workspace { resume: Option<uuid::Uuid> },
}

struct Startup {
    open: Open,
    checkpoint_layout: bool,
    recover_unsaved: bool,
}

impl Startup {
    fn decide(
        args: &Args,
        input: Input,
        in_workspace: bool,
        config: &editor_config::Config,
    ) -> Self {
        let open = if args.load_tutor {
            Open::Tutor
        } else if !args.files.is_empty() {
            Open::Files
        } else if input == Input::Pipe {
            Open::Stdin
        } else {
            Open::Workspace {
                resume: args.resume_session,
            }
        };
        let recovery = input == Input::Terminal && !args.no_restore && open != Open::Tutor;
        Self {
            open,
            checkpoint_layout: recovery && config.restore_session.unwrap_or(in_workspace),
            recover_unsaved: recovery && config.files.recover_unsaved.unwrap_or(true),
        }
    }

    fn restore_layout(&self) -> bool {
        // Explicit files can still be checkpointed, but must open in their own layout.
        self.checkpoint_layout && matches!(self.open, Open::Workspace { .. })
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
            None,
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
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn build(
        backend: B,
        args: Args,
        config: Config,
        lang_loader: syntax::Loader,
        workspace_trust: workspace::trust::WorkspaceTrust,
        events: event::EventHub,
        setup: impl FnOnce(&mut view::handlers::Handlers, &editor_config::Config),
        startup_plugins: StartupPlugins,
        terminal_input: Option<super::input::Control>,
        headless_session: Option<SessionStore>,
    ) -> Result<Self, Error> {
        use view::editor::Action;
        let input = match terminal_input {
            None => Input::Headless,
            Some(_) if stdin().is_terminal() => Input::Terminal,
            Some(_) => Input::Pipe,
        };
        let workspace = (input == Input::Terminal).then(workspace::ResolvedWorkspace::current);
        let startup = Startup::decide(
            &args,
            input,
            workspace
                .as_ref()
                .is_some_and(|workspace| workspace.is_workspace()),
            &config.editor,
        );
        let session = workspace
            .filter(|_| startup.checkpoint_layout || startup.recover_unsaved)
            .and_then(|workspace| {
                SessionStore::new(&loader::state_dir(), workspace.root())
                    .inspect_err(|error| log::warn!("Could not locate workspace session: {error}"))
                    .ok()
            });
        let mut recovery = session.as_ref().and_then(|session| {
            super::recovery::Recovery::new(
                session,
                startup.checkpoint_layout,
                startup.recover_unsaved,
            )
            .inspect_err(|error| log::warn!("Could not create workspace checkpoint: {error}"))
            .ok()
        });
        let session = session
            .filter(|_| startup.restore_layout())
            .or_else(|| headless_session.filter(|_| !args.no_restore));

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

        match startup.open {
            Open::Tutor => {
                let path = loader::runtime_file(Path::new("tutor"));
                editor.open_scratch(&path, Action::VerticalSplit)?;
            }
            Open::Files => open_files(&mut editor, &mut compositor, args)?,
            Open::Workspace { resume } => {
                let resumed = resume.is_some_and(|id| {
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
            }
            Open::Stdin => match editor.new_file_from_stdin(Action::VerticalSplit) {
                Ok(_) => {
                    let (view, doc) = current!(editor);
                    let position = pos_at_coords(doc.text().slice(..), args.stdin_position, true);
                    doc.set_selection(view.id, Selection::point(position));
                    align_view(doc, view, Align::Center);
                }
                Err(_) => {
                    editor.new_file_welcome();
                }
            },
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

fn open_files(editor: &mut Editor, compositor: &mut Compositor, args: Args) -> Result<(), Error> {
    use view::editor::Action;

    let mut files = args.files.into_iter().peekable();
    if let Some((directory, _)) = files.next_if(|(path, _)| path.is_dir()) {
        compositor.push(Box::new(overlaid(ui::file_picker(editor, directory))));
    }

    let mut loaded = 0;
    let mut first_view = None;
    for (file, selections) in files {
        if file.is_dir() {
            anyhow::bail!(
                "expected a path to file, but found a directory: {file:?}. (to open a directory pass it as first argument)"
            );
        }
        let action = match args.split {
            _ if loaded == 0 => Action::VerticalSplit,
            Some(Layout::Vertical) => Action::VerticalSplit,
            Some(Layout::Horizontal) => Action::HorizontalSplit,
            None => Action::Load,
        };
        let existing = editor.document_id_by_path(&file);
        let id = match editor.open(&file, action) {
            Err(DocumentOpenError::IrregularFile) => continue,
            result => result?,
        };
        if existing != Some(id) {
            loaded += 1;
        }

        // Without splits, loaded documents share the first view.
        let view_id = current_ref!(editor).0.id;
        first_view.get_or_insert(view_id);
        if selections
            .iter()
            .any(|selection| *selection != FileSelection::Unspecified)
        {
            let doc = doc_mut!(editor, &id);
            let text = doc.text().slice(..);
            let selection = selections
                .into_iter()
                .map(|selection| selection.into_range(text))
                .collect();
            doc.set_open_selection(view_id, selection);
        }
    }

    if let Some(first_view) = first_view {
        editor.focus(first_view);
    }
    if loaded == 0 {
        // A directory alone or a list of irregular files still needs a buffer.
        editor.new_file(Action::VerticalSplit);
    } else {
        let suffix = if loaded == 1 { "" } else { "s" };
        editor.set_status(format!("Loaded {loaded} file{suffix}."));
        let (view, doc) = current!(editor);
        align_view(doc, view, Align::Center);
    }
    Ok(())
}

fn setup_integration_logging() {
    let level = std::env::var("MITOS_LOG_LEVEL")
        .map(|lvl| lvl.parse().unwrap())
        .unwrap_or(log::LevelFilter::Info);

    crate::logging::init_stdout(level);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_documents_and_recovering_edits_are_separate_startup_choices() {
        let config = editor_config::Config::default();
        let mut args = Args::default();
        let start = |args: &Args, input| Startup::decide(args, input, true, &config);

        let workspace = start(&args, Input::Terminal);
        assert_eq!(workspace.open, Open::Workspace { resume: None });
        assert!(workspace.restore_layout() && workspace.recover_unsaved);

        let id = uuid::Uuid::nil();
        args.resume_session = Some(id);
        let resume = start(&args, Input::Terminal);
        assert_eq!(resume.open, Open::Workspace { resume: Some(id) });
        assert!(resume.restore_layout() && resume.recover_unsaved);
        args.resume_session = None;

        args.files.insert("file.rs".into(), vec![]);
        let files = start(&args, Input::Terminal);
        assert_eq!(files.open, Open::Files);
        assert!(!files.restore_layout());
        assert!(files.checkpoint_layout && files.recover_unsaved);
        let piped = start(&args, Input::Pipe);
        assert_eq!(piped.open, Open::Files);
        assert!(!piped.checkpoint_layout && !piped.recover_unsaved);
    }

    #[test]
    fn isolated_startups_do_not_open_recovery_storage() {
        let config = editor_config::Config::default();
        let no_restore = Args {
            no_restore: true,
            ..Default::default()
        };
        let tutor = Args {
            load_tutor: true,
            ..Default::default()
        };
        let plain = Args::default();
        let workspace = || Open::Workspace { resume: None };
        for (args, input, open) in [
            (&no_restore, Input::Terminal, workspace()),
            (&tutor, Input::Terminal, Open::Tutor),
            (&plain, Input::Pipe, Open::Stdin),
            (&plain, Input::Headless, workspace()),
        ] {
            let startup = Startup::decide(args, input, true, &config);
            assert_eq!(startup.open, open);
            assert!(!startup.checkpoint_layout && !startup.recover_unsaved);
        }
    }

    #[test]
    fn workspace_defaults_and_explicit_recovery_settings_are_independent() {
        let args = Args::default();
        let mut config = editor_config::Config::default();
        let empty = Startup::decide(&args, Input::Terminal, false, &config);
        assert!(!empty.restore_layout() && empty.recover_unsaved);

        config.restore_session = Some(true);
        config.files.recover_unsaved = Some(false);
        let layout_only = Startup::decide(&args, Input::Terminal, false, &config);
        assert!(layout_only.restore_layout() && !layout_only.recover_unsaved);

        config.restore_session = Some(false);
        let disabled = Startup::decide(&args, Input::Terminal, true, &config);
        assert!(!disabled.checkpoint_layout && !disabled.recover_unsaved);
    }

    fn headless_app(args: Args) -> anyhow::Result<TestApplication> {
        let mut config = Config::default();
        config.editor.lsp.enable = false;
        config.editor.files.watch.enable = false;
        config.editor.files.reload.poll.enable = false;
        App::with_backend(
            TestBackend::new(37, 9),
            args,
            config,
            syntax::Loader::new(
                toml::from_str("language = []")?,
                loader::syntax::Resources::default(),
            )?,
            workspace::trust::WorkspaceTrust::fully_trusted(loader::workspace_trust_dir()),
            event::EventHub::default(),
            |_, _| {},
        )
    }

    #[tokio::test]
    async fn directory_arguments_only_open_a_picker_in_first_position() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let mut args = Args::default();
        args.files.insert(directory.path().to_owned(), vec![]);
        let mut app = headless_app(args)?;
        assert_eq!(app.compositor.layer_count(), 2);
        assert!(doc!(app.editor).path().is_none());
        assert!(app.close().await.is_empty());

        let mut args = Args::default();
        args.files.insert(directory.path().join("new.txt"), vec![]);
        args.files.insert(directory.path().to_owned(), vec![]);
        let error = headless_app(args)
            .err()
            .expect("a later directory should fail");
        assert!(error.to_string().contains("expected a path to file"));
        Ok(())
    }

    #[tokio::test]
    async fn supplied_backend_controls_the_frame_without_process_input() -> anyhow::Result<()> {
        let app = headless_app(Args::default())?;
        assert_eq!(app.terminal_backend().buffer().area, Rect::new(0, 0, 37, 9));
        assert!(app.terminal_input.is_none());
        Ok(())
    }
}
