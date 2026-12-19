use std::fmt::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::str::FromStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use anstream::{ColorChoice, StripStream, eprintln};
use anyhow::{Context, Result};
use clap::{CommandFactory, Parser};
use clap_complete::CompleteEnv;
use owo_colors::OwoColorize;
use tracing::debug;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::Directive;
use tracing_subscriber::fmt::format::FmtSpan;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

use crate::cleanup::cleanup;
use crate::cli::{
    CacheCommand, CacheNamespace, Cli, Command, ExitStatus, GlobalArgs, HookTarget, UtilCommand,
    UtilNamespace,
};
#[cfg(feature = "self-update")]
use crate::cli::{SelfCommand, SelfNamespace, SelfUpdateArgs};
use crate::fs::CWD;
use crate::printer::Printer;
use crate::settings::FilesystemOptions;
use crate::store::Store;
use crate::terminal::USE_COLOR;

mod archive;
mod checksum;
mod cleanup;
mod cli;
mod concurrency;
mod config;
mod fs;
mod git;
mod hook;
mod hook_entry;
mod hooks;
mod http;
mod install_source;
mod languages;
mod libc;
mod printer;
mod process;
#[cfg(all(unix, feature = "profiler"))]
mod profiler;
#[cfg(unix)]
mod pty;
#[cfg(unix)]
mod resource_limit;
#[cfg(feature = "schemars")]
mod schema;
mod settings;
mod store;
mod terminal;
mod version;
mod warnings;
mod workspace;
mod yaml;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    /// Suppress all tracing output by default (overridable by `RUST_LOG`).
    #[default]
    Default,
    /// Show verbose messages.
    Verbose,
    /// Show debug messages by default (overridable by `RUST_LOG`).
    Debug,
    /// Show trace messages by default (overridable by `RUST_LOG`).
    Trace,
    /// Show trace messages for all crates by default (overridable by `RUST_LOG`).
    TraceAll,
}

fn setup_logging(level: Level, log_file: Option<PathBuf>) -> Result<()> {
    let directive = match level {
        Level::Default | Level::Verbose => LevelFilter::OFF.into(),
        Level::Debug => Directive::from_str("prek=debug")?,
        Level::Trace => Directive::from_str("prek=trace")?,
        Level::TraceAll => Directive::from_str("trace")?,
    };

    let stderr_filter = EnvFilter::builder()
        .with_default_directive(directive)
        .from_env()
        .context("Invalid RUST_LOG directive")?;
    let stderr_format = tracing_subscriber::fmt::format()
        .with_target(false)
        .with_ansi(*USE_COLOR);
    let stderr_layer = tracing_subscriber::fmt::layer()
        .with_span_events(FmtSpan::CLOSE)
        .event_format(stderr_format)
        .with_writer(anstream::stderr)
        .with_ansi_sanitization(false)
        .with_filter(stderr_filter);

    let registry = tracing_subscriber::registry().with(stderr_layer);

    if let Some(log_file_path) = log_file {
        let log_file = fs_err::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(log_file_path)
            .context("Failed to open log file")?;
        let log_file = Mutex::new(StripStream::new(log_file.into_file()));

        let file_format = tracing_subscriber::fmt::format()
            .with_target(false)
            .with_ansi(false);
        let file_layer = tracing_subscriber::fmt::layer()
            .with_span_events(FmtSpan::CLOSE)
            .event_format(file_format)
            .with_writer(log_file)
            .with_filter(EnvFilter::new("prek=trace"));

        registry.with(file_layer).init();
    } else {
        registry.init();
    }

    Ok(())
}

