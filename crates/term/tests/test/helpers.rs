pub(crate) mod callbacks;
pub(crate) mod isolation;
pub(crate) mod lsp;

use std::{
    io::{Read, Write},
    mem::replace,
    path::PathBuf,
    time::Duration,
};

use ::diagnostics::Severity;
use anyhow::bail;
use editor_config::ImplicitTrustLevelConfig;
use editor_core::{test, Selection, Transaction};
use tempfile::NamedTempFile;
use term::{
    application::{StartupPlugins, TestApplication},
    args::{Args, FileSelection},
    config::Config,
    keymap::merge_keys,
};
use tokio_stream::wrappers::UnboundedReceiverStream;
use ui_core::input::parse_macro;
use view::{current_ref, doc, Editor};
use workspace::trust::WorkspaceTrust;

#[cfg(windows)]
use crossterm::event::Event;
#[cfg(not(windows))]
use termina::event::Event;

pub fn screen(app: &TestApplication) -> String {
    app.terminal_backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect()
}

/// Specify how to set up the input text with line feeds
#[derive(Clone, Debug, Default)]
pub enum LineFeedHandling {
    /// Normalizes LF and CRLF to the system's appropriate line ending,
    /// and if one doesn't exist already, appends the system's appropriate line
    /// ending to the end of a string.
    #[default]
    Native,

    /// Do not modify the input text in any way. What you give is what you test.
    AsIs,
}

impl LineFeedHandling {
    /// Apply the line feed handling to the input string, yielding a set of
    /// resulting texts with the appropriate line feed substitutions.
    pub fn apply(&self, text: &str) -> String {
        let line_end = match self {
            LineFeedHandling::Native => editor_core::NATIVE_LINE_ENDING,
            LineFeedHandling::AsIs => return text.into(),
        }
        .as_str();

        // Fixtures may already contain native line endings. Normalize CRLF
        // first so Windows fixtures do not gain an extra carriage return.
        let mut output = text.replace("\r\n", "\n").replace('\n', line_end);

        if !output.ends_with(line_end) {
            output.push_str(line_end);
        }

        output
    }
}

#[test]
fn native_line_endings_preserve_existing_crlf() {
    let line_end = editor_core::NATIVE_LINE_ENDING.as_str();
    let expected = format!("first{line_end}second{line_end}");
    for input in ["first\nsecond", "first\r\nsecond\r\n", "first\nsecond\r\n"] {
        let normalized = LineFeedHandling::Native.apply(input);
        assert_eq!(normalized, expected);
        assert_eq!(LineFeedHandling::Native.apply(&normalized), expected);
        assert_eq!(LineFeedHandling::AsIs.apply(input), input);
    }
}

#[derive(Clone, Debug)]
pub struct TestCase {
    pub in_text: String,
    pub in_selection: Selection,
    pub in_keys: String,
    pub out_text: String,
    pub out_selection: Selection,
}

impl<S, R, V> From<(S, R, V)> for TestCase
where
    S: Into<String>,
    R: Into<String>,
    V: Into<String>,
{
    fn from((input, keys, output): (S, R, V)) -> Self {
        TestCase::from((input, keys, output, LineFeedHandling::default()))
    }
}

impl<S, R, V> From<(S, R, V, LineFeedHandling)> for TestCase
where
    S: Into<String>,
    R: Into<String>,
    V: Into<String>,
{
    fn from((input, keys, output, line_feed_handling): (S, R, V, LineFeedHandling)) -> Self {
        let (in_text, in_selection) = test::print(&line_feed_handling.apply(&input.into()));
        let (out_text, out_selection) = test::print(&line_feed_handling.apply(&output.into()));

        TestCase {
            in_text,
            in_selection,
            in_keys: keys.into(),
            out_text,
            out_selection,
        }
    }
}

#[inline]
pub async fn test_key_sequence(
    app: &mut TestApplication,
    in_keys: Option<&str>,
    test_fn: Option<&dyn Fn(&TestApplication)>,
    should_exit: bool,
) -> anyhow::Result<()> {
    test_key_sequences(app, vec![(in_keys, test_fn)], should_exit).await
}

