mod plugin_install;

use anyhow::{Context, Error, Result};
use loader::VERSION_AND_GIT_HASH;
use std::{ffi::OsString, io::IsTerminal};
use term::application::{Application, StartupPlugins};
use term::args::Args;
use term::config::{Config, ConfigLoadError};

fn setup_logging(verbosity: u64) -> Result<()> {
    let level = match verbosity {
        0 => log::LevelFilter::Warn,
        1 => log::LevelFilter::Info,
        2 => log::LevelFilter::Debug,
        _3_or_more => log::LevelFilter::Trace,
    };

    term::logging::init_file(level, &loader::log_file())?;

    Ok(())
}

fn main() -> Result<()> {
    let resume_token = std::env::var_os("OSC7577_TOKEN");
    if resume_token.is_some() {
        // SAFETY: This runs at process entry before the async runtime or editor
        // starts threads. Children must not inherit the terminal's token.
        unsafe { std::env::remove_var("OSC7577_TOKEN") };
    }
    if let Some(result) = term::run_debug_terminal_helper() {
        std::process::exit(result?);
    }
    let exit_code = main_impl(resume_token)?;
    std::process::exit(exit_code);
}

#[tokio::main]
async fn main_impl(resume_token: Option<OsString>) -> Result<i32> {
    // The client has its own arguments and never loads editor configuration.
    let mut argv = std::env::args().skip(1);
    if argv.next().as_deref() == Some("--remote") {
        term::remote::run_client(argv.collect()).await?;
        return Ok(0);
    }
    let args = Args::parse_args().context("could not parse arguments")?;
    let resume_token = resume_token.filter(|_| {
        !args.load_tutor
            && !args.no_restore
            && std::io::stdin().is_terminal()
            && std::io::stdout().is_terminal()
    });

    // Informational flags must work without a home directory or user configuration.
    // Help has a higher priority and should be handled separately.
    if args.display_help {
        print!(
            "\
{} {}
{}
{}

USAGE:
    mitos [FLAGS] [files]...
    ms --remote <name> <operation> [args]...

ARGS:
    <files>...    Set the input file to use, with an optional position file:row[:col]
                 or an inclusive line range file:start-end

FLAGS:
    -h, --help                     Print help information
    --strict                       Bail on error for commands that can fail.
    --tutor                        Load the tutorial
    --health [CATEGORY]            Check for potential errors in editor setup
                                   CATEGORY can be a language or one of 'clipboard', 'languages',
                                   'all-languages' or 'all'. 'languages' is filtered according to
                                   user config, 'all-languages' and 'all' are not. If not specified,
                                   the default is the same as 'all', but with languages filtering.
    --summary                     Show compact health results (requires --health)
    --no-color                    Disable health output styling (requires --health)
    -g, --grammar {{fetch|build}}    Fetch or builds tree-sitter grammars listed in languages.toml.
    -c, --config <file>            Specify a file to use for configuration
    --migrate-config <file> --stdout
                                   Export migrated config to stdout without changing the file
    --package-plugin <dir> <archive>
                                   Package a plugin directory as a .tar.gz release
    --install-plugin <source>      Install or update a plugin from a local archive or
                                   a GitHub release (OWNER/NAME.ms)
    --list-plugins                 List installed plugins and their sources
    --sync-plugins                 Install missing plugins and apply version pins
    --inspect-plugin <name>        Check a plugin and show its commands and hooks
    --update-plugin <name>         Install the pinned or latest GitHub release
    --uninstall-plugin <name>      Remove an installed plugin
    -v                             Increase logging verbosity each use for up to 3 times
    --log <file>                   Specify a file to use for logging
                                   (default file: mitos.log in the cache directory)
    -V, --version                  Print version information
    --vsplit                       Open files side by side
    --hsplit                       Open files one above the other
    -w, --working-dir <path>       Specify an initial working directory
    --resume-session <id>          Restore a terminal resume checkpoint
    --no-restore                   Start without restoring or saving a session
    --listen <name>                Accept local requests from ms --remote
    --share-selection              Allow selection --text on this listener
    --remote --help                Show commands for a running editor
    +[N]                           Open the first file or piped input at line N, or the last line
                                   if N is not specified.
",
            env!("CARGO_PKG_NAME"),
            VERSION_AND_GIT_HASH,
            env!("CARGO_PKG_AUTHORS"),
            env!("CARGO_PKG_DESCRIPTION"),
        );
        std::process::exit(0);
    }

    if args.display_version {
        println!("mitos {}", VERSION_AND_GIT_HASH);
        std::process::exit(0);
    }

    loader::initialize_config_file(args.config_file.clone());
    loader::initialize_log_file(args.log_file.clone());

    if let Some(path) = &args.migrate_config {
        let source = std::fs::read_to_string(path)
            .with_context(|| format!("could not read config {}", path.display()))?;
        let output = loader::config::migration::source(&source)?.unwrap_or(source);
        use std::io::Write;
        if let Err(err) = std::io::stdout().lock().write_all(output.as_bytes())
            && err.kind() != std::io::ErrorKind::BrokenPipe
        {
            return Err(err.into());
        }
        return Ok(0);
    }

    if let Some(operation) = args.plugin_operation {
        tokio::task::spawn_blocking(move || plugin_install::run(operation)).await??;
        return Ok(0);
    }

    if args.health {
        if let Err(err) = term::health::print_health(args.health_arg, args.health_options).await {
            // Piping to for example `head -10` requires special handling:
            // https://stackoverflow.com/a/65760807/7115678
            if err.kind() != std::io::ErrorKind::BrokenPipe {
                return Err(err.into());
            }
        }

        std::process::exit(0);
    }

    if args.fetch_grammars || args.build_grammars {
        let sources = loader::config::grammar_sources(&workspace::ResolvedWorkspace::current());
        if let Some(diagnostic) = sources.skipped {
            eprintln!("{diagnostic}");
        }
        let grammars = loader::grammar::get_grammar_configs(sources.value?)?;
        let runtime = loader::runtime_write_dir();
        if args.fetch_grammars {
            grammar_build::fetch_grammars(grammars, &runtime, args.strict)?;
        } else {
            grammar_build::build_grammars(grammars, &runtime, None, args.strict)?;
        }
        return Ok(0);
    }

    let listener = args
        .listen
        .as_deref()
        .map(term::remote::listen)
        .transpose()?;
    let share_selection = args.share_selection;
    setup_logging(args.verbosity).context("failed to initialize logging")?;

    // NOTE: Set the working directory early so the correct configuration is loaded. Be aware that
    // Application::new() depends on this logic so it must be updated if this changes.
    if let Some(path) = &args.working_directory {
        stdx::env::set_current_working_dir(path)?;
    } else if let Some((path, _)) = args.files.first().filter(|p| p.0.is_dir()) {
        // If the first file is a directory, it will be the working directory unless -w was specified
        stdx::env::set_current_working_dir(path)?;
    } else if let Err(err) = std::env::current_dir() {
        eprintln!("Couldn't determine the current working directory: {err}");
        eprintln!("Check that it still exists, or pass an initial directory with `--working-dir`");
        return Ok(1);
    }

    let workspace = workspace::ResolvedWorkspace::current();
    let config = match Config::load_for(&workspace) {
        Ok(loaded) => loaded,
        Err(ConfigLoadError::Error(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            Config::default()
        }
        Err(ConfigLoadError::Error(err)) => return Err(Error::new(err)),
        Err(ConfigLoadError::BadConfig(err)) => {
            eprintln!("Bad config: {}", err);
            eprintln!("Press <ENTER> to continue with default config");
            use std::io::Read;
            let _ = std::io::stdin().read(&mut []);
            Config::default()
        }
    };

    let workspace_trust = workspace::trust::WorkspaceTrust::new(
        (&config.editor.workspace_trust).into(),
        loader::workspace_trust_dir(),
    );

    let startup_plugins = StartupPlugins::discover();
    let resources = startup_plugins.language_resources();
    let lang_loader = language::loader::user_lang_loader(
        &loader::config::ConfigSources::new(&workspace, &workspace_trust),
        resources.clone(),
    )
    .unwrap_or_else(|err| {
        eprintln!("{}", err);
        eprintln!("Press <ENTER> to continue with default language config");
        use std::io::Read;
        // This waits for an enter press.
        let _ = std::io::stdin().read(&mut []);
        language::loader::default_lang_loader(resources)
    });

    let resume_config = args
        .config_file
        .is_some()
        .then(|| stdx::path::canonicalize(loader::config_file()));
    // TODO: use the thread local executor to spawn the application task separately from the work pool
    let mut app = Application::new(args, config, lang_loader, workspace_trust, startup_plugins)
        .context("unable to start Mitos")?;
    if let Some(token) = resume_token {
        app.enable_program_resume(token, resume_config.as_deref());
    }
    let mut events = app.event_stream();

    if let Some(listener) = listener {
        let server = term::remote::serve(listener, app.job_sender(), share_selection);
        tokio::select! {
            result = app.run(&mut events) => result,
            () = server => unreachable!("listener runs until the editor exits"),
        }
    } else {
        app.run(&mut events).await
    }
}
