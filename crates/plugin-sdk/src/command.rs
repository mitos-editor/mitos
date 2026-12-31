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
            prompt: None,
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
    /// Look up a positional argument that may have been omitted.
    pub fn get(&self, name: &str) -> Option<&'a str> {
        let index = self
            .spec
            .required
            .iter()
            .chain(&self.spec.optional)
            .position(|arg| arg.name == name)?;
        self.values.get(index).map(String::as_str)
    }

    /// Read a required or prompted positional argument by name.
    /// A missing value returns a callback error, including the argument's name.
    pub fn require(&self, name: &str) -> Result<&'a str> {
        self.get(name)
            .ok_or_else(|| format!("missing argument '{name}'"))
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

/// A command takes no arguments unless its signature declares them.
pub struct Command {
    pub(crate) spec: api::Command,
}

impl Command {
    /// Offer this command in the native code action menu when it is available.
    pub fn code_action(&mut self, title: &str) -> &mut Self {
        self.spec.action = Some(title.to_owned());
        self
    }

    /// Add a positional argument and ask for it when omitted.
    /// A prompted command can have required arguments before this one, but
    /// cannot take other optional arguments or a variadic tail.
    ///
    /// ```
    /// use mitos_plugin::Plugin;
    /// let mut editor = Plugin::default();
    /// editor.command("greet", "Greet someone", |ctx, args| {
    ///     ctx.ui().message(&format!("Hello {}", args.require("name")?))
    /// }).prompt("name", "Name");
    /// ```
    pub fn prompt(&mut self, argument: impl Into<Arg>, label: &str) -> &mut Self {
        let mut argument = argument.into();
        argument.0.prompt = Some(label.to_owned());
        self.optional(argument)
    }

    /// Ask for confirmation after collecting any missing argument.
    /// A value supplied on the command line still requires confirmation.
    pub fn confirm(&mut self, question: &str) -> &mut Self {
        self.spec.confirm = Some(question.to_owned());
        self
    }

    /// Allow any number of extra positional arguments.
    pub fn variadic(&mut self) -> &mut Self {
        self.spec.variadic = true;
        self
    }

    /// Add another name within the same plugin.
    pub fn alias(&mut self, alias: &str) -> &mut Self {
        self.spec.aliases.push(alias.into());
        self
    }

    /// Require the active document to use this language.
    pub fn language(&mut self, language: &str) -> &mut Self {
        self.spec.language = Some(language.into());
        self
    }

    /// Match a file name glob such as `*_test.go`.
    pub fn filename(&mut self, glob: &str) -> &mut Self {
        self.spec.filename = Some(glob.into());
        self
    }

    /// Make the command available only inside a named syntax node.
    pub fn inside(&mut self, kind: &str) -> &mut Self {
        self.spec.inside = Some(kind.into());
        self
    }

    /// Require at least one nonempty selection.
    pub fn requires_selection(&mut self) -> &mut Self {
        self.spec.selection = true;
        self
    }

    /// Suggest one unbound normal mode key. User and native bindings win.
    pub fn default_key(&mut self, key: &str) -> &mut Self {
        self.spec.key = Some(key.into());
        self
    }

    /// Declare a required positional by name, optionally paired with a native completer.
    pub fn required(&mut self, argument: impl Into<Arg>) -> &mut Self {
        self.spec.required.push(argument.into().0);
        self
    }

    /// Declare an optional positional after the required arguments.
    pub fn optional(&mut self, argument: impl Into<Arg>) -> &mut Self {
        self.spec.optional.push(argument.into().0);
        self
    }

    /// Add a switch or a named option with a value.
    pub fn flag(&mut self, flag: impl Into<Flag>) -> &mut Self {
        self.spec.flags.push(flag.into().0);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CommandContext, Plugin};

    #[test]
    fn prompted_argument_follows_required_arguments() {
        let mut editor = Plugin::default();
        let command = editor
            .command("assign", "Assign an issue", |_, args| {
                assert_eq!(args.require("issue")?, "42");
                assert_eq!(args.require("owner")?, "ada");
                assert_eq!(args.get("unknown"), None);
                Ok(())
            })
            .required("issue")
            .prompt("owner", "Assign to")
            .confirm("Assign issue?");
        assert_eq!(command.spec.confirm.as_deref(), Some("Assign issue?"));
        assert_eq!(
            command.spec.optional[0].prompt.as_deref(),
            Some("Assign to")
        );
        assert_eq!(command.spec.optional.len(), 1);
        let ctx = CommandContext(CommandOptions {
            flags: vec![],
            count: None,
            register: None,
        });
        editor
            .run("assign", &ctx, &["42".into(), "ada".into()])
            .unwrap();
        assert_eq!(
            editor.run("assign", &ctx, &["42".into()]),
            Err("missing argument 'owner'".into())
        );
    }
}