fn initialize_command(globals: &GlobalArgs, default_log: Option<PathBuf>) -> Result<Printer> {
    let log_file = if globals.no_log_file {
        None
    } else {
        globals.log_file.clone().or(default_log)
    };
    setup_logging(
        match globals.verbose {
            0 => Level::Default,
            1 => Level::Verbose,
            2 => Level::Debug,
            3 => Level::Trace,
            _ => Level::TraceAll,
        },
        log_file,
    )?;

    let printer = if globals.quiet == 1 {
        Printer::Quiet
    } else if globals.quiet > 1 {
        Printer::Silent
    } else if globals.verbose > 1 {
        Printer::Verbose
    } else if globals.no_progress {
        Printer::NoProgress
    } else {
        Printer::Default
    };

    if globals.quiet > 0 {
        warnings::disable();
    } else {
        warnings::enable();
    }

    debug!("prek: {}", version::version());

    #[cfg(unix)]
    match resource_limit::adjust_open_file_limit() {
        Ok(_) | Err(resource_limit::OpenFileLimitError::AlreadySufficient { .. }) => {}
        Err(err) => {
            tracing::warn!("Failed to adjust open file limit: {err}");
        }
    }

    // Initialize before `--cd` so a synthetic work tree captures the directory where
    // git launched the hook. Keep it in prek's own lazy state instead of the
    // process environment, otherwise user hooks and their nested git commands
    // would inherit a `GIT_WORK_TREE` that git itself did not expose.
    // See: https://www.spinics.net/lists/git/msg374197.html
    //      https://github.com/pre-commit/pre-commit/issues/2295
    git::init_git_work_tree()?;

    if let Some(dir) = globals.cd.as_ref() {
        debug!("Changing current directory to: `{}`", dir.display());
        std::env::set_current_dir(dir)?;
    }

    debug!("Args: {:?}", std::env::args().collect::<Vec<_>>());

    Ok(printer)
}