#[allow(clippy::type_complexity)]
pub async fn test_key_sequences(
    app: &mut TestApplication,
    inputs: Vec<(Option<&str>, Option<&dyn Fn(&TestApplication)>)>,
    should_exit: bool,
) -> anyhow::Result<()> {
    // Command tests start from a ready fixture. Startup tests exercise input
    // arriving while the initial syntax tree is still being built.
    if app.editor.documents().any(|doc| doc.is_syntax_pending()) {
        tokio::time::timeout(Duration::from_secs(10), run_event_loop_until_idle(app)).await?;
    }

    const TIMEOUT: Duration = Duration::from_millis(500);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut rx_stream = UnboundedReceiverStream::new(rx);
    let num_inputs = inputs.len();

    for (i, (in_keys, test_fn)) in inputs.into_iter().enumerate() {
        let (view, doc) = current_ref!(app.editor);
        let state = test::plain(doc.text().slice(..), doc.selection(view.id));

        log::debug!("executing test with document state:\n\n-----\n\n{}", state);

        if let Some(in_keys) = in_keys {
            for key_event in parse_macro(in_keys)?.into_iter() {
                let key = Event::Key(tui::backend::native::adapt(key_event));
                log::trace!("sending key: {:?}", key);
                tx.send(Ok(key))?;
            }
        }

        let app_exited = !app.event_loop_until_idle(&mut rx_stream).await;

        if !app_exited {
            let (view, doc) = current_ref!(app.editor);
            let state = test::plain(doc.text().slice(..), doc.selection(view.id));

            log::debug!(
                "finished running test with document state:\n\n-----\n\n{}",
                state
            );
        }

        // the app should not exit from any test until the last one
        if i < num_inputs - 1 && app_exited {
            bail!("application exited before test function could run");
        }

        // verify if it exited on the last iteration if it should have and
        // the inverse
        if i == num_inputs - 1 && app_exited != should_exit {
            bail!("expected app to exit: {} != {}", should_exit, app_exited);
        }

        if let Some(test) = test_fn {
            test(app);
        };
    }

    if !should_exit {
        for key_event in parse_macro("<esc>:q!<ret>")?.into_iter() {
            tx.send(Ok(Event::Key(tui::backend::native::adapt(key_event))))?;
        }

        let event_loop = app.event_loop(&mut rx_stream);
        tokio::time::timeout(TIMEOUT, event_loop).await?;
    }

    let errs = app.close().await;

    if !errs.is_empty() {
        log::error!("Errors closing app");

        for err in errs {
            log::error!("{}", err);
        }

        bail!("Error closing app");
    }

    Ok(())
}

pub async fn test_key_sequence_with_input_text<T: Into<TestCase>>(
    app: Option<TestApplication>,
    test_case: T,
    test_fn: &dyn Fn(&TestApplication),
    should_exit: bool,
) -> anyhow::Result<()> {
    let test_case = test_case.into();

    let mut app = match app {
        Some(app) => app,
        None => TestApplication::new(
            Args::default(),
            test_config(),
            test_syntax_loader(None),
            WorkspaceTrust::fully_trusted(loader::workspace_trust_dir()),
        )?,
    };

    let (view, doc) = view::current!(app.editor);
    let sel = doc.selection(view.id).clone();

    // replace the initial text with the input text
    let transaction = Transaction::change_by_selection(doc.text(), &sel, |_| {
        (0, doc.text().len_chars(), Some((&test_case.in_text).into()))
    })
    .with_selection(test_case.in_selection.clone());

    view::editing::apply(doc, &transaction, view.id).unwrap();

    test_key_sequence(
        &mut app,
        Some(&test_case.in_keys),
        Some(test_fn),
        should_exit,
    )
    .await
}

/// Generates language config loader that merge in overrides, like a user language
/// config. The argument string must be a raw TOML document.
pub fn test_syntax_loader(overrides: Option<String>) -> language::syntax::Loader {
    let mut lang = loader::config::default_lang_config();

    if let Some(overrides) = overrides {
        let override_toml = toml::from_str(&overrides).unwrap();
        lang = loader::config::migration::merge_languages(lang, override_toml);
    }

    language::syntax::Loader::new(
        lang.try_into().unwrap(),
        loader::syntax::Resources::default(),
    )
    .unwrap()
}

/// Use this for very simple test cases where there is one input
/// document, selection, and sequence of key presses, and you just
/// want to verify the resulting document and selection.
pub async fn test_with_config<T: Into<TestCase>>(
    app_builder: AppBuilder,
    test_case: T,
) -> anyhow::Result<()> {
    let test_case = test_case.into();
    let app = app_builder.build()?;

    test_key_sequence_with_input_text(
        Some(app),
        test_case.clone(),
        &|app| {
            let doc = doc!(app.editor);
            assert_eq!(&test_case.out_text, doc.text());

            let mut selections: Vec<_> = doc.selections().cloned().collect();
            assert_eq!(1, selections.len());

            let sel = selections.pop().unwrap();
            assert_eq!(test_case.out_selection, sel);
        },
        false,
    )
    .await
}

