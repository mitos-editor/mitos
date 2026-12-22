use crate::__private::bindings::mitos::plugin::registry;
// Only document events can be registered with Plugin::on.
macro_rules! document_events {
    ($($event:ident),+ $(,)?) => {
        /// The event that triggered a document hook.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Event { $($event),+ }

        impl From<Event> for registry::Event {
            fn from(event: Event) -> Self {
                match event { $(Event::$event => Self::$event),+ }
            }
        }

        impl TryFrom<registry::Event> for Event {
            type Error = &'static str;
            fn try_from(event: registry::Event) -> Result<Self, Self::Error> {
                match event {
                    $(registry::Event::$event => Ok(Self::$event),)+
                    _ => Err("expected a document event"),
                }
            }
        }
    }
}
document_events!(
    DocumentOpen,
    PostSave,
    DocumentChange,
    DocumentClose,
    FocusGained,
    FocusLost,
    SelectionChange,
    ModeChange,
    Idle,
);

/// A subscription to editor events.
pub struct Hook(pub(crate) registry::Hook);

impl Hook {
    /// Give diagnostics a stable source independent of registration order.
    pub fn name(&mut self, name: &str) -> &mut Self {
        self.0.name = name.into();
        self
    }

    /// Only run for documents with the given language name.
    pub fn language(&mut self, language: &str) -> &mut Self {
        self.0.language = Some(language.into());
        self
    }
}

/// Events delivered to one handler. Pass an event or an array of events to `Plugin::on`.
pub struct Events(pub(crate) Vec<Event>);

impl From<Event> for Events {
    fn from(event: Event) -> Self {
        Self(vec![event])
    }
}

impl<const N: usize> From<[Event; N]> for Events {
    fn from(events: [Event; N]) -> Self {
        Self(Vec::from(events))
    }
}