async fn run(cli: Cli) -> Result<ExitStatus> {
    // Shell startup must not initialize the cache or overwrite the log from the last run.
    if let Some(Command::Util(UtilNamespace {
        command: UtilCommand::GenerateShellCompletion(args),
    })) = &cli.command
    {
        return cli::generate_shell_completion(args.shell);
    }

    terminal::enable_ansi_colors();

    // JSON output promises no ANSI styling. The color choice must be fixed before logging and
    // command setup write anything, so `--color=always` cannot style their diagnostics.
    let json_output = match &cli.command {
        None => cli.run_args.options.output_format,
        Some(Command::Run(args)) => args.options.output_format,
        Some(Command::TryRepo(args)) => args.run_args.output_format,
        Some(_) => cli::RunOutputFormat::Text,
    } == cli::RunOutputFormat::Json;
    if json_output {
        ColorChoice::Never.write_global();
    } else {
        ColorChoice::write_global(cli.globals.color.into());
    }

    let command = cli
        .command
        .unwrap_or_else(|| Command::Run(Box::new(cli.run_args)));
    match &command {
        Command::Cache(CacheNamespace {
            command: CacheCommand::ConfigHash(args),
        }) => {
            // The action forwards run flags, but its cache probe must always emit
            // the hash and must never truncate the log intended for the run.
            let mut globals = cli.globals;
            globals.no_log_file = true;
            globals.quiet = 1;
            let store = Store::open()?;
            let base = std::env::current_dir()?;
            let printer = initialize_command(&globals, None)?;
            return cli::cache_config_hash(&store, &base, globals.config, &args.options, printer);
        }
        Command::Clean
        | Command::Cache(CacheNamespace {
            command: CacheCommand::Clean,
        }) => {
            let store = Store::try_open_exclusive()?;
            let printer = initialize_command(&cli.globals, None)?;
            return cli::cache_clean(&store, printer);
        }
        Command::GC(args)
        | Command::Cache(CacheNamespace {
            command: CacheCommand::GC(args),
        }) => {
            let shared;
            let mode = if args.dry_run {
                shared = Store::try_open()?;
                cli::GcMode::DryRun(shared.try_write_lock()?)
            } else {
                cli::GcMode::Remove(Store::try_open_exclusive()?)
            };
            let printer = initialize_command(&cli.globals, Some(mode.store().log_file()))?;
            return cli::cache_gc(mode, cli.globals.verbose > 0, printer).await;
        }
        _ => {}
    }

    let store = Store::open()?.init()?;
    let printer = initialize_command(&cli.globals, Some(store.log_file()))?;
    match command {
        Command::Init(args) => {
            if cli.globals.config.is_some() {
                anyhow::bail!(
                    "`--config` cannot be used with `prek init`; pass the target directory instead"
                );
            }
            cli::init(&store, args.path, args.format, args.no_install, printer).await
        }
        Command::Install(args) => {
            cli::install(
                &store,
                &CWD,
                cli.globals.config,
                args,
                cli.globals.refresh,
                printer,
            )
            .await
        }
        Command::PrepareHooks(args) => {
            cli::prepare_hooks(
                &store,
                cli.globals.config,
                args,
                cli.globals.refresh,
                printer,
            )
            .await
        }
        Command::Uninstall(args) => {
            cli::uninstall(
                cli.globals.config,
                args.hook_types,
                args.all,
                printer,
                HookTarget::from_args(args.scope, args.git_dir.as_deref())?,
            )
            .await
        }
        Command::Run(args) => {
            cli::run(
                &store,
                cli.globals.config,
                *args,
                cli::RunOrigin::Command,
                cli.globals.refresh,
                cli.globals.verbose > 0,
                printer,
            )
            .await
        }
        Command::Exec(args) => {
            cli::exec(
                &store,
                cli.globals.config,
                args.selector,
                args.command,
                cli.globals.refresh,
                printer,
            )
            .await
        }
        Command::List(args) => {
            cli::list(
                &store,
                cli.globals.config,
                args.includes,
                args.skips,
                args.groups,
                args.required_groups,
                args.no_groups,
                args.hook_stage,
                args.language,
                args.output_format,
                cli.globals.refresh,
                cli.globals.verbose > 0,
                printer,
            )
            .await
        }
        Command::HookImpl(args) => {
            cli::hook_impl(
                &store,
                cli.globals.config,
                args.includes,
                args.skips,
                args.hook_type,
                args.hook_dir,
                args.from_global,
                args.skip_on_missing_config,
                args.script_version,
                args.args,
                printer,
            )
            .await
        }
        Command::Cache(CacheNamespace {
            command: CacheCommand::Dir,
        }) => {
            writeln!(
                printer.stdout_important(),
                "{}",
                store.path().display().cyan()
            )?;
            Ok(ExitStatus::Success)
        }
        Command::Cache(CacheNamespace {
            command: CacheCommand::Size(args),
        }) => {
            let output_format = if args.human {
                cli::CacheSizeOutputFormat::Human
            } else {
                args.output_format
            };
            cli::cache_size(&store, output_format, printer)
        }
        Command::Clean
        | Command::GC(_)
        | Command::Cache(CacheNamespace {
            command: CacheCommand::Clean | CacheCommand::GC(_) | CacheCommand::ConfigHash(_),
        }) => unreachable!("these cache commands are dispatched before initializing the store"),
        Command::ValidateConfig(args) => {
            cli::validate_configs(&store, args.configs, args.full, printer).await
        }
        Command::ValidateManifest(args) => cli::validate_manifest(args.manifests, printer).await,
        Command::SampleConfig(args) => cli::sample_config(args.file.into(), args.format, printer),
        Command::Update(args) => {
            let filesystem = FilesystemOptions::user()?;
            cli::update(
                &store,
                cli.globals.config,
                args.repo,
                args.exclude_repo,
                args.include_tag,
                args.exclude_tag,
                args.repo_include_tag,
                args.repo_exclude_tag,
                cli.globals.verbose > 0,
                args.bleeding_edge,
                args.freeze,
                args.jobs,
                args.dry_run || args.check,
                args.exit_code || args.check,
                args.cooldown_days,
                filesystem,
                printer,
            )
            .await
        }
        Command::TryRepo(args) => {
            cli::try_repo(
                &store,
                cli.globals.config,
                args.repo,
                args.rev,
                args.run_args,
                args.stage,
                cli.globals.refresh,
                cli.globals.verbose > 0,
                printer,
            )
            .await
        }
        Command::Util(UtilNamespace { command }) => match command {
            UtilCommand::Identify(args) => cli::identify(&args.paths, args.output_format, printer),
            UtilCommand::ListBuiltins(args) => cli::list_builtins(args.output_format, printer),
            UtilCommand::InitTemplateDir(args) => {
                cli::init_template_dir(
                    &store,
                    cli.globals.config,
                    args,
                    cli.globals.refresh,
                    printer,
                )
                .await
            }
            UtilCommand::YamlToToml(args) => {
                cli::yaml_to_toml(args.input, args.output, args.force, printer)
            }
            UtilCommand::GenerateShellCompletion(_) => {
                unreachable!("handled before store initialization")
            }
        },
        #[cfg(feature = "self-update")]
        Command::Self_(SelfNamespace {
            command:
                SelfCommand::Update(SelfUpdateArgs {
                    target_version,
                    token,
                }),
        }) => cli::self_update(target_version, token, printer).await,
        #[cfg(not(feature = "self-update"))]
        Command::Self_(_) => {
            use crate::install_source::InstallSource;

            let msg = InstallSource::detect()
                .map(|s| {
                    format!(
                        "prek was installed via {} and cannot self-update. To update, run `{}`",
                        s.description(),
                        s.update_instructions()
                    )
                })
                .unwrap_or_else(|| {
                    "prek was installed via an external package manager and cannot self-update. \
                     Please use your package manager to update prek."
                        .into()
                });

            anyhow::bail!("{msg}");
        }
        Command::InitTemplateDir(args) => {
            cli::init_template_dir(
                &store,
                cli.globals.config,
                args,
                cli.globals.refresh,
                printer,
            )
            .await
        }
    }
}