pub async fn test<T: Into<TestCase>>(test_case: T) -> anyhow::Result<()> {
    test_with_config(AppBuilder::default(), test_case).await
}

pub fn temp_file_with_contents<S: AsRef<str>>(
    content: S,
) -> anyhow::Result<tempfile::NamedTempFile> {
    let mut temp_file = tempfile::NamedTempFile::new()?;

    temp_file
        .as_file_mut()
        .write_all(content.as_ref().as_bytes())?;

    temp_file.flush()?;
    temp_file.as_file_mut().sync_all()?;
    Ok(temp_file)
}

/// Generates a config with defaults more suitable for integration tests
pub fn test_config() -> Config {
    Config {
        editor: test_editor_config(),
        keys: term::keymap::default(),
        ..Default::default()
    }
}

pub fn test_editor_config() -> editor_config::Config {
    // The integration loop uses idle as a settling barrier after each input
    // sequence. Keep that barrier short; timing-specific tests can override it.
    let mut config = editor_config::Config {
        idle_timeout: Duration::from_millis(10),
        ..Default::default()
    };
    // Watcher and word-completion tests opt in; unrelated tests avoid background work.
    config.files.watch.enable = false;
    config.files.watch.watch_vcs = false;
    config.files.reload.enable = false;
    config.files.reload.poll.enable = false;
    config.lsp.enable = false;
    config.lsp.document_highlight.auto_trigger = false;
    config.completion.word.enable = false;
    // Trust everything implicitly so tests don't hit popups.
    config.workspace_trust.level = ImplicitTrustLevelConfig::Insecure;
    config
}

/// Creates a new temporary file that is set to read only. Useful for
/// testing write failures.
pub fn new_readonly_tempfile() -> anyhow::Result<NamedTempFile> {
    let mut file = tempfile::NamedTempFile::new()?;
    let metadata = file.as_file().metadata()?;
    let mut perms = metadata.permissions();
    perms.set_readonly(true);
    file.as_file_mut().set_permissions(perms)?;
    Ok(file)
}

/// Creates a new temporary file in the directory that is set to read only. Useful for
/// testing write failures.
pub fn new_readonly_tempfile_in_dir(
    dir: impl AsRef<std::path::Path>,
) -> anyhow::Result<NamedTempFile> {
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    let metadata = file.as_file().metadata()?;
    let mut perms = metadata.permissions();
    perms.set_readonly(true);
    file.as_file_mut().set_permissions(perms)?;
    Ok(file)
}

type HandlerSetup = Box<dyn FnOnce(&mut view::handlers::Handlers, &editor_config::Config)>;

pub struct AppBuilder {
    events: event::EventHub,
    args: Args,
    config: Config,
    syn_loader: language::syntax::Loader,
    input: Option<(String, Selection)>,
    handler_setup: HandlerSetup,
    startup_plugins: StartupPlugins,
}

impl Default for AppBuilder {
    fn default() -> Self {
        Self {
            events: event::EventHub::default(),
            args: Args::default(),
            config: test_config(),
            syn_loader: test_syntax_loader(None),
            input: None,
            handler_setup: Box::new(|_, _| {}),
            startup_plugins: StartupPlugins::default(),
        }
    }
}

impl AppBuilder {
    pub fn new() -> Self {
        AppBuilder::default()
    }

    pub fn with_split(mut self, split: view::tree::Layout) -> Self {
        self.args.split = Some(split);
        self
    }

    pub fn with_file<P: Into<PathBuf>>(
        mut self,
        path: P,
        pos: Option<editor_core::Position>,
    ) -> Self {
        self.args.files.insert(
            path.into(),
            vec![FileSelection::Point(pos.unwrap_or_default())],
        );

        self
    }

    // Remove this attribute once `with_config` is used in a test:
    #[allow(dead_code)]
    pub fn with_config(mut self, mut config: Config) -> Self {
        let keys = replace(&mut config.keys, term::keymap::default());
        merge_keys(&mut config.keys, keys);
        self.config = config;
        self
    }

    pub fn with_input_text<S: Into<String>>(mut self, input_text: S) -> Self {
        self.input = Some(test::print(&input_text.into()));
        self
    }

    pub fn with_lang_loader(mut self, syn_loader: language::syntax::Loader) -> Self {
        self.syn_loader = syn_loader;
        self
    }

    pub fn with_startup_plugins(mut self, plugins: StartupPlugins) -> Self {
        self.startup_plugins = plugins;
        self
    }

