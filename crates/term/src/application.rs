//! Frontend state, event loop, signals, and shutdown.
//! Private adapters own startup, configuration, protocol dispatch, and rendering.

use arc_swap::ArcSwap;
use futures_util::Stream;
use ratatui_image::picker::{cap_parser::QueryStdioOptions, Picker, ProtocolType};
use tui::backend::{Backend, BackendExt};
use view::Editor;

mod configuration;
mod draft_policy;
mod drafts;
mod events;
mod input;
mod interactive;
mod lsp;
mod program_resume;
mod recovery;
mod render;
mod session;
#[cfg(not(windows))]
mod signals;
mod startup;
#[cfg(test)]
pub(crate) mod test;

pub(crate) use draft_policy::{recover_policy, DraftAccess};
pub(crate) use drafts::recover;
pub use startup::StartupPlugins;

use crate::{
    compositor::{self, Compositor},
    config::Config,
    job::Jobs,
};

use std::sync::Arc;

use anyhow::Error;

#[cfg(not(windows))]
type Signal = i32;
#[cfg(windows)]
type Signal = ();
type Signals = futures_util::stream::BoxStream<'static, Signal>;

#[cfg(not(windows))]
use tui::backend::TerminaBackend;

#[cfg(windows)]
use tui::backend::CrosstermBackend;

use tui::backend::TestBackend;

#[cfg(not(windows))]
type TerminalBackend = TerminaBackend;
#[cfg(windows)]
type TerminalBackend = CrosstermBackend<std::io::Stdout>;

#[cfg(not(windows))]
type TerminalEvent = termina::Event;
#[cfg(windows)]
type TerminalEvent = crossterm::event::Event;

pub type Application = App<TerminalBackend>;
pub type TestApplication = App<TestBackend>;

pub struct App<B: Backend + BackendExt> {
    compositor: Compositor,
    terminal: tui::Terminal<B>,
    render_state: render::RenderState,
    pub editor: Editor,
    pub interaction: crate::compositor::InteractionState,
    image_picker: Option<Picker>,

    config: Arc<ArcSwap<Config>>,
    config_updates: (
        tokio::sync::mpsc::UnboundedSender<crate::config::ConfigEvent>,
        tokio::sync::mpsc::UnboundedReceiver<crate::config::ConfigEvent>,
    ),

    signals: Signals,
    jobs: Jobs,
    terminal_input: Option<input::Control>,
    _presentation_hooks: event::HookRegistration,
    session_hook: Option<session::SessionHook>,
    program_resume: Option<program_resume::ProgramResume>,
    recovery: Option<recovery::Recovery>,

    theme_mode: Option<theme::Mode>,
}

