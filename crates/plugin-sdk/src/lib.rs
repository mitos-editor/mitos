//! Register commands, event hooks, and pickers in a setup function exported with [`export!`].
//! Mitos supplies a [`Context`] when it calls a callback.

mod context;
mod picker;
mod registry;

pub use context::{
    BufferMetadata, Context, Diagnostic, FilePosition, Location, OutputMode, ProcessOptions,
    ProcessOutput, Range, Severity,
};
pub use picker::{Picker, PickerAction, PickerDetail, PickerItem, PickerTone};
pub use registry::{Event, Events, Plugin};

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

    use crate::{Context, Event, PickerAction, PickerItem, Plugin, Result};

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

        fn run_command(name: String, args: Vec<String>) -> Result {
            REGISTRY.with_borrow_mut(|editor| editor.run(&name, &Context::new(), &args))
        }

        fn handle_event(name: String, event: Event) -> Result {
            REGISTRY.with_borrow_mut(|editor| editor.handle(&name, &Context::new(), event))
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
