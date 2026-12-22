//! Positional arguments, flags and argument completion.
use crate::__private::bindings::{
    exports::mitos::plugin::callbacks::CommandOptions, mitos::plugin::registry as api,
};
use crate::{CompletionContext, Result};

pub use api::Completion;
pub(crate) type Suggest = Box<dyn FnMut(&CompletionContext, &str) -> Result<Vec<String>>>;
/// An argument completer registered during setup.
pub struct Completer(pub(crate) String);

/// One positional argument with its validation and completion policy.
pub struct Arg(pub(crate) api::Argument);
impl Arg {
    pub fn new(name: &str) -> Self {
        Self(api::Argument {
            name: name.into(),
            integer: false,
            completion: Completion::None,
        })
    }
    pub fn integer(mut self) -> Self {
        self.0.integer = true;
        self
    }
    pub fn choices(mut self, values: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.0.completion = Completion::Choices(values.into_iter().map(Into::into).collect());
        self
    }
    pub fn complete(mut self, provider: &Completer) -> Self {
        self.0.completion = Completion::Custom(provider.0.clone());
        self
    }
    pub fn completion(mut self, source: Completion) -> Self {
        self.0.completion = source;
        self
    }
}
impl From<&str> for Arg {
    fn from(name: &str) -> Self {
        Self::new(name)
    }
}

/// A boolean switch by default. Call .value() to accept --name=value.
pub struct Flag(pub(crate) api::Flag);
impl Flag {
    pub fn new(name: &str) -> Self {
        Self(api::Flag {
            name: name.into(),
            takes_value: false,
        })
    }
    pub fn value(mut self) -> Self {
        self.0.takes_value = true;
        self
    }
}
impl From<&str> for Flag {
    fn from(name: &str) -> Self {
        Self::new(name)
    }
}

/// Checked values for this command invocation.
pub struct Args<'a> {
    spec: &'a api::Command,
    values: &'a [String],
    options: &'a CommandOptions,
}
impl<'a> Args<'a> {
    pub(crate) fn new(
        spec: &'a api::Command,
        values: &'a [String],
        options: &'a CommandOptions,
    ) -> Self {
        Self {
            spec,
            values,
            options,
        }
    }
    pub fn get(&self, name: &str) -> Option<&'a str> {
        let index = self
            .spec
            .required
            .iter()
            .chain(&self.spec.optional)
            .position(|arg| arg.name == name)?;
        self.values.get(index).map(String::as_str)
    }
    pub fn integer(&self, name: &str) -> Result<Option<i64>> {
        self.get(name)
            .map(|s| {
                s.parse()
                    .map_err(|_| format!("expected an integer for '{name}'"))
            })
            .transpose()
    }
    pub fn positionals(&self) -> &'a [String] {
        self.values
    }
    pub fn flag(&self, name: &str) -> bool {
        self.options.flags.iter().any(|(key, _)| key == name)
    }
    pub fn flag_value(&self, name: &str) -> Option<&'a str> {
        self.options
            .flags
            .iter()
            .find(|(key, _)| key == name)?
            .1
            .as_deref()
    }
}