impl<B: Backend + BackendExt> App<B>
where
    B::Error: std::error::Error + Send + Sync + 'static,
{
    /// Screen and cursor state exposed to the integration test harness.
    pub fn terminal_backend(&self) -> &B {
        self.terminal.backend()
    }

    /// Queue a completion for this application's editor and compositor.
    pub fn job_sender(&self) -> crate::job::JobSender {
        self.jobs.sender()
    }

    fn compositor_with_context<'a>(
        &'a mut self,
        config: &'a Config,
    ) -> (&'a mut Compositor, compositor::Context<'a>) {
        let context = compositor::Context {
            config: crate::config::Context {
                current: config,
                updates: &self.config_updates.0,
            },
            editor: &mut self.editor,
            interaction: &mut self.interaction,
            jobs: &mut self.jobs,
            scroll: None,
            image_picker: self.image_picker.as_ref(),
            is_cursor_owner: false,
        };
        (&mut self.compositor, context)
    }

    pub async fn event_loop<S>(&mut self, input_stream: &mut S) -> std::io::Result<()>
    where
        S: Stream<Item = std::io::Result<TerminalEvent>> + Unpin,
    {
        self.request_frame();
        self.pump(input_stream, false).await?;
        Ok(())
    }

    pub async fn event_loop_until_idle<S>(&mut self, input_stream: &mut S) -> std::io::Result<bool>
    where
        S: Stream<Item = std::io::Result<TerminalEvent>> + Unpin,
    {
        self.pump(input_stream, true).await
    }

    /// The idle probe and timeout messages must agree about outstanding work.
    fn pending_work(&self) -> Option<&'static str> {
        if self.render_state.requested.is_some() {
            Some("a requested frame")
        } else if !self.config_updates.1.is_empty() {
            Some("a configuration update")
        } else if !self.jobs.wait_futures.is_empty() {
            Some("a required job")
        } else if self.editor.has_pending_writes() {
            Some("a document write")
        } else if self.editor.has_pending_shell_filters() {
            Some("a shell filter")
        } else if self.jobs.command_expansion.is_running() {
            Some("command expansion")
        } else if self.editor.plugin_work_pending() {
            Some("plugin work")
        } else if self.interaction.smooth_scroll.task.is_running() {
            Some("smooth scrolling")
        } else if self.editor.documents().any(|doc| doc.is_syntax_pending()) {
            Some("syntax parsing")
        } else if self.compositor.has_pending_render() {
            Some("a component render")
        } else {
            None
        }
    }

    async fn pump<S>(&mut self, input_stream: &mut S, until_idle: bool) -> std::io::Result<bool>
    where
        S: Stream<Item = std::io::Result<TerminalEvent>> + Unpin,
    {
        let mut idle_seen = false;
        loop {
            if self.jobs.wait_futures.is_empty() {
                self.editor.run_after_writes();
            }
            if self.editor.should_close() {
                return Ok(false);
            }

            // One input event can enqueue several callbacks. Drain a bounded
            // batch before accepting more input so synchronous event hooks do
            // not spend every keystroke waiting for space in their own queue.
            if self.drain_ready_callbacks() > 0 {
                idle_seen = false;
                if until_idle {
                    self.editor.reset_idle_timer();
                }
            }

            if self.editor.should_close() {
                return Ok(false);
            }

            let mut frame_deadline = None;
            if self.render_state.requested.is_some() {
                let area = self.update_components();
                frame_deadline = self.frame_deadline();
                if frame_deadline.is_some_and(|due| due <= tokio::time::Instant::now()) {
                    self.draw_frame(area);
                    frame_deadline = None;
                }
            }
            let animation_deadline = self
                .render_state
                .animation_deadline
                .filter(|_| frame_deadline.is_none());

            use futures_util::StreamExt;

            // Idle is reported after its requested frame and accepted work finish.
            if until_idle && idle_seen && self.pending_work().is_none() {
                use futures_util::FutureExt;
                // A cooperative stream may yield with input still queued. This
                // single readiness probe must distinguish that from an empty queue.
                if let Some(Some(event)) =
                    tokio::task::unconstrained(input_stream.next()).now_or_never()
                {
                    self.handle_terminal_events(event?).await;
                    idle_seen = false;
                    continue;
                }
                return Ok(true);
            }

            // Keep callbacks and saves progressing even when terminal input is
            // continuously ready; input priority can fill the callback queue.
            tokio::select! {
                _ = async {
                    if let Some(recovery) = &mut self.recovery {
                        recovery.timer.tick().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    if let Some(recovery) = &mut self.recovery {
                        recovery.checkpoint(&self.editor);
                    }
                }
                _ = async {
                    if let Some(resume) = &mut self.program_resume {
                        resume.timer.tick().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => self.checkpoint_program_resume(false),
                _ = async {
                    if let Some(due) = frame_deadline { tokio::time::sleep_until(due).await; }
                    else { std::future::pending::<()>().await; }
                } => {},
                _ = async {
                    if let Some(due) = animation_deadline { tokio::time::sleep_until(due).await; }
                    else { std::future::pending::<()>().await; }
                } => {
                    self.request_frame();
                    continue;
                },
                Some(signal) = self.signals.next() => {
                    idle_seen = false;
                    if !self.handle_signals(signal).await {
                        return Ok(false);
                    };
                }
                Some(request) = self.jobs.interactive_requests.recv() => {
                    idle_seen = false;
                    match self.interactive_shell(request).await {
                        Ok(true) => {},
                        Ok(false) => return Ok(false),
                        Err(error) => {
                            log::error!("Could not restore terminal after interactive shell: {error}");
                            return Ok(false);
                        }
                    }
                }
                Some(event) = input_stream.next() => {
                    idle_seen = false;
                    self.handle_terminal_events(event?).await;
                }
                Some(event) = self.config_updates.1.recv() => {
                    idle_seen = false;
                    if self.apply_config_update(event) {
                        self.request_frame();
                    }
                }
                Some(callback) = self.jobs.callbacks.recv() => {
                    idle_seen = false;
                    self.apply_callback(Ok(Some(callback)));
                }
                Some(callback) = self.jobs.wait_futures.next() => {
                    idle_seen = false;
                    self.apply_callback(callback);
                }
                event = self.editor.wait_event() => {
                    idle_seen = self.handle_editor_event(event).await;
                }
            }

            // The explicit idle pump waits for accepted work and queued input.
            if until_idle {
                self.editor.reset_idle_timer();
            }
        }
    }

    fn detect_image_picker(&mut self) -> Result<Picker, ratatui_image::errors::Errors> {
        #[cfg(not(windows))]
        {
            use std::io::{stdin, stdout, IsTerminal};

            // Termina reads and writes through /dev/tty when stdio is redirected.
            let stdio = if stdin().is_terminal() && stdout().is_terminal() {
                None
            } else {
                Some(QueryStdioOptions::stdio_dev_tty()?)
            };
            let picker = Picker::from_query_stdio_with_options(QueryStdioOptions {
                stdio,
                ..Default::default()
            })?;

            if picker.protocol_type() == ProtocolType::Halfblocks
                && let Ok(size) = self.terminal.backend_mut().window_size()
                && let Some(width @ 1..) = size.pixels.width.checked_div(size.columns_rows.width)
                && let Some(height @ 1..) = size.pixels.height.checked_div(size.columns_rows.height)
            {
                #[expect(
                    deprecated,
                    reason = "preserve iTerm2 detection with an ioctl cell size"
                )]
                return Ok(Picker::from_fontsize((width, height).into()));
            }

            Ok(picker)
        }
        #[cfg(windows)]
        Picker::from_query_stdio_with_options(QueryStdioOptions::default())
    }

    #[cfg(windows)]
    // no signal handling available on windows
    pub async fn handle_signals(&mut self, _signal: ()) -> bool {
        true
    }

    fn restore_term(&mut self) -> std::io::Result<()> {
        self.render_state.terminal_progress_sent = None;
        self.terminal.show_cursor().ok();
        self.terminal.backend_mut().restore()
    }

    pub async fn run<S>(&mut self, input_stream: &mut S) -> Result<i32, Error>
    where
        S: Stream<Item = std::io::Result<TerminalEvent>> + Unpin,
    {
        self.terminal.backend_mut().claim()?;

        if self.terminal_input.is_some() {
            self.image_picker = self.detect_image_picker()
                .map_err(|err| {
                    log::warn!(
                        "failed to detect terminal image capabilities, disabling image previews: {err}"
                    );
                })
                .ok()
                .filter(|picker| picker.protocol_type() != ProtocolType::Halfblocks);
            log::debug!(
                "terminal image protocol: {:?}",
                self.image_picker
                    .as_ref()
                    .map(|picker| picker.protocol_type())
            );
        }

        self.checkpoint_program_resume(true);
        let input = self.event_loop(input_stream).await;

        if input.is_ok()
            && self.editor.should_close()
            && let Some(resume) = self.program_resume.take()
        {
            resume.quit(self.terminal.backend_mut());
        }

        let close_errs = self.close().await;
        if input.is_err() {
            if let Some(recovery) = self.recovery.take() {
                recovery.preserve(&self.editor).await;
            }
        } else {
            self.finish_workspace_recovery().await;
        }
        let restored = self.restore_term();

        for err in close_errs {
            self.editor.exit_code = 1;
            eprintln!("Error: {}", err);
        }

        if let Err(error) = input {
            if let Err(restore_error) = restored {
                log::error!("Could not restore terminal after input failed: {restore_error}");
            }
            return Err(Error::new(error).context("Failed to read terminal input"));
        }
        restored?;
        Ok(self.editor.exit_code)
    }

    async fn finish_workspace_recovery(&mut self) {
        if self.editor.should_close()
            && let Some(recovery) = self.recovery.take()
        {
            let keep_layout = self
                .session_hook
                .as_ref()
                .is_some_and(session::SessionHook::save_failed);
            recovery.quit(keep_layout).await;
        }
    }

    fn checkpoint_program_resume(&mut self, force: bool) {
        if let Some(resume) = &mut self.program_resume {
            resume.checkpoint(&self.editor, self.terminal.backend_mut(), force);
        }
    }

    pub async fn close(&mut self) -> Vec<anyhow::Error> {
        // [NOTE] we intentionally do not return early for errors because we
        //        want to try to run as much cleanup as we can, regardless of
        //        errors along the way
        let mut errs = Vec::new();

        // Continue serving formatter/code-action callbacks while all accepted saves drain.
        // A failed operation must not abandon unrelated accepted jobs or writes.
        self.editor.cancel_after_writes();
        while !self.jobs.wait_futures.is_empty() || self.editor.has_pending_writes() {
            use futures_util::StreamExt;
            use view::editor::EditorEvent;
            tokio::select! {
                result = async {
                    tokio::select! {
                        Some(result) = self.jobs.wait_futures.next() => result,
                        Some(callback) = self.jobs.callbacks.recv() => Ok(Some(callback)),
                    }
                } => {
                    match self.jobs.try_handle_callback(
                        crate::config::Context { current: &self.config.load(), updates: &self.config_updates.0 },
                        &mut self.editor,
                        &mut self.interaction,
                        &mut self.compositor,
                        result,
                    ) {
                        Ok(()) => (),
                        Err(error) => errs.push(error),
                    }
                }
                event = self.editor.wait_event() => {
                    if let EditorEvent::DocumentSaved(Err(error)) = event {
                        errs.push(error);
                    } else {
                        self.handle_editor_event(event).await;
                    }
                }
            }
        }

        self.editor.flush_file_history();
        self.editor.registers.flush_prompt_history();
        self.editor.close_language_servers(None).await;

        errs
    }
}

