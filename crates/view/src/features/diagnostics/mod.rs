//! Diagnostic storage, edit mapping, protocol publication, and presentation.

mod document;
mod files;
pub use files::UnopenedDiagnostic;
pub(crate) use files::{register_hooks, FileReport, FileReports, Finding};
mod protocol;
pub mod pull;

pub use protocol::{diagnostic_to_lsp_diagnostic, LspDiagnostics};

use std::cell::Cell;
use std::num::NonZeroUsize;
use std::sync::atomic::{self, AtomicUsize};
use std::sync::Arc;
use std::time::Duration;

use event::{send_blocking, AsyncHook};
use tokio::sync::mpsc::Sender;
use tokio::time::Instant;

use crate::{events::DiagnosticsDidChange, Document, DocumentId, Editor, ViewId};
use ::diagnostics::{Diagnostic, DiagnosticProvider, Severity};

#[derive(Debug)]
pub enum DiagnosticEvent {
    CursorLineChanged { generation: usize },
    Refresh,
}

struct DiagnosticTimeout {
    redraw: event::Redraw,
    active_generation: Arc<AtomicUsize>,
    generation: usize,
}

const TIMEOUT: Duration = Duration::from_millis(350);

impl AsyncHook for DiagnosticTimeout {
    type Event = DiagnosticEvent;

    fn handle_event(
        &mut self,
        event: DiagnosticEvent,
        timeout: Option<Instant>,
    ) -> Option<Instant> {
        match event {
            DiagnosticEvent::CursorLineChanged { generation } => {
                if generation > self.generation {
                    self.generation = generation;
                    Some(Instant::now() + TIMEOUT)
                } else {
                    timeout
                }
            }
            DiagnosticEvent::Refresh if timeout.is_some() => Some(Instant::now() + TIMEOUT),
            DiagnosticEvent::Refresh => None,
        }
    }

    fn finish_debounce(&mut self) {
        if self.active_generation.load(atomic::Ordering::Relaxed) < self.generation {
            self.active_generation
                .store(self.generation, atomic::Ordering::Relaxed);
            self.redraw.request();
        }
    }
}

pub struct DiagnosticsHandler {
    redraw: event::Redraw,
    active_generation: Arc<AtomicUsize>,
    generation: Cell<usize>,
    last_doc: Cell<DocumentId>,
    last_cursor_line: Cell<usize>,
    pub active: bool,
    pub events: Sender<DiagnosticEvent>,
}

// make sure we never share handlers across multiple views this is a stop
// gap solution. We just shouldn't be cloneing a view to begin with (we do
// for :hsplit/vsplit) and really this should not be view specific to begin with
// but to fix that larger architecutre changes are needed
impl Clone for DiagnosticsHandler {
    fn clone(&self) -> Self {
        Self::new(self.redraw.clone())
    }
}

impl DiagnosticsHandler {
    #[allow(clippy::new_without_default)]
    pub fn new(redraw: event::Redraw) -> Self {
        let active_generation = Arc::new(AtomicUsize::new(0));
        let events = DiagnosticTimeout {
            redraw: redraw.clone(),
            active_generation: active_generation.clone(),
            generation: 0,
        }
        .spawn();
        Self {
            redraw,
            active_generation,
            generation: Cell::new(0),
            events,
            last_doc: Cell::new(DocumentId(NonZeroUsize::new(usize::MAX).unwrap())),
            last_cursor_line: Cell::new(usize::MAX),
            active: true,
        }
    }
}

impl DiagnosticsHandler {
    pub fn immediately_show_diagnostic(&self, doc: &Document, view: ViewId) {
        self.last_doc.set(doc.id());
        let cursor_line = doc
            .selection(view)
            .primary()
            .cursor_line(doc.text().slice(..));
        self.last_cursor_line.set(cursor_line);
        self.active_generation
            .store(self.generation.get(), atomic::Ordering::Relaxed);
    }
    pub fn show_cursorline_diagnostics<'a>(
        &self,
        doc: impl Into<crate::document::PresentedDocument<'a>>,
        view: ViewId,
    ) -> bool {
        let doc = doc.into();
        if !self.active {
            return false;
        }
        let cursor_line = doc
            .selection(view)
            .primary()
            .cursor_line(doc.text().slice(..));
        if self.last_cursor_line.get() == cursor_line && self.last_doc.get() == doc.source().id() {
            let active_generation = self.active_generation.load(atomic::Ordering::Relaxed);
            self.generation.get() == active_generation
        } else {
            self.last_doc.set(doc.source().id());
            self.last_cursor_line.set(cursor_line);
            self.generation.set(self.generation.get() + 1);
            send_blocking(
                &self.events,
                DiagnosticEvent::CursorLineChanged {
                    generation: self.generation.get(),
                },
            );
            false
        }
    }
}

impl Editor {
    pub(crate) fn notify_diagnostics_changed(
        &mut self,
        docs: impl IntoIterator<Item = DocumentId>,
    ) {
        let events = self.events().clone();
        for doc in docs {
            events
                .dispatch(DiagnosticsDidChange { editor: self, doc })
                .report_to(self.status_sender());
        }
    }
}

fn source(provider: &DiagnosticProvider) -> Option<Box<str>> {
    match provider {
        DiagnosticProvider::Plugin(name) => Some(name.as_ref().into()),
        _ => None,
    }
}

/// Build a diagnostic from a zero-based line and character offsets.
/// Equal offsets mark a point.
pub(crate) fn new_diagnostic(
    provider: &DiagnosticProvider,
    line: usize,
    start: usize,
    end: usize,
    severity: Severity,
    message: Box<str>,
) -> Diagnostic {
    Diagnostic {
        range: diagnostics::Range { start, end },
        ends_at_word: false,
        starts_at_word: false,
        zero_width: start == end,
        line,
        message,
        severity: Some(severity),
        code: None,
        provider: provider.clone(),
        tags: Vec::new(),
        source: source(provider),
        data: None,
    }
}
