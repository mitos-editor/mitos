//! Register commands, event hooks, and pickers in a setup function exported with [`export!`].
//! Each callback receives only the operations available to it.
//!
//! The crate version matches the WIT interface. Check `ms --health --summary` for
//! the editor's plugin API version. Patch releases share the same interface.

mod command;
pub use command::{Arg, Args, Completer, Completion, Flag};
mod context;
mod language;
pub use language::{DocumentLink, InlayHint, ProviderContext, Symbol, TextObject};
mod picker;
mod registry;
mod ui;
pub use ui::{Response, Ui};

pub use context::{
    BufferMetadata, CommandContext, CompletionContext, Decoration, Diagnostic, DocumentContext,
    FilePosition, JobEvent, Location, OutputMode, PickerContext, Position, ProcessOptions,
    ProcessOutput, Range, Selection, SelectionRange, Severity, Storage, StorageScope, SyntaxNode,
    SyntaxTag, TextEdit, WorkspaceContext, WorkspaceOpenContext,
};
pub use picker::{FileTarget, Page, Picker, PickerAction, PickerDetail, PickerItem, PickerTone};
pub use registry::{Command, Event, Events, Hook, Plugin};

/// A callback error message for Mitos to display or log.
pub type Result<T = ()> = std::result::Result<T, String>;

/// Export one setup function. Use `fn setup(editor: &mut mitos_plugin::Plugin)`.
/// Register the same commands and hooks each time Mitos creates an instance.
#[macro_export]
macro_rules! export {
    ($setup:path) => {
        struct MitosPluginSetup;

        impl $crate::__private::Setup for MitosPluginSetup {
            fn setup(editor: &mut $crate::Plugin) {
                $setup(editor);
            }
        }

        type MitosPlugin = $crate::__private::Component<MitosPluginSetup>;
        $crate::__private::bindings::export!(MitosPlugin with_types_in $crate::__private::bindings);
    };
}

#[doc(hidden)]
pub mod __private {
    use std::{cell::RefCell, marker::PhantomData};

    use crate::{CommandContext, Page, PickerAction, Plugin, Result};

    pub mod bindings {
        wit_bindgen::generate!({
            world: "plugin",
            pub_export_macro: true,
        });
    }

    use bindings::exports::mitos::plugin::callbacks;

    thread_local! {
        static REGISTRY: RefCell<Plugin> = RefCell::new(Plugin::default());
    }

    pub struct Component<T>(PhantomData<T>);

    pub trait Setup {
        fn setup(editor: &mut Plugin);
    }

    impl<T: Setup> callbacks::Guest for Component<T> {
        fn setup() {
            let mut editor = Plugin::default();
            T::setup(&mut editor);
            editor.publish();
            REGISTRY.set(editor);
        }

        fn run_command(
            name: String,
            args: Vec<String>,
            options: callbacks::CommandOptions,
        ) -> Result {
            REGISTRY.with_borrow_mut(|editor| editor.run(&name, &CommandContext(options), &args))
        }

        fn handle_event(name: String, event: callbacks::Event) -> Result {
            REGISTRY.with_borrow_mut(|editor| editor.handle(&name, event))
        }

        fn provide(slot: u32, at: Option<crate::Position>) -> Result<callbacks::Contribution> {
            REGISTRY.with_borrow_mut(|editor| editor.provide(slot, at))
        }

        fn respond(handler: u32, value: String) -> Result {
            REGISTRY.with_borrow_mut(|editor| editor.respond(handler, &value))
        }
        fn complete(provider: String, input: String) -> Result<Vec<String>> {
            REGISTRY.with_borrow_mut(|editor| editor.complete(&provider, &input))
        }
        fn search_picker(
            provider: String,
            args: Vec<String>,
            query: String,
            page: u32,
        ) -> Result<Page> {
            REGISTRY.with_borrow_mut(|editor| editor.search_picker(&provider, &args, &query, page))
        }

        fn accept_picker(
            provider: String,
            args: Vec<String>,
            id: String,
        ) -> Result<Option<PickerAction>> {
            REGISTRY.with_borrow_mut(|editor| editor.accept_picker(&provider, &args, &id))
        }
    }
}