fn exit_interrupted() -> ! {
    static EXIT_LOCK: Mutex<()> = Mutex::new(());

    // Hold the lock through process::exit so concurrent exits on macOS cannot
    // terminate another thread's exit handlers while they flush coverage data.
    let _exit = EXIT_LOCK.lock().unwrap();
    cleanup();

    #[expect(
        clippy::exit,
        clippy::cast_possible_wrap,
        reason = "Preserve the Windows NTSTATUS value when exiting after Ctrl-C"
    )]
    std::process::exit(if cfg!(windows) {
        0xC000_013A_u32 as i32
    } else {
        130
    });
}

fn main() -> ExitCode {
    static INTERRUPTED: AtomicBool = AtomicBool::new(false);

    CompleteEnv::with_factory(Cli::command)
        .completer("prek")
        .complete();

    ctrlc::set_handler(move || {
        INTERRUPTED.store(true, Ordering::Relaxed);
        exit_interrupted();
    })
    .expect("Error setting Ctrl-C handler");

    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => err.exit(),
    };

    #[cfg(all(unix, feature = "profiler"))]
    let _profiler_guard = profiler::start_profiling();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Failed to create tokio runtime");
    let result = runtime.block_on(Box::pin(run(cli)));
    runtime.shutdown_background();

    // Report the profiler if the feature is enabled
    #[cfg(all(unix, feature = "profiler"))]
    profiler::finish_profiling(_profiler_guard);

    // Normal completion must not hide an interrupt while the handler waits for restoration.
    if INTERRUPTED.load(Ordering::Relaxed) {
        exit_interrupted();
    }

    match result {
        Ok(code) => code.into(),
        Err(err) => {
            eprintln!("{}", printer::display_error(&err));
            ExitStatus::Error.into()
        }
    }
}