    pub fn with_events(mut self, events: event::EventHub) -> Self {
        self.events = events;
        self
    }

    pub fn with_handler_setup(
        mut self,
        setup: impl FnOnce(&mut view::handlers::Handlers, &editor_config::Config) + 'static,
    ) -> Self {
        self.handler_setup = Box::new(setup);
        self
    }

    pub fn build(self) -> anyhow::Result<TestApplication> {
        if let Some(path) = &self.args.working_directory {
            bail!("Changing the working directory to {path:?} is not yet supported for integration tests");
        }

        if let Some((path, _)) = self.args.files.first().filter(|p| p.0.is_dir()) {
            bail!("Having the directory {path:?} in args.files[0] is not yet supported for integration tests");
        }

        let mut app = TestApplication::with_startup_plugins(
            self.args,
            self.config,
            self.syn_loader,
            WorkspaceTrust::fully_trusted(loader::workspace_trust_dir()),
            self.startup_plugins,
            self.events,
            self.handler_setup,
        )?;

        if let Some((text, selection)) = self.input {
            let (view, doc) = view::current!(app.editor);
            let sel = doc.selection(view.id).clone();
            let trans = Transaction::change_by_selection(doc.text(), &sel, |_| {
                (0, doc.text().len_chars(), Some((text.clone()).into()))
            })
            .with_selection(selection);

            // replace the initial text with the input text
            view::editing::apply(doc, &trans, view.id).unwrap();
        }

        Ok(app)
    }
}

pub async fn run_event_loop_until_idle(app: &mut TestApplication) {
    let (_, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut rx_stream = UnboundedReceiverStream::new(rx);
    app.event_loop_until_idle(&mut rx_stream).await;
}

/// Send input and settle callbacks while keeping the application open for the
/// next edit or provider update in a lifecycle test.
pub async fn keys(app: &mut TestApplication, keys: &str) -> anyhow::Result<()> {
    let mut events = futures_util::stream::iter(
        parse_macro(keys)?
            .into_iter()
            .map(|key| Ok(Event::Key(tui::backend::native::adapt(key)))),
    );
    app.editor.reset_idle_timer();
    tokio::time::timeout(
        Duration::from_secs(10),
        app.event_loop_until_idle(&mut events),
    )
    .await?;
    Ok(())
}

pub fn assert_file_has_content(file: &mut NamedTempFile, content: &str) -> anyhow::Result<()> {
    reload_file(file)?;

    let mut file_content = String::new();
    file.read_to_string(&mut file_content)?;
    assert_eq!(file_content, content);

    Ok(())
}

pub fn assert_status_not_error(editor: &Editor) {
    if let Some((_, sev)) = editor.get_status() {
        assert_ne!(&Severity::Error, sev);
    }
}

/// The completions a completer produced, running deferred work inline.
pub fn completions(
    result: term::ui::completers::CompletionResult,
) -> Vec<term::ui::prompt::Completion> {
    match result {
        term::ui::completers::CompletionResult::Immediate(completions) => completions,
        term::ui::completers::CompletionResult::Deferred(compute) => {
            compute(&event::TaskController::new().restart())
        }
    }
}

pub fn reload_file(file: &mut NamedTempFile) -> anyhow::Result<()> {
    let path = file.path();
    let f = std::fs::OpenOptions::new()
        .write(true)
        .read(true)
        .open(path)?;
    *file.as_file_mut() = f;
    Ok(())
}

/// Terminate the selected adapter session and process its final messages before closing.
pub async fn finish_debugger(
    app: &mut TestApplication,
    id: dap::DebugAdapterId,
) -> anyhow::Result<()> {
    app.editor
        .debugger_command(view::debugger::DebuggerCommand::Terminate)?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while app.editor.debugger().get_session(id).is_some() {
            run_event_loop_until_idle(app).await;
        }
    })
    .await?;
    assert!(app.close().await.is_empty());
    Ok(())
}

/// Build the compositor context shared by component integration fixtures.
pub(crate) fn component_context<'a>(
    app: &'a mut term::application::TestApplication,
    config: &'a term::config::Config,
    updates: &'a tokio::sync::mpsc::UnboundedSender<term::config::ConfigEvent>,
    jobs: &'a mut term::job::Jobs,
) -> term::compositor::Context<'a> {
    term::compositor::Context {
        config: term::config::Context {
            current: config,
            updates,
        },
        editor: &mut app.editor,
        interaction: &mut app.interaction,
        jobs,
        scroll: None,
        image_picker: None,
        is_cursor_owner: false,
    }
}
