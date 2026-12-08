//! Register commands, motions, event hooks, and pickers in a setup function exported with [`export!`].
//! Each callback receives only the operations available to it.
//!
//! The crate version matches the WIT interface. Check `ms --health --summary` for
//! the editor's plugin API version. Patch releases share the same interface.

mod context;
pub mod motion;
mod picker;
mod registry;

pub use context::{
    BufferMetadata, CommandContext, Diagnostic, DocumentContext, FilePosition, Location,
    OutputMode, PickerContext, ProcessOptions, ProcessOutput, Range, Selection, SelectionRange,
    Severity, SyntaxNode, SyntaxTag, TextEdit, WorkspaceContext,
};
pub use picker::{FileTarget, Picker, PickerAction, PickerDetail, PickerItem, PickerTone};
pub use registry::{Argument, Command, Completion, Event, Events, Hook, Plugin};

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

    use crate::{CommandContext, PickerAction, PickerItem, Plugin, Result};

    pub mod bindings {
        wit_bindgen::generate!({
            world: "motion-plugin",
            pub_export_macro: true,
        });
    }

    use bindings::exports::mitos::plugin::{callbacks, motions};

    thread_local! {
        static REGISTRY: RefCell<Plugin> = RefCell::new(Plugin::default());
    }

    pub struct Component<T>(PhantomData<T>);

    pub trait Setup {
        fn setup(editor: &mut Plugin);
    }

    impl<T: Setup> motions::Guest for Component<T> {
        fn step(
            name: String,
            view: motions::Viewport,
            query: String,
            input: motions::Key,
        ) -> Result<motions::Outcome> {
            REGISTRY.with_borrow_mut(|editor| editor.step(&name, &view, query, input))
        }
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

        fn search_picker(
            provider: String,
            args: Vec<String>,
            query: String,
        ) -> Result<Vec<PickerItem>> {
            REGISTRY.with_borrow_mut(|editor| editor.search_picker(&provider, &args, &query))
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
