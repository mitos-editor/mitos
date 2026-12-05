use std::{
    cell::Cell,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{ensure, Context as _, Result};
use mlua::{
    chunk::ChunkMode, Function, HookTriggers, Lua, LuaOptions, StdLib, Table, Value, VmState,
};

use crate::{read_text, CommandInput, CommandOutput, MAX_SELECTIONS, MAX_TEXT_BYTES};

const MAX_SOURCE_BYTES: u64 = 256 * 1024;
const MEMORY_LIMIT: usize = 8 * 1024 * 1024;
const MAX_STATUS_BYTES: usize = 4 * 1024;
const MAX_ARGUMENTS: usize = 256;
const HOOK_INTERVAL: u32 = 1_000;
const MAX_HOOK_CALLS: u32 = 1_000;
const TIME_LIMIT: Duration = Duration::from_millis(50);

pub(super) struct Runtime {
    handlers: Table,
    lua: Lua,
}

impl Runtime {
    pub fn load(path: &Path) -> Result<Self> {
        let load = || -> Result<Self> {
            ensure!(path.metadata()?.is_file(), "expected a regular file");
            let source = read_text(path, MAX_SOURCE_BYTES)?;
            Ok(Self::new(&source, &format!("@{}", path.display()))?)
        };
        load().with_context(|| format!("loading {}", path.display()))
    }

    fn new(source: &str, name: &str) -> mlua::Result<Self> {
        let lua = Lua::new_with(
            StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8,
            LuaOptions::default(),
        )?;
        lua.set_memory_limit(MEMORY_LIMIT)?;
        let env = lua.create_table()?;
        let globals = lua.globals();
        // Keep the command environment independent of Lua's ambient globals. In particular,
        // leave out guest-created finalizers, coroutines, and ways to catch the limit error.
        for name in [
            "assert", "error", "ipairs", "next", "pairs", "rawequal", "rawget", "rawlen", "rawset",
            "select", "tonumber", "tostring", "type", "math", "string", "table", "utf8",
            "_VERSION",
        ] {
            env.raw_set(name, globals.raw_get::<Value>(name)?)?;
        }
        let handlers = run(&lua, || {
            lua.load(source)
                .set_environment(env)
                .set_name(name)
                .set_mode(ChunkMode::Text)
                .call(())
        })?;
        Ok(Self { handlers, lua })
    }

    pub fn invoke(&self, name: &str, input: CommandInput<'_>) -> Result<CommandOutput> {
        ensure!(
            input.args.len() <= MAX_ARGUMENTS
                && input.args.iter().map(|arg| arg.len()).sum::<usize>() <= MAX_TEXT_BYTES,
            "too many plugin arguments or argument bytes"
        );
        if let Some(selections) = input.selections {
            ensure!(
                selections.len() <= MAX_SELECTIONS
                    && selections.iter().map(String::len).sum::<usize>() <= MAX_TEXT_BYTES,
                "too much selected text for a plugin command"
            );
        }
        Ok(self.call(name, input)?)
    }

    fn call(&self, name: &str, input: CommandInput<'_>) -> mlua::Result<CommandOutput> {
        let handler = self
            .handlers
            .raw_get::<Option<Function>>(name)?
            .ok_or_else(|| runtime_error(format!("init.lua has no handler for '{name}'")))?;
        let context = self.lua.create_table()?;
        context.raw_set(
            "args",
            self.lua
                .create_sequence_from(input.args.iter().map(|arg| arg.as_ref()))?,
        )?;
        if let Some(selections) = input.selections {
            context.raw_set(
                "selections",
                self.lua
                    .create_sequence_from(selections.iter().map(String::as_str))?,
            )?;
        }

        let result = run(&self.lua, || handler.call::<Option<Table>>(context))?;
        let mut output = CommandOutput::default();
        if let Some(result) = result {
            for entry in result.pairs::<String, Value>() {
                let (key, value) = entry?;
                match (key.as_str(), value) {
                    ("status", value) => output.status = Some(text(value, MAX_STATUS_BYTES)?),
                    ("replace_selections", Value::Table(values)) => {
                        let count = input.selections.map(<[_]>::len).ok_or_else(|| {
                            runtime_error("replace_selections requires selections = true")
                        })?;
                        output.replace_selections = Some(replacements(values, count)?);
                    }
                    _ => {
                        return Err(runtime_error(format!(
                            "invalid command result field '{key}'"
                        )))
                    }
                }
            }
        }
        Ok(output)
    }
}

fn run<T>(lua: &Lua, call: impl FnOnce() -> mlua::Result<T>) -> mlua::Result<T> {
    let deadline = Instant::now() + TIME_LIMIT;
    let calls = Cell::new(0);
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(HOOK_INTERVAL),
        move |_, _| {
            calls.set(calls.get() + 1);
            if calls.get() >= MAX_HOOK_CALLS || Instant::now() >= deadline {
                return Err(runtime_error("plugin exceeded its execution limit"));
            }
            Ok(VmState::Continue)
        },
    )?;
    let result = call();
    lua.remove_hook();
    result
}

fn replacements(values: Table, count: usize) -> mlua::Result<Vec<String>> {
    let invalid = || runtime_error("expected one replacement per nonempty selection");
    for pair in values.pairs::<Value, Value>() {
        match pair?.0 {
            Value::Integer(index) if (1..=count as i64).contains(&index) => (),
            _ => return Err(invalid()),
        }
    }
    let mut bytes_remaining = MAX_TEXT_BYTES;
    let mut replacements = Vec::with_capacity(count);
    for index in 1..=count {
        let value = values.raw_get::<Value>(index)?;
        if value.is_nil() {
            return Err(invalid());
        }
        let value = text(value, bytes_remaining)?;
        bytes_remaining -= value.len();
        replacements.push(value);
    }
    Ok(replacements)
}

fn text(value: Value, limit: usize) -> mlua::Result<String> {
    let Value::String(value) = value else {
        return Err(runtime_error("expected a UTF-8 string"));
    };
    let value = value.to_str()?;
    if value.len() > limit {
        return Err(runtime_error(
            "plugin command result exceeds its byte limit",
        ));
    }
    Ok(value.to_owned())
}

fn runtime_error(message: impl Into<String>) -> mlua::Error {
    mlua::Error::RuntimeError(message.into())
}
