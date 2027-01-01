//! Source installation and repository-maintenance commands for Mitos contributors.
//!
//! Run commands from the workspace root with `cargo xtask <command>`. Tasks in
//! this crate may rewrite checked-in runtime or documentation artifacts; they
//! are development tooling and are not linked into the editor executable.

#[cfg(feature = "editor")]
mod config_schema;
#[cfg(feature = "editor")]
mod docgen;
mod grammar_sources;
mod grammar_updates;
mod highlight;
mod indent;
mod install;
mod path;
#[cfg(feature = "editor")]
mod plugin_pack;
#[cfg(feature = "editor")]
mod plugin_reference;
mod scopes;
mod ts_query_config;

use std::{env, error::Error, time::Duration};

type DynError = Box<dyn Error>;

// Corpus checks include cold query compilation in the parse budget.
const CORPUS_PARSE_TIMEOUT: Duration = Duration::from_secs(10);

/// Validate every requested name before running a check. Keep corpus order and
/// all files for a language, even when the caller names it more than once.
fn select_targets<T>(
    requested: impl IntoIterator<Item = String>,
    entries: impl IntoIterator<Item = T>,
    name: impl Fn(&T) -> &str,
) -> Result<Vec<T>, DynError> {
    let names: std::collections::BTreeSet<_> = requested.into_iter().collect();
    let entries = entries.into_iter();
    if names.is_empty() {
        return Ok(entries.collect());
    }
    let selected: Vec<_> = entries
        .filter(|entry| names.contains(name(entry)))
        .collect();
    for target in &names {
        if !selected.iter().any(|entry| name(entry) == target) {
            return Err(format!("Unknown check target '{target}'").into());
        }
    }
    Ok(selected)
}

pub mod tasks {
    use crate::DynError;

    #[cfg(feature = "editor")]
    pub fn docgen() -> Result<(), DynError> {
        use crate::docgen::*;
        write("theme-scopes.md", &crate::scopes::generate()?);
        write(TYPABLE_COMMANDS_MD_OUTPUT, &typable_commands());
        write(STATIC_COMMANDS_MD_OUTPUT, &static_commands());
        write(LANG_SUPPORT_MD_OUTPUT, &lang_features());
        for (filename, contents) in keymaps() {
            write(&filename, &contents);
        }
        write("keymap-components.md", &component_keymaps()?);
        write("plugin-api.md", &crate::plugin_reference::generate()?);
        Ok(())
    }

    pub fn querycheck(languages: impl Iterator<Item = String>) -> Result<(), DynError> {
        let loader = language::loader::default_lang_loader(loader::syntax::Resources::new(vec![
            crate::path::runtime(),
        ]));
        for (language, _) in crate::select_targets(languages, loader.languages(), |(_, d)| {
            &d.config().language_id
        })? {
            loader.validate_queries(language)?;
        }

        println!("Query check succeeded");

        Ok(())
    }

    pub fn themecheck(themes: impl Iterator<Item = String>) -> Result<(), DynError> {
        use theme::Loader;

        let loader = Loader::new(loader::theme::Resources::new(vec![crate::path::runtime()]));
        let theme_names = loader.resources().names();
        let mut errors_present = false;

        for name in crate::select_targets(themes, theme_names, String::as_str)? {
            let (_, warnings) = loader.load_with_warnings(&name)?;

            if !warnings.is_empty() {
                errors_present = true;
                println!("Theme '{name}' loaded with errors:");
                for warning in warnings {
                    println!("\t* {}", warning);
                }
            }
        }

        match errors_present {
            true => Err("Errors found when loading bundled themes".into()),
            false => {
                println!("Theme check successful!");
                Ok(())
            }
        }
    }

