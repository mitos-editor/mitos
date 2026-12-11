//! Per-view search statistics, bounded workers, and snapshot-checked publication.
mod query;
mod state;
mod worker;

use crate::events::{ConfigDidChange, DocumentFocusLost};
use editor_config::SearchHighlightMode;
pub use query::Query;
pub(crate) use state::State;
pub use worker::Handler;

#[derive(Clone, Debug)]
pub enum Highlight {
    Preview(Query),
    Committed(Query),
}

impl Highlight {
    pub fn query(&self) -> &Query {
        match self {
            Self::Preview(query) | Self::Committed(query) => query,
        }
    }

    pub fn visible_query(&self, mode: SearchHighlightMode) -> Option<&Query> {
        match (mode, self) {
            (SearchHighlightMode::Persistent, _)
            | (SearchHighlightMode::Preview, Self::Preview(_)) => Some(self.query()),
            _ => None,
        }
    }
}

pub(crate) fn register_hooks(events: &event::EventHub) {
    event::register_hook!(events => move |event: &mut ConfigDidChange<'_>| {
        if event.old.search.smart_case != event.new.search.smart_case
            || event.old.search.wrap_around != event.new.search.wrap_around
            || event.old.search.max_matches != event.new.search.max_matches
            || event.old.statusline.shows_search_position()
                != event.new.statusline.shows_search_position()
        {
            for doc in event.editor.documents_mut() {
                doc.invalidate_search_counts();
            }
        }
        Ok(())
    });
    event::register_hook!(events => move |event: &mut DocumentFocusLost<'_>| {
        if event
            .editor
            .tree
            .try_get(event.view)
            .is_none_or(|view| view.document_id() != event.doc)
            && let Some(doc) = event.editor.document_mut(event.doc)
            && let Some(state) = doc.search_state_mut(event.view)
        {
            state.leave_document();
        }
        Ok(())
    });
}
