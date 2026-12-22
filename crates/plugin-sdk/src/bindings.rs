use std::{cell::RefCell, marker::PhantomData};

use crate::{CommandContext, Page, PickerAction, Plugin, Result};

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

impl<T: Setup> callbacks::Guest for Component<T> {
    fn setup() {
        let mut editor = Plugin::default();
        T::setup(&mut editor);
        editor.publish();
        REGISTRY.set(editor);
    }

    fn run_command(name: String, args: Vec<String>, options: callbacks::CommandOptions) -> Result {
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
