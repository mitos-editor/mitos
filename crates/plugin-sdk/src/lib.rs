//! Register editor commands and event handlers in a Mitos plugin.

mod context;
mod registry;

pub use context::{
    BufferSnapshot, Context, Diagnostic, FilePosition, Location, ProcessOutput, Range, Severity,
};
pub use registry::{Event, Events, Filter, Plugin};

/// An error message returned to Mitos.
pub type Result<T = ()> = std::result::Result<T, String>;

/// Export one initialization function. Use `fn init(editor: &mut mitos_plugin::Plugin)`.
#[macro_export]
macro_rules! export {
    ($init:path) => {
        struct MitosPluginInit;

        impl $crate::__private::Init for MitosPluginInit {
            fn init(editor: &mut $crate::Plugin) {
                $init(editor);
            }
        }

        type MitosPlugin = $crate::__private::Component<MitosPluginInit>;
        $crate::__private::bindings::export!(MitosPlugin with_types_in $crate::__private::bindings);
    };
}

#[doc(hidden)]
pub mod __private {
    use std::{cell::RefCell, marker::PhantomData};

    use crate::{Context, Event, Plugin, Result};

    pub mod bindings {
        wit_bindgen::generate!({
            world: "plugin-with-hooks",
            pub_export_macro: true,
        });
    }

    use bindings::exports::mitos::plugin::{commands, hooks, registration};

    thread_local! {
        static REGISTRY: RefCell<Plugin> = RefCell::new(Plugin::default());
    }

    pub struct Component<T>(PhantomData<T>);

    pub trait Init {
        fn init(editor: &mut Plugin);
    }

    impl<T: Init> registration::Guest for Component<T> {
        fn register() {
            let mut editor = Plugin::default();
            T::init(&mut editor);
            editor.publish();
            REGISTRY.set(editor);
        }
    }

    impl<T: Init> commands::Guest for Component<T> {
        fn run(name: String, args: Vec<String>) -> Result {
            REGISTRY.with_borrow(|editor| editor.run(&name, &Context::new(), &args))
        }
    }

    impl<T: Init> hooks::Guest for Component<T> {
        fn handle(name: String, event: Event) -> Result {
            REGISTRY.with_borrow(|editor| editor.handle(&name, &Context::new(), event))
        }
    }
}