    pub fn print_help() {
        println!(
            "
Usage: Run with `cargo xtask <task>`, eg. `cargo xtask docgen`.

    Tasks:
        install [--root <path>] [--profile <profile>]
                                   Build and copy ms and its runtime into <root>/bin.
                                   Defaults to the Cargo home and the release profile.
        docgen                     Generate files to be included in the mdbook output.
        plugin-pack <core> <out>   Package a WIT-enabled core module as a WASM component.
        config-schema <directory>  Generate JSON schemas for the TOML configuration files.
        generate-ts-query-config [--check]
                                   Generate .tsqueryrc.json or check that it is up to date.
        query-check [languages]    Check that tree-sitter queries are valid for the given
                                   languages, or all languages if none are specified.
        indent-check [languages]   Check indentation for the corpus files in tests/indent/
                                   (named <language-id>.<ext>) against the configured grammars,
                                   for the given languages, or all corpus files if none are specified.
        highlight-check [languages]
                                   Check highlight queries against the real highlighter using the
                                   nvim-treesitter-style tests under tests/query/highlights/
                                   <language-id>/<name>.<ext> (caret comment lines like
                                   `// ^^^ @capture` assert the winning capture at the column
                                   above), for the given languages, or all if none are specified.
                                   `highlight-check --dump <language> <file>` instead prints the
                                   winning capture per span for an arbitrary input file.
        scope-check               Check public query and theme vocabulary and generated inventory.
        theme-check [themes]       Check that the theme files in runtime/themes/ are valid for the
                                   given themes, or all themes if none are specified.
        update-nix-grammar-sources [--jobs <count>]
                                   Update nix/grammar-sources.json from the Git revisions configured in
                                   languages.toml, prefetching changed archives with Nix.
        update-grammars [--dry-run] [--jobs <count>] [grammars]
                                   Pin grammars to upstream HEAD when the configured subpath contains
                                   a committed parser. Preserve queries for review through grammar CI.
"
        );
    }
}

/// Shared --jobs value rules; commands retain their own defaults and argument layout.
fn parse_job_count(value: Option<String>) -> Result<std::num::NonZeroUsize, DynError> {
    let jobs: usize = value
        .ok_or("--jobs requires a count")?
        .parse()
        .map_err(|_| "--jobs must be a positive integer")?;
    std::num::NonZeroUsize::new(jobs).ok_or_else(|| "--jobs must be at least 1".into())
}

fn main() -> Result<(), DynError> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        None => tasks::print_help(),
        Some("install") => install::install(args)?,
        #[cfg(feature = "editor")]
        Some("docgen") => tasks::docgen()?,
        #[cfg(feature = "editor")]
        Some("plugin-pack") => plugin_pack::pack(args)?,
        #[cfg(feature = "editor")]
        Some("config-schema") => {
            let output = args
                .next()
                .ok_or("Usage: cargo xtask config-schema <directory>")?;
            if args.next().is_some() {
                return Err("Usage: cargo xtask config-schema <directory>".into());
            }
            config_schema::generate(std::path::Path::new(&output))?;
        }
        Some("generate-ts-query-config") => ts_query_config::run(args)?,
        Some("query-check") => tasks::querycheck(args)?,
        Some("indent-check") => indent::check(args)?,
        Some("highlight-check") => highlight::check(args)?,
        Some("scope-check") => scopes::check()?,
        Some("theme-check") => tasks::themecheck(args)?,
        Some("update-nix-grammar-sources") => grammar_sources::update(args)?,
        Some("update-grammars") => grammar_updates::update(args)?,
        #[cfg(not(feature = "editor"))]
        Some(command @ ("docgen" | "plugin-pack" | "config-schema")) => {
            return Err(format!("Run `cargo xtask {command}` with the default features").into());
        }
        Some(invalid) => return Err(format!("Invalid task name: {invalid}").into()),
    }
    Ok(())
}

#[cfg(test)]
mod requested_targets {
    const UNKNOWN: &str = "no-such-review-fixture";

    #[test]
    fn keeps_fixture_order_and_checks_each_file_once() {
        let files = ["rust", "go", "rust", "c"];
        let select = |names: &[&str]| {
            super::select_targets(names.iter().map(|name| name.to_string()), files, |name| {
                *name
            })
            .unwrap()
        };
        assert_eq!(select(&[]), files);
        assert_eq!(select(&["go", "rust", "go"]), ["rust", "go", "rust"]);
    }

    #[test]
    fn query_check_rejects_an_unknown_language() {
        let result = super::tasks::querycheck(std::iter::once(UNKNOWN.to_string()));
        assert!(result.unwrap_err().to_string().contains(UNKNOWN));
    }

    #[test]
    fn theme_check_rejects_a_typo_alongside_a_valid_theme() {
        let result =
            super::tasks::themecheck(["acme".to_string(), UNKNOWN.to_string()].into_iter());
        assert!(result.unwrap_err().to_string().contains(UNKNOWN));
    }

    #[test]
    fn highlight_check_rejects_an_unknown_corpus() {
        let result = super::highlight::check(std::iter::once(UNKNOWN.to_string()));
        assert!(result.unwrap_err().to_string().contains(UNKNOWN));
    }
}