#[cfg(test)]
mod save_tests;

impl Application {
    /// Enable native terminal resume with the token taken at process entry.
    pub fn enable_program_resume(
        &mut self,
        token: std::ffi::OsString,
        config: Option<&std::path::Path>,
    ) {
        match program_resume::ProgramResume::new(token, &loader::state_dir(), config) {
            Ok(resume) => self.program_resume = resume,
            Err(error) => log::warn!("Could not enable terminal resume: {error}"),
        }
    }

    #[cfg(not(windows))]
    pub fn event_stream(
        &self,
    ) -> impl Stream<Item = std::io::Result<TerminalEvent>> + Unpin + use<> {
        use termina::Terminal as _;
        input::Events::new(
            self.terminal.backend().terminal().event_reader(),
            self.terminal_input.clone().expect("native terminal input"),
        )
    }

    #[cfg(windows)]
    pub fn event_stream(
        &self,
    ) -> impl Stream<Item = std::io::Result<TerminalEvent>> + Unpin + use<> {
        input::Events::new(self.terminal_input.clone().expect("native terminal input"))
    }
}

impl TestApplication {
    /// Wait for the test frontend to settle, reporting what blocked it on timeout.
    #[cfg(any(test, feature = "integration"))]
    pub async fn wait_until_idle<S>(
        &mut self,
        input: &mut S,
        timeout: std::time::Duration,
    ) -> anyhow::Result<bool>
    where
        S: Stream<Item = std::io::Result<TerminalEvent>> + Unpin,
    {
        use anyhow::Context as _;
        tokio::time::timeout(timeout, self.event_loop_until_idle(input))
            .await
            .with_context(|| {
                let reason = self.pending_work().unwrap_or("the next idle event");
                format!("timed out waiting for {reason}")
            })?
            .map_err(Into::into)
    }

    pub fn event_stream(
        &self,
    ) -> impl Stream<Item = std::io::Result<TerminalEvent>> + Unpin + use<> {
        futures_util::stream::pending()
    }
}
