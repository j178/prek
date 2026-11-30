use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::builder::styling::{AnsiColor, Effects};
use clap::builder::{ArgPredicate, PathBufValueParser, Styles, TypedValueParser};
use clap::{ArgAction, Args, Parser, Subcommand, ValueHint};
use clap_complete::engine::ArgValueCompleter;
use globset::Glob;
use prek_consts::env_vars::EnvVars;
use serde::{Deserialize, Serialize};

use crate::config::{HideStatus, HookType, Language, Stage};
use crate::fs::expand_tilde;

mod cache_clean;
mod cache_config_hash;
mod cache_gc;
mod cache_size;
mod completion;
mod exec;
mod hook_impl;
mod identify;
mod init;
mod install;
mod list;
mod list_builtins;
pub mod reporter;
pub mod run;
mod sample_config;
#[cfg(feature = "self-update")]
mod self_update;
mod try_repo;
mod update;
mod validate;
mod yaml_to_toml;

pub(crate) use cache_clean::cache_clean;
pub(crate) use cache_config_hash::cache_config_hash;
pub(crate) use cache_gc::{GcMode, cache_gc};
pub(crate) use cache_size::cache_size;
pub(crate) use completion::generate_shell_completion;
use completion::selector_completer;
pub(crate) use exec::exec;
pub(crate) use hook_impl::hook_impl;
pub(crate) use identify::identify;
pub(crate) use init::init;
pub(crate) use install::{
    HookCommand, HookTarget, init_template_dir, install, prepare_hooks, uninstall,
};
pub(crate) use list::list;
pub(crate) use list_builtins::list_builtins;
pub(crate) use run::{RunOrigin, run};
pub(crate) use sample_config::sample_config;
#[cfg(feature = "self-update")]
pub(crate) use self_update::self_update;
pub(crate) use try_repo::try_repo;
pub(crate) use update::update;
pub(crate) use validate::{validate_configs, validate_manifest};
pub(crate) use yaml_to_toml::yaml_to_toml;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum ExitStatus {
    /// The command succeeded.
    Success,

    /// The command failed due to an error in the user input.
    Failure,

    /// The command failed with an unexpected error.
    Error,

    /// The command's exit status is propagated from an external command.
    External(u8),
}

impl From<ExitStatus> for ExitCode {
    fn from(status: ExitStatus) -> Self {
        match status {
            ExitStatus::Success => Self::from(0),
            ExitStatus::Failure => Self::from(1),
            ExitStatus::Error => Self::from(2),
            ExitStatus::External(code) => Self::from(code),
        }
    }
}

impl From<u8> for ExitStatus {
    fn from(code: u8) -> Self {
        match code {
            0 => Self::Success,
            other => Self::External(other),
        }
    }
}

#[derive(Debug, Copy, Clone, clap::ValueEnum)]
pub enum ColorChoice {
    /// Enables colored output only when the output is going to a terminal or TTY with support.
    Auto,

    /// Enables colored output regardless of the detected environment.
    Always,

    /// Disables colored output.
    Never,
}

impl From<ColorChoice> for anstream::ColorChoice {
    fn from(value: ColorChoice) -> Self {
        match value {
            ColorChoice::Auto => Self::Auto,
            ColorChoice::Always => Self::Always,
            ColorChoice::Never => Self::Never,
        }
    }
}

/// Given a boolean flag pair (like `--fail-fast` and `--no-fail-fast`), resolve the value of the flag.
pub(crate) fn flag(yes: bool, no: bool) -> Option<bool> {
    match (yes, no) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        (false, false) => None,
        (true, true) => unreachable!("clap should prevent both flags from being set"),
    }
}

const STYLES: Styles = Styles::styled()
    .header(AnsiColor::Green.on_default().effects(Effects::BOLD))
    .usage(AnsiColor::Green.on_default().effects(Effects::BOLD))
    .literal(AnsiColor::Cyan.on_default().effects(Effects::BOLD))
    .placeholder(AnsiColor::Cyan.on_default());

#[derive(Parser)]
#[command(
    name = "prek",
    long_version = crate::version::version(),
    about = "A fast Git hook manager written in Rust, designed as a drop-in alternative to pre-commit, reimagined."
)]
#[command(
    propagate_version = true,
    disable_help_flag = true,
    disable_help_subcommand = true,
    disable_version_flag = true
)]
#[command(styles=STYLES)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Option<Command>,

    // run as the default subcommand
    #[command(flatten)]
    pub(crate) run_args: RunArgs,

    #[command(flatten)]
    pub(crate) globals: GlobalArgs,
}

#[derive(Debug, Args)]
#[command(next_help_heading = "Global options", next_display_order = 1000)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct GlobalArgs {
    /// Path to alternate config file.
    #[arg(
        global = true,
        short,
        long,
        value_parser = PathBufValueParser::new().map(expand_tilde),
    )]
    pub(crate) config: Option<PathBuf>,

    /// Change to directory before running.
    #[arg(
        global = true,
        short = 'C',
        long,
        value_name = "DIR",
        value_hint = ValueHint::DirPath,
        value_parser = PathBufValueParser::new().map(expand_tilde),
    )]
    pub(crate) cd: Option<PathBuf>,

    /// Whether to use color in output.
    #[arg(
        global = true,
        long,
        value_enum,
        env = EnvVars::PREK_COLOR.name(),
        default_value_t = ColorChoice::Auto,
    )]
    pub(crate) color: ColorChoice,

    /// Refresh all cached data.
    #[arg(global = true, long)]
    pub(crate) refresh: bool,

    /// Display the concise help for this command.
    #[arg(global = true, short, long, action = ArgAction::HelpShort)]
    help: (),

    /// Hide all progress outputs.
    ///
    /// For example, spinners or progress bars.
    #[arg(global = true, long)]
    pub no_progress: bool,

    /// Use quiet output.
    ///
    /// Repeating this option, e.g., `-qq`, will enable a silent mode in which
    /// prek will write no output to stdout.
    #[arg(global = true, short, long, env = EnvVars::PREK_QUIET.name(), conflicts_with = "verbose", action = ArgAction::Count)]
    pub quiet: u8,

    /// Use verbose output.
    #[arg(global = true, short, long, action = ArgAction::Count)]
    pub(crate) verbose: u8,

    /// Write trace logs to the specified file.
    /// If not specified, trace logs will be written to `$PREK_HOME/prek.log`.
    #[arg(
        global = true,
        long,
        value_name = "LOG_FILE",
        value_hint = ValueHint::FilePath,
        value_parser = PathBufValueParser::new().map(expand_tilde),
    )]
    pub(crate) log_file: Option<PathBuf>,

    /// Do not write trace logs to a log file.
    #[arg(global = true, long, overrides_with = "log_file", hide = true)]
    pub(crate) no_log_file: bool,

    /// Display the prek version.
    #[arg(global = true, short = 'V', long, action = ArgAction::Version)]
    version: (),
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Create a prek configuration and install Git hooks.
    Init(InitArgs),
    /// Install prek Git hooks.
    ///
    /// Register new hooks in Git config on Git 2.54 or later. Older Git versions
    /// install repository shims in the effective hooks directory. Existing shims are updated in place.
    /// A linked worktree defaults to a private installation, which requires Git 2.54 or later.
    ///
    /// The Git hooks installed by this command are determined by `--hook-type`
    /// or `default_install_hook_types` in the config file, falling back to
    /// `pre-commit` when neither is set.
    ///
    /// A hook's `stages` field does not affect which Git hooks this
    /// command installs.
    Install(InstallArgs),
    /// Prepare environments for configured hooks.
    ///
    /// This command does not install Git hooks. To install the Git hooks
    /// along with the hook environments in one command, use `prek install --prepare-hooks`.
    #[command(alias = "install-hooks")]
    PrepareHooks(HookSelectorArgs),
    /// Run configured hooks.
    Run(Box<RunArgs>),
    /// Run a command in the environment prepared for a configured hook.
    ///
    /// The selector must resolve to exactly one hook. Its environment is prepared
    /// first if necessary, including its toolchain, dependencies, and environment
    /// variables.
    ///
    /// Everything after `--` replaces the hook's configured `entry` and `args`.
    /// This command does not select files, schedule other hooks, or stash changes.
    /// The child process runs in the current working directory after `--cd`,
    /// inherits standard input, output, and error, and returns its exit status.
    ///
    /// The `docker`, `docker_image`, `fail`, `julia`, and `pygrep` languages are
    /// unsupported. Builtin and meta hooks are also unsupported.
    Exec(ExecArgs),
    /// List configured hooks.
    List(ListArgs),
    /// Uninstall prek Git hooks.
    Uninstall(UninstallArgs),
    /// Validate prek configuration files.
    ///
    /// Checks local, builtin, and meta hooks, and remote hooks whose configured
    /// revision is already cached. Use `--full` to check every configured hook.
    /// Validation does not install hook environments or run hooks.
    ValidateConfig(ValidateConfigArgs),
    /// Validate pre-commit hook manifests (`.pre-commit-hooks.yaml`).
    ValidateManifest(ValidateManifestArgs),
    /// Generate a sample prek configuration file.
    #[command(hide = true)]
    SampleConfig(SampleConfigArgs),
    /// Update configured repositories.
    #[command(alias = "autoupdate")]
    Update(UpdateArgs),
    /// Manage the prek cache.
    Cache(CacheNamespace),
    /// Remove unused cached repositories, hook environments, and other data.
    #[command(hide = true)]
    GC(CacheGcArgs),
    /// Remove all prek cached data.
    #[command(hide = true)]
    Clean,
    /// Install Git shims in a directory intended for use with `git config init.templateDir`.
    #[command(name = "init-templatedir", hide = true)]
    InitTemplateDir(InitTemplateDirArgs),
    /// Try hooks from a repository.
    TryRepo(Box<TryRepoArgs>),
    /// Run prek as an installed Git hook.
    #[command(hide = true)]
    HookImpl(HookImplArgs),
    /// Run utility commands.
    Util(UtilNamespace),
    /// Manage the prek installation.
    #[command(name = "self")]
    Self_(SelfNamespace),
}

#[derive(Debug, Args)]
pub(crate) struct InitArgs {
    /// Existing directory to initialize.
    ///
    /// Defaults to the current Git worktree root. Relative paths are resolved
    /// from the current directory after applying `--cd`, and the resolved path
    /// must be inside the current Git worktree.
    #[arg(
        value_name = "PATH",
        value_hint = ValueHint::DirPath,
        value_parser = PathBufValueParser::new().map(expand_tilde),
    )]
    pub(crate) path: Option<PathBuf>,

    /// Select the configuration format to create.
    #[arg(long, value_enum, default_value_t = SampleConfigFormat::Toml)]
    pub(crate) format: SampleConfigFormat,

    /// Do not install Git hooks.
    #[arg(long)]
    pub(crate) no_install: bool,
}

#[derive(Debug, Args)]
pub(crate) struct ExecArgs {
    /// Hook whose execution environment should be used.
    ///
    /// Supports `hook-id` and `project-path:hook-id` selectors and must resolve
    /// to exactly one configured hook.
    #[arg(
        value_name = "HOOK",
        value_hint = ValueHint::Other,
        add = ArgValueCompleter::new(selector_completer)
    )]
    pub(crate) selector: String,

    /// Command and arguments to execute.
    #[arg(
        value_name = "COMMAND",
        required = true,
        num_args = 1..,
        last = true,
        value_hint = ValueHint::CommandWithArguments
    )]
    pub(crate) command: Vec<OsString>,
}

#[derive(Debug, Default, Args)]
pub(crate) struct InstallArgs {
    #[command(flatten)]
    pub(crate) selectors: HookSelectorArgs,

    /// Overwrite existing hook files when installing shims.
    ///
    /// If `core.hooksPath` is configured outside this repository, install the
    /// shims into this repository's default hooks directory.
    #[arg(short = 'f', long, alias = "overwrite")]
    pub(crate) force: bool,

    /// Also prepare environments for all hooks used in the config file.
    #[arg(long, alias = "install-hooks")]
    pub(crate) prepare_hooks: bool,

    /// Which Git hook type(s) to install.
    ///
    /// Selects the Git events to install.
    /// Can be specified multiple times.
    ///
    /// If not specified, uses `default_install_hook_types` from the config file,
    /// or defaults to `pre-commit` if that is also not set.
    ///
    /// Note: This is different from a hook's `stages` parameter in the config file,
    /// which declares which stages a hook *can* run in.
    #[arg(short = 't', long = "hook-type", value_name = "HOOK_TYPE", value_enum)]
    pub(crate) hook_types: Vec<HookType>,

    /// Command used by the installed Git hooks to launch prek.
    ///
    /// For example, `--hook-command 'mise exec -- prek'` or
    /// `--hook-command 'uv tool run prek'`.
    #[arg(long, value_name = "COMMAND", value_hint = ValueHint::CommandString)]
    pub(crate) hook_command: Option<HookCommand>,

    /// Allow a missing configuration file.
    #[arg(long)]
    pub(crate) allow_missing_config: bool,

    /// Choose where to register the hooks.
    ///
    /// Defaults to `repo` in the main checkout and `worktree` in a linked worktree.
    /// Use `global` to install for every repository on Git 2.54 or later. Without an
    /// explicit `--config`, global hooks discover each repository's config and skip
    /// repositories without one. Worktree hooks override repository hooks, which
    /// override global hooks for the same event.
    #[arg(long, value_enum, conflicts_with = "git_dir")]
    pub(crate) scope: Option<install::HookScope>,

    /// Install Git shims into the `hooks` subdirectory of the given git directory (`<GIT_DIR>/hooks/`).
    ///
    /// When this flag is used, `prek install` bypasses the safety check that normally
    /// refuses to install shims while `core.hooksPath` is configured outside the repo.
    /// It only writes shims to `<GIT_DIR>/hooks`; Git will keep using
    /// `core.hooksPath` until that config changes.
    #[arg(
        long,
        value_name = "GIT_DIR",
        value_hint = ValueHint::DirPath,
        value_parser = PathBufValueParser::new().map(expand_tilde),
    )]
    pub(crate) git_dir: Option<PathBuf>,
}

#[derive(Debug, Default, Args)]
pub(crate) struct HookSelectorArgs {
    /// Include the specified hooks or projects.
    ///
    /// Supports flexible selector syntax:
    ///
    /// - `hook-id`: Run all hooks with the specified ID across all projects
    ///
    /// - `project-path/`: Run all hooks from the specified project
    ///
    /// - `project-path:hook-id`: Run only the specified hook from the specified project
    ///
    /// Can be specified multiple times to select multiple hooks/projects.
    #[arg(
        value_name = "HOOK|PROJECT",
        value_hint = ValueHint::Other,
        add = ArgValueCompleter::new(selector_completer)
    )]
    pub(crate) includes: Vec<String>,

    /// Skip the specified hooks or projects.
    ///
    /// Supports flexible selector syntax:
    ///
    /// - `hook-id`: Skip all hooks with the specified ID across all projects
    ///
    /// - `project-path/`: Skip all hooks from the specified project
    ///
    /// - `project-path:hook-id`: Skip only the specified hook from the specified project
    ///
    /// Can be specified multiple times. Also accepts `PREK_SKIP` or `SKIP` environment variables (comma-delimited).
    #[arg(long = "skip", value_name = "HOOK|PROJECT", add = ArgValueCompleter::new(selector_completer))]
    pub(crate) skips: Vec<String>,
}

#[derive(Debug, Args)]
pub(crate) struct UninstallArgs {
    /// Uninstall every prek-managed hook in this repository.
    #[arg(long, conflicts_with = "hook_types")]
    pub(crate) all: bool,

    /// Which Git hook type(s) to uninstall.
    ///
    /// Selects the Git events to uninstall.
    /// Can be specified multiple times.
    ///
    /// If not specified, uses `default_install_hook_types` from the config file,
    /// or defaults to `pre-commit` if that is also not set.
    /// Use `--all` to remove all prek-managed hooks.
    #[arg(short = 't', long = "hook-type", value_name = "HOOK_TYPE", value_enum)]
    pub(crate) hook_types: Vec<HookType>,

    /// Choose which hook registrations to remove.
    ///
    /// Defaults to `repo` in the main checkout and `worktree` in a linked worktree.
    /// Use `global` to remove a user-wide registration. Removing a repository or
    /// worktree registration restores any inherited hook for the same event.
    #[arg(long, value_enum, conflicts_with = "git_dir")]
    pub(crate) scope: Option<install::HookScope>,

    /// Uninstall Git shims from the `hooks` subdirectory of the given git directory (`<GIT_DIR>/hooks/`).
    ///
    /// When this flag is used, `prek uninstall` bypasses the safety check that normally
    /// refuses to modify shims while `core.hooksPath` is configured outside the repo.
    /// It only removes shims from `<GIT_DIR>/hooks`; Git may still use the configured
    /// `core.hooksPath` until that config changes.
    #[arg(
        long,
        value_name = "GIT_DIR",
        value_hint = ValueHint::DirPath,
        value_parser = PathBufValueParser::new().map(expand_tilde),
    )]
    pub(crate) git_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, Args)]
pub(crate) struct RunExtraArgs {
    #[arg(long, hide = true)]
    pub(crate) remote_branch: Option<String>,
    #[arg(long, hide = true)]
    pub(crate) local_branch: Option<String>,
    #[arg(long, hide = true, required_if_eq("stage", "pre-rebase"))]
    pub(crate) pre_rebase_upstream: Option<String>,
    #[arg(long, hide = true)]
    pub(crate) pre_rebase_branch: Option<String>,
    #[arg(long, hide = true, required_if_eq_any = [("stage", "prepare-commit-msg"), ("stage", "commit-msg")])]
    pub(crate) commit_msg_filename: Option<String>,
    #[arg(long, hide = true)]
    pub(crate) prepare_commit_message_source: Option<String>,
    #[arg(long, hide = true)]
    pub(crate) commit_object_name: Option<String>,
    #[arg(long, hide = true)]
    pub(crate) remote_name: Option<String>,
    #[arg(long, hide = true)]
    pub(crate) remote_url: Option<String>,
    #[arg(long, hide = true)]
    pub(crate) checkout_type: Option<String>,
    #[arg(long, hide = true)]
    pub(crate) is_squash_merge: Option<String>,
    #[arg(long, hide = true)]
    pub(crate) rewrite_command: Option<String>,
}

#[derive(Debug, Clone, Default, Args)]
#[command(next_help_heading = "File selection")]
pub(crate) struct FileSelectionArgs {
    /// Run hooks on all tracked files in the repository.
    #[arg(short, long, conflicts_with_all = ["files", "glob", "from_ref", "to_ref"])]
    pub(crate) all_files: bool,

    /// Run hooks on the specified file paths.
    ///
    /// Paths are resolved relative to the current working directory after applying `--cd`. They may
    /// be tracked or untracked. This option accepts multiple paths and can be combined with
    /// `--files0-from`, `--glob`, and `--directory`.
    #[arg(
        long,
        conflicts_with_all = ["all_files", "from_ref", "to_ref"],
        num_args = 0..,
        value_hint = ValueHint::AnyPath)
    ]
    pub(crate) files: Vec<String>,

    /// Run hooks on file paths read from a NUL-separated list.
    ///
    /// Use `-` to read the list from standard input. Paths are taken literally, including whitespace,
    /// quotes, and backslashes. The final NUL is optional. Empty entries are rejected; an empty list
    /// selects no files, though `always_run` hooks still run.
    ///
    /// The list file and the paths it contains are resolved relative to the current working
    /// directory after applying `--cd`. Listed paths may be tracked or untracked. This option can
    /// be combined with `--files`, `--glob`, and `--directory`.
    ///
    /// Paths are read as raw bytes on Unix and must be UTF-8 on other platforms.
    #[arg(
        long,
        value_name = "FILE",
        conflicts_with_all = ["all_files", "from_ref", "to_ref", "last_commit"],
        value_hint = ValueHint::FilePath
    )]
    pub(crate) files0_from: Option<PathBuf>,

    /// Run hooks on tracked files matching the specified glob pattern.
    ///
    /// Patterns are matched against paths relative to the current working directory after applying
    /// `--cd`. Quote patterns to prevent shell expansion. This option can be repeated and combined
    /// with `--files`, `--files0-from`, and `--directory`.
    #[arg(
        long,
        value_name = "PATTERN",
        conflicts_with_all = ["all_files", "from_ref", "to_ref"]
    )]
    pub(crate) glob: Vec<Glob>,

    /// Run hooks on tracked files under the specified directory.
    ///
    /// Paths are resolved relative to the current working directory after applying `--cd`. This
    /// option can be repeated and combined with `--files`, `--files0-from`, and `--glob`.
    #[arg(
        short,
        long,
        value_name = "DIR",
        conflicts_with_all = ["all_files", "from_ref", "to_ref"],
        value_hint = ValueHint::DirPath
    )]
    pub(crate) directory: Vec<String>,

    /// The original ref in a `<from_ref>...<to_ref>` diff expression.
    /// Files changed in this diff will be run through the hooks.
    #[arg(short = 's', long, alias = "source", value_hint = ValueHint::Other)]
    pub(crate) from_ref: Option<String>,

    /// The destination ref in a `from_ref...to_ref` diff expression.
    /// Defaults to `HEAD` if `from_ref` is specified.
    #[arg(
        short = 'o',
        long,
        alias = "origin",
        requires = "from_ref",
        value_hint = ValueHint::Other,
        default_value_if("from_ref", ArgPredicate::IsPresent, "HEAD")
    )]
    pub(crate) to_ref: Option<String>,

    /// Run hooks against the last commit. Equivalent to `--from-ref HEAD~1 --to-ref HEAD`.
    #[arg(long, conflicts_with_all = ["all_files", "files", "glob", "directory", "from_ref", "to_ref"])]
    pub(crate) last_commit: bool,
}

impl From<FileSelectionArgs> for run::FileSelection {
    fn from(args: FileSelectionArgs) -> Self {
        let FileSelectionArgs {
            all_files,
            files,
            files0_from,
            glob,
            directory,
            from_ref,
            to_ref,
            last_commit,
        } = args;

        if last_commit {
            return Self::Diff {
                from_ref: "HEAD~1".to_string(),
                to_ref: "HEAD".to_string(),
            };
        }

        let (from_ref, to_ref) = match (from_ref, to_ref) {
            (Some(from_ref), Some(to_ref)) => return Self::Diff { from_ref, to_ref },
            refs => refs,
        };

        if !files.is_empty() || files0_from.is_some() || !glob.is_empty() || !directory.is_empty() {
            return Self::Explicit {
                files: files.into_iter().map(PathBuf::from).collect(),
                files0_from,
                globs: glob,
                directories: directory,
            };
        }

        if all_files {
            Self::All { from_ref, to_ref }
        } else {
            Self::Default
        }
    }
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default, Args)]
#[command(next_help_heading = "Hook selection")]
pub(crate) struct RunOptions {
    /// Include the specified hooks or projects.
    ///
    /// Supports flexible selector syntax:
    ///
    /// - `hook-id`: Run all hooks with the specified ID across all projects
    ///
    /// - `project-path/`: Run all hooks from the specified project
    ///
    /// - `project-path:hook-id`: Run only the specified hook from the specified project
    ///
    /// Can be specified multiple times to select multiple hooks/projects.
    #[arg(
        value_name = "HOOK|PROJECT",
        value_hint = ValueHint::Other,
        display_order = 0,
        add = ArgValueCompleter::new(selector_completer)
    )]
    pub(crate) includes: Vec<String>,

    /// Skip the specified hooks or projects.
    ///
    /// Supports flexible selector syntax:
    ///
    /// - `hook-id`: Skip all hooks with the specified ID across all projects
    ///
    /// - `project-path/`: Skip all hooks from the specified project
    ///
    /// - `project-path:hook-id`: Skip only the specified hook from the specified project
    ///
    /// Can be specified multiple times. Also accepts `PREK_SKIP` or `SKIP` environment variables (comma-delimited).
    #[arg(
        long = "skip",
        value_name = "HOOK|PROJECT",
        display_order = 1,
        add = ArgValueCompleter::new(selector_completer)
    )]
    pub(crate) skips: Vec<String>,

    #[command(flatten)]
    pub(crate) file_selection: FileSelectionArgs,

    /// When hooks fail, run `git diff` directly afterward.
    ///
    /// Not available with `--output-format json`, which reserves stdout for its document.
    #[arg(long, help_heading = "Run options")]
    pub(crate) show_diff_on_failure: bool,

    /// Stop running hooks after the first failure.
    #[arg(long, help_heading = "Run options")]
    pub(crate) fail_fast: bool,

    /// Do not stop running hooks after the first failure.
    #[arg(long, hide = true, overrides_with = "fail_fast")]
    pub(crate) no_fail_fast: bool,

    /// Do not run the hooks, but print the hooks that would have been run.
    #[arg(long, help_heading = "Run options")]
    pub(crate) dry_run: bool,

    /// Hide hook reports with the specified final status.
    ///
    /// Can be specified multiple times or as a comma-separated list. This does
    /// not change hook execution or exit codes.
    /// Overrides `hide_status` in project and user configuration.
    #[arg(
        long,
        value_name = "STATUS",
        value_enum,
        value_delimiter = ',',
        help_heading = "Run options"
    )]
    pub(crate) hide_status: Vec<HideStatus>,

    /// Show all hook reports, overriding `hide_status` in configuration.
    #[arg(long, conflicts_with = "hide_status", help_heading = "Run options")]
    pub(crate) no_hide_status: bool,

    /// The output format.
    ///
    /// `text` prints dotted status lines. `concise` prints the status before the hook
    /// name, without dot padding.
    ///
    /// `json` writes a single JSON document to stdout after all hooks finish, without
    /// progress output or ANSI styling. It reports every selected hook and ignores
    /// `--hide-status`. Captured hook output is included as text and is not parsed.
    ///
    /// `try-repo` reports only the hooks it generates a config for, so hooks excluded
    /// with `--skip` do not appear.
    #[arg(
        long,
        value_enum,
        default_value_t = RunOutputFormat::Text,
        help_heading = "Run options"
    )]
    pub(crate) output_format: RunOutputFormat,

    #[command(flatten)]
    pub(crate) extra: RunExtraArgs,
}

impl RunOptions {
    /// Rejects option combinations that Clap cannot express.
    ///
    /// `--show-diff-on-failure` writes to stdout, which JSON mode reserves for its single
    /// document. Clap cannot compare flag values, and a `conflicts_with` would also reject an
    /// explicit `--output-format text`. Commands that do expensive work before running hooks
    /// should call this first.
    pub(crate) fn validate(&self) -> anyhow::Result<()> {
        if self.output_format == RunOutputFormat::Json && self.show_diff_on_failure {
            anyhow::bail!("`--show-diff-on-failure` cannot be used with `--output-format json`");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, clap::ValueEnum, Default)]
pub(crate) enum RunOutputFormat {
    #[default]
    Text,
    Concise,
    Json,
}

#[derive(Debug, Clone, Default, Args)]
pub(crate) struct RunArgs {
    #[command(flatten)]
    pub(crate) options: RunOptions,

    /// The stage during which the hook is fired.
    ///
    /// When specified, only hooks configured for that stage (for example `manual`,
    /// `pre-commit`, or `pre-push`) will run.
    /// When not specified and no group filter is active, this command starts with
    /// hooks eligible for `pre-commit`. If no hook is selected and the command
    /// named hook IDs, those same IDs are matched again against hooks configured
    /// for `manual`. With `--group`, `--require-group`, or `--no-group`, omitting
    /// the stage lets hooks from any configured stage match, using the default file
    /// input mode; hooks that only run at `commit-msg` or `prepare-commit-msg` are
    /// ignored.
    #[arg(
        long,
        value_enum,
        alias = "hook-stage",
        help_heading = "Hook selection"
    )]
    pub(crate) stage: Option<Stage>,

    /// Run hooks belonging to the specified group.
    ///
    /// Can be specified multiple times; a hook may match any specified group.
    /// When combined with `--require-group`, both filters must match.
    /// `@ungrouped` matches hooks without groups.
    #[arg(long = "group", value_name = "GROUP", help_heading = "Hook selection")]
    pub(crate) groups: Vec<String>,

    /// Run hooks belonging to every specified group.
    ///
    /// Can be specified multiple times; a hook must match every specified group.
    /// When combined with `--group`, it must also match at least one `--group`.
    /// `--no-group` excludes matching hooks regardless of argument order.
    ///
    /// For example, `--require-group fast --group format --group lint-only`
    /// selects hooks in `fast` and either `format` or `lint-only`.
    /// The special selector `@ungrouped` is also supported.
    #[arg(
        long = "require-group",
        value_name = "GROUP",
        help_heading = "Hook selection"
    )]
    pub(crate) required_groups: Vec<String>,

    /// Do not run hooks belonging to the specified group.
    ///
    /// Can be specified multiple times. Exclusion wins over inclusion.
    /// The special selector `@ungrouped` is also supported.
    #[arg(
        long = "no-group",
        value_name = "GROUP",
        help_heading = "Hook selection"
    )]
    pub(crate) no_groups: Vec<String>,
}

#[derive(Debug, Clone, Default, Args)]
pub(crate) struct TryRepoArgs {
    /// Repository to source hooks from.
    pub(crate) repo: String,

    /// Manually select a rev to run against, otherwise the `HEAD` revision will be used.
    #[arg(long, alias = "ref")]
    pub(crate) rev: Option<String>,

    #[command(flatten)]
    pub(crate) run_args: RunOptions,

    /// The stage during which the hook is fired.
    ///
    /// When specified, only hooks configured for that stage (for example `manual`,
    /// `pre-commit`, or `pre-push`) will run.
    /// When not specified, this command starts with hooks eligible for
    /// `pre-commit`. If no hook is selected and the command named hook IDs,
    /// those same IDs are matched again against hooks configured for `manual`.
    #[arg(
        long,
        value_enum,
        alias = "hook-stage",
        help_heading = "Hook selection"
    )]
    pub(crate) stage: Option<Stage>,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ListOutputFormat {
    #[default]
    Text,
    Json,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum IdentifyOutputFormat {
    #[default]
    Text,
    Json,
}

#[derive(Debug, Clone, Default, Args)]
pub(crate) struct ListBuiltinsArgs {
    /// The output format.
    #[arg(long, value_enum, default_value_t = ListOutputFormat::Text)]
    pub(crate) output_format: ListOutputFormat,
}

#[derive(Debug, Clone, Default, Args)]
pub(crate) struct ListArgs {
    /// Include the specified hooks or projects.
    ///
    /// Supports flexible selector syntax:
    ///
    /// - `hook-id`: Run all hooks with the specified ID across all projects
    ///
    /// - `project-path/`: Run all hooks from the specified project
    ///
    /// - `project-path:hook-id`: Run only the specified hook from the specified project
    ///
    /// Can be specified multiple times to select multiple hooks/projects.
    #[arg(
        value_name = "HOOK|PROJECT",
        value_hint = ValueHint::Other,
        add = ArgValueCompleter::new(selector_completer)
    )]
    pub(crate) includes: Vec<String>,

    /// Skip the specified hooks or projects.
    ///
    /// Supports flexible selector syntax:
    ///
    /// - `hook-id`: Skip all hooks with the specified ID across all projects
    ///
    /// - `project-path/`: Skip all hooks from the specified project
    ///
    /// - `project-path:hook-id`: Skip only the specified hook from the specified project
    ///
    /// Can be specified multiple times. Also accepts `PREK_SKIP` or `SKIP` environment variables (comma-delimited).
    #[arg(long = "skip", value_name = "HOOK|PROJECT", add = ArgValueCompleter::new(selector_completer))]
    pub(crate) skips: Vec<String>,

    /// Show hooks belonging to the specified group.
    ///
    /// Can be specified multiple times. `@ungrouped` matches hooks without groups.
    #[arg(long = "group", value_name = "GROUP")]
    pub(crate) groups: Vec<String>,

    /// Show hooks belonging to every specified group.
    ///
    /// Can be specified multiple times. Composes with `--group` and `--no-group`.
    /// The special selector `@ungrouped` is also supported.
    #[arg(long = "require-group", value_name = "GROUP")]
    pub(crate) required_groups: Vec<String>,

    /// Do not show hooks belonging to the specified group.
    ///
    /// Can be specified multiple times. Exclusion wins over inclusion.
    /// The special selector `@ungrouped` is also supported.
    #[arg(long = "no-group", value_name = "GROUP")]
    pub(crate) no_groups: Vec<String>,

    /// Show only hooks that has the specified stage.
    #[arg(long, value_enum)]
    pub(crate) hook_stage: Option<Stage>,
    /// Show only hooks that are implemented in the specified language.
    #[arg(long, value_enum)]
    pub(crate) language: Option<Language>,
    /// The output format.
    #[arg(long, value_enum, default_value_t = ListOutputFormat::Text)]
    pub(crate) output_format: ListOutputFormat,
}

#[derive(Debug, Clone, Default, Args)]
pub(crate) struct IdentifyArgs {
    /// The path(s) to the file(s) to identify.
    #[arg(value_name = "PATH", value_hint = ValueHint::AnyPath)]
    pub(crate) paths: Vec<PathBuf>,
    /// The output format.
    #[arg(long, value_enum, default_value_t = IdentifyOutputFormat::Text)]
    pub(crate) output_format: IdentifyOutputFormat,
}

#[derive(Debug, Args)]
pub(crate) struct ValidateConfigArgs {
    /// The path to the configuration file.
    #[arg(value_name = "CONFIG")]
    pub(crate) configs: Vec<PathBuf>,
    /// Validate all configured hooks, cloning any missing repository revisions.
    #[arg(long)]
    pub(crate) full: bool,
}

#[derive(Debug, Args)]
pub(crate) struct ValidateManifestArgs {
    /// The path to the manifest file.
    #[arg(value_name = "MANIFEST")]
    pub(crate) manifests: Vec<PathBuf>,
}

#[expect(clippy::option_option)]
#[derive(Debug, Args)]
pub(crate) struct SampleConfigArgs {
    /// Write the sample config to a file.
    ///
    /// Defaults to `.pre-commit-config.yaml` unless `--format toml` is set,
    /// which uses `prek.toml`. If a path is provided without `--format`,
    /// the format is inferred from the file extension (`.toml` uses TOML).
    #[arg(
        short,
        long,
        num_args = 0..=1,
    )]
    pub(crate) file: Option<Option<PathBuf>>,

    /// Select the sample configuration format.
    #[arg(long, value_enum)]
    pub(crate) format: Option<SampleConfigFormat>,
}

#[derive(Debug, Copy, Clone, clap::ValueEnum)]
pub(crate) enum SampleConfigFormat {
    Yaml,
    Toml,
}

#[derive(Debug)]
pub(crate) enum SampleConfigTarget {
    Stdout,
    DefaultFile,
    Path(PathBuf),
}

impl From<Option<Option<PathBuf>>> for SampleConfigTarget {
    fn from(value: Option<Option<PathBuf>>) -> Self {
        match value {
            None => Self::Stdout,
            Some(None) => Self::DefaultFile,
            Some(Some(path)) => Self::Path(path),
        }
    }
}

#[expect(clippy::struct_excessive_bools)]
#[derive(Debug, Args)]
#[command(next_help_heading = "Revision selection")]
pub(crate) struct UpdateArgs {
    /// Update to the bleeding edge of the default branch instead of the latest tagged version.
    #[arg(long)]
    pub(crate) bleeding_edge: bool,
    /// Store "frozen" hashes in `rev` instead of tag names.
    /// Defaults to `update.freeze` in the project or global config, or `false` when unset.
    #[arg(long)]
    pub(crate) freeze: bool,
    /// Only update this repository. This option may be specified multiple times.
    #[arg(
        long,
        value_name = "REPO",
        conflicts_with = "exclude_repo",
        help_heading = "Repository selection"
    )]
    pub(crate) repo: Vec<String>,
    /// Do not update this repository. This option may be specified multiple times.
    #[arg(long, value_name = "REPO", help_heading = "Repository selection")]
    pub(crate) exclude_repo: Vec<String>,
    /// Only consider tags matching this glob pattern. This option may be specified multiple times.
    /// Defaults to `update.include_tags` in the project or global config when unset.
    ///
    /// For example, use `--include-tag 'v*'` to only consider version tags and ignore tags such as `nightly`.
    #[arg(long, value_name = "PATTERN", conflicts_with = "bleeding_edge")]
    pub(crate) include_tag: Vec<Glob>,
    /// Ignore tags matching this glob pattern. This option may be specified multiple times.
    /// Defaults to `update.exclude_tags` in the project or global config when unset.
    ///
    /// For example, use `--exclude-tag nightly` to skip a moving tag, or
    /// `--exclude-tag '*-{alpha,beta,rc}*'` to skip common prerelease tags.
    #[arg(long, value_name = "PATTERN", conflicts_with = "bleeding_edge")]
    pub(crate) exclude_tag: Vec<Glob>,
    /// Only consider tags matching this glob pattern for a repository (`<repo>=<pattern>`).
    /// This option may be specified multiple times.
    /// Overrides the effective include filters for the named repository.
    ///
    /// When set for a repository, this overrides any global `--include-tag` filters for that repository.
    ///
    /// For example, use `--repo-include-tag https://github.com/example/repo=v*` to only consider version tags for one repository.
    #[arg(
        long,
        value_name = "REPO=PATTERN",
        value_parser = parse_repo_tag_pattern,
        conflicts_with = "bleeding_edge"
    )]
    pub(crate) repo_include_tag: Vec<RepoTagPattern>,
    /// Ignore tags matching this glob pattern for a repository (`<repo>=<pattern>`).
    /// This option may be specified multiple times.
    /// Adds to the effective `update` exclude filters for the named repository.
    ///
    /// Repo-specific exclude filters are added to global `--exclude-tag` filters; matching either filter excludes the tag for that repository.
    ///
    /// For example, use `--repo-exclude-tag https://github.com/example/repo=nightly` or `--repo-exclude-tag https://github.com/example/repo=*-rc*` to skip nightly or prerelease tags for one repository.
    #[arg(
        long,
        value_name = "REPO=PATTERN",
        value_parser = parse_repo_tag_pattern,
        conflicts_with = "bleeding_edge"
    )]
    pub(crate) repo_exclude_tag: Vec<RepoTagPattern>,
    /// Do not write changes to the config file, only display what would be changed.
    #[arg(long, help_heading = "Update options")]
    pub(crate) dry_run: bool,
    /// Exit with status 1 if updates are available or a pinned commit is unreachable from
    /// upstream HEAD and tags.
    #[arg(long, help_heading = "Update options")]
    pub(crate) exit_code: bool,
    /// Alias of `--dry-run --exit-code`.
    #[arg(long, help_heading = "Update options")]
    pub(crate) check: bool,
    /// Number of threads to use.
    #[arg(short, long, default_value_t = 0, help_heading = "Update options")]
    pub(crate) jobs: usize,
    /// Minimum release age (in days) required for a version to be eligible.
    ///
    /// The age is computed from the tag creation timestamp for annotated tags, or from the tagged commit timestamp for lightweight tags.
    /// If the current `rev` is newer than the latest cooldown-eligible tag, `prek update` keeps the current `rev` instead of downgrading it.
    /// Defaults to `update.cooldown_days` in the project or global config, or `0` when unset.
    /// Valid values are `0` through `255`; `0` disables this check.
    #[arg(long, value_name = "DAYS", conflicts_with = "bleeding_edge")]
    pub(crate) cooldown_days: Option<u8>,
}

#[derive(Clone, Debug)]
pub(crate) struct RepoTagPattern {
    pub(crate) repo: String,
    pub(crate) pattern: Glob,
}

fn parse_repo_tag_pattern(value: &str) -> Result<RepoTagPattern, String> {
    let Some((repo, pattern)) = value.rsplit_once('=') else {
        return Err("expected `<repo>=<pattern>`".to_string());
    };
    if repo.is_empty() || pattern.is_empty() {
        return Err("repo and pattern must not be empty".to_string());
    }

    Ok(RepoTagPattern {
        repo: repo.to_string(),
        pattern: pattern.parse::<Glob>().map_err(|err| err.to_string())?,
    })
}

#[derive(Debug, Args)]
pub(crate) struct HookImplArgs {
    /// Include the specified hooks or projects.
    ///
    /// Supports flexible selector syntax:
    ///
    /// - `hook-id`: Run all hooks with the specified ID across all projects
    ///
    /// - `project-path/`: Run all hooks from the specified project
    ///
    /// - `project-path:hook-id`: Run only the specified hook from the specified project
    ///
    /// Can be specified multiple times to select multiple hooks/projects.
    #[arg(
        value_name = "HOOK|PROJECT",
        value_hint = ValueHint::Other,
        add = ArgValueCompleter::new(selector_completer)
    )]
    pub(crate) includes: Vec<String>,

    /// Skip the specified hooks or projects.
    ///
    /// Supports flexible selector syntax:
    ///
    /// - `hook-id`: Skip all hooks with the specified ID across all projects
    ///
    /// - `project-path/`: Skip all hooks from the specified project
    ///
    /// - `project-path:hook-id`: Skip only the specified hook from the specified project
    ///
    /// Can be specified multiple times. Also accepts `PREK_SKIP` or `SKIP` environment variables (comma-delimited).
    #[arg(long = "skip", value_name = "HOOK|PROJECT", add = ArgValueCompleter::new(selector_completer))]
    pub(crate) skips: Vec<String>,
    #[arg(long)]
    pub(crate) hook_type: HookType,
    #[arg(long)]
    pub(crate) hook_dir: Option<PathBuf>,

    /// Set by hooks installed with `prek install --scope global`.
    #[arg(long, hide = true)]
    pub(crate) from_global: bool,
    #[arg(long)]
    pub(crate) skip_on_missing_config: bool,
    /// The prek version that installs the hook.
    #[arg(long)]
    pub(crate) script_version: Option<usize>,
    #[arg(last = true)]
    pub(crate) args: Vec<OsString>,
}

#[derive(Debug, Args)]
pub(crate) struct CacheNamespace {
    #[command(subcommand)]
    pub(crate) command: CacheCommand,
}

#[derive(Debug, Args)]
pub(crate) struct UtilNamespace {
    #[command(subcommand)]
    pub(crate) command: UtilCommand,
}

#[derive(Debug, Subcommand)]
pub(crate) enum UtilCommand {
    /// Show file identification tags.
    Identify(IdentifyArgs),
    /// List all built-in hooks bundled with prek.
    ListBuiltins(ListBuiltinsArgs),
    /// Install Git shims in a directory intended for use with `git config init.templateDir`.
    #[command(alias = "init-templatedir")]
    InitTemplateDir(InitTemplateDirArgs),
    /// Convert a YAML configuration file to prek.toml.
    YamlToToml(YamlToTomlArgs),
    /// Generate shell completion scripts.
    ///
    /// Load the generated script in your shell configuration to enable completion.
    GenerateShellCompletion(GenerateShellCompletionArgs),
}

#[derive(Debug, Args)]
pub(crate) struct YamlToTomlArgs {
    /// The YAML configuration file to convert. If omitted, discovers
    /// `.pre-commit-config.yaml` or `.pre-commit-config.yml` in the current directory.
    #[arg(value_name = "CONFIG", value_hint = ValueHint::FilePath)]
    pub(crate) input: Option<PathBuf>,

    /// Path to write the generated prek.toml file.
    /// Defaults to `prek.toml` in the same directory as the input file.
    #[arg(short, long, value_name = "OUTPUT", value_hint = ValueHint::FilePath)]
    pub(crate) output: Option<PathBuf>,

    /// Overwrite the output file if it already exists.
    #[arg(long)]
    pub(crate) force: bool,
}

#[derive(Debug, Subcommand)]
pub(crate) enum CacheCommand {
    /// Compute the configuration hash for prek-action using the arguments to `prek run`.
    #[command(hide = true)]
    ConfigHash(Box<RunArgs>),
    /// Show the location of the prek cache.
    Dir,
    /// Remove unused cached repositories, hook environments, and other data.
    GC(CacheGcArgs),
    /// Remove all prek cached data.
    Clean,
    /// Show the size of the prek cache.
    Size(SizeArgs),
}

#[derive(Debug, Default, Clone, Copy, clap::ValueEnum)]
pub(crate) enum CacheSizeOutputFormat {
    /// Display a human-readable size in terminals and raw bytes otherwise.
    #[default]
    Auto,
    /// Display the cache size in a human-readable format.
    Human,
    /// Display the cache size in raw bytes.
    Machine,
}

#[derive(Args, Debug)]
pub struct SizeArgs {
    /// Select the output format.
    #[arg(long, value_enum, default_value_t = CacheSizeOutputFormat::default())]
    pub(crate) output_format: CacheSizeOutputFormat,

    /// Display the cache size in human-readable format (e.g., `1.2GiB` instead of raw bytes).
    #[arg(
        long = "human",
        short = 'H',
        alias = "human-readable",
        conflicts_with = "output_format"
    )]
    pub(crate) human: bool,
}

#[derive(Debug, Args)]
pub(crate) struct CacheGcArgs {
    /// Print what would be removed, but do not delete anything.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

#[derive(Debug, Args)]
pub(crate) struct SelfNamespace {
    #[command(subcommand)]
    pub(crate) command: SelfCommand,
}

#[derive(Debug, Subcommand)]
pub(crate) enum SelfCommand {
    /// Update prek.
    Update(SelfUpdateArgs),
}

#[derive(Debug, Args)]
pub(crate) struct SelfUpdateArgs {
    /// Update to the specified version.
    /// If not provided, prek will update to the latest version.
    pub target_version: Option<String>,

    /// A GitHub token for authentication.
    /// A token is not required but can be used to reduce the chance of encountering rate limits.
    #[arg(long, env = EnvVars::GITHUB_TOKEN.name())]
    pub token: Option<String>,
}

#[derive(Debug, Args)]
pub(crate) struct GenerateShellCompletionArgs {
    /// The shell to generate the completion script for.
    #[arg(value_enum)]
    pub shell: completion::CompletionShell,
}

#[derive(Debug, Args)]
pub(crate) struct InitTemplateDirArgs {
    /// The directory in which to write the Git shim.
    pub(crate) directory: PathBuf,

    /// Assume cloned repos should have a `pre-commit` config.
    #[arg(long)]
    pub(crate) no_allow_missing_config: bool,

    /// Which Git shim(s) to install.
    ///
    /// Specifies which Git hook type(s) you want to install shims for.
    /// Can be specified multiple times to install shims for multiple hook types.
    ///
    /// If not specified, uses `default_install_hook_types` from the config file,
    /// or defaults to `pre-commit` if that is also not set.
    #[arg(short = 't', long = "hook-type", value_name = "HOOK_TYPE", value_enum)]
    pub(crate) hook_types: Vec<HookType>,

    /// Command used by the installed Git shims to launch prek.
    ///
    /// For example, `--hook-command 'mise exec -- prek'` or
    /// `--hook-command 'uv tool run prek'`.
    #[arg(long, value_name = "COMMAND", value_hint = ValueHint::CommandString)]
    pub(crate) hook_command: Option<HookCommand>,
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::Cli;

    #[test]
    fn update_rejects_invalid_repo_tag_pattern_during_cli_parsing() {
        let Err(err) = Cli::try_parse_from([
            "prek",
            "update",
            "--repo-include-tag",
            "https://example.com/repo",
        ]) else {
            panic!("expected invalid repo tag pattern to fail");
        };

        insta::assert_snapshot!(err.to_string(), @r"
        error: invalid value 'https://example.com/repo' for '--repo-include-tag <REPO=PATTERN>': expected `<repo>=<pattern>`

        For more information, try '--help'.
        ");
    }

    #[test]
    fn update_rejects_invalid_glob_during_cli_parsing() {
        let Err(err) = Cli::try_parse_from(["prek", "update", "--include-tag", "["]) else {
            panic!("expected invalid tag pattern to fail");
        };

        insta::assert_snapshot!(err.to_string(), @r"
        error: invalid value '[' for '--include-tag <PATTERN>': error parsing glob '[': unclosed character class; missing ']'

        For more information, try '--help'.
        ");
    }
}

#[cfg(test)]
mod _gen {
    use crate::cli::Cli;
    use anyhow::{Result, bail};
    use clap::{Command, CommandFactory};
    use itertools::Itertools;
    use prek_consts::env_vars::EnvVars;
    use pretty_assertions::StrComparison;
    use std::cmp::max;
    use std::path::PathBuf;

    const ROOT_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");

    enum Mode {
        /// Update the content.
        Write,

        /// Don't write to the file, check if the file is up-to-date and error if not.
        Check,
    }

    fn generate(mut cmd: Command) -> String {
        let mut output = String::new();

        cmd.build();

        let mut parents = Vec::new();

        output.push_str("# CLI Reference\n\n");
        output.push_str(concat!(
            "Running `prek` without a subcommand is equivalent to running `prek run`.\n\n",
            "## Exit status\n\n",
            "| Code | Meaning |\n",
            "| -- | -- |\n",
            "| `0` | The command succeeded. |\n",
            "| `1` | A hook, validation, or other expected user-level check failed. |\n",
            "| `2` | Command-line input, configuration, or an operational error prevented the command from completing. |\n",
            "| `130` | The command was interrupted. |\n\n",
            "`prek exec` propagates the exit code of the external command it runs.\n\n",
        ));
        generate_command(&mut output, &cmd, &mut parents);

        let mut output = output.replace("\r\n", "\n");
        // Trim trailing whitespace
        while output.ends_with('\n') {
            output.pop();
        }
        output.push('\n');

        output
    }

    #[allow(clippy::format_push_string)]
    fn generate_command<'a>(
        output: &mut String,
        command: &'a Command,
        parents: &mut Vec<&'a Command>,
    ) {
        if command.is_hide_set() {
            return;
        }

        // Generate the command header.
        let name = if parents.is_empty() {
            command.get_name().to_string()
        } else {
            format!(
                "{} {}",
                parents.iter().map(|cmd| cmd.get_name()).join(" "),
                command.get_name()
            )
        };

        // Display the top-level `prek` command at the same level as its children
        let level = max(2, parents.len() + 1);
        output.push_str(&format!("{} {name}\n\n", "#".repeat(level)));

        // Display the command description.
        if let Some(about) = command.get_long_about().or_else(|| command.get_about()) {
            output.push_str(&about.to_string());
            output.push_str("\n\n");
        }

        // Display the usage
        {
            // This appears to be the simplest way to get rendered usage from Clap,
            // it is complicated to render it manually. It's annoying that it
            // requires a mutable reference but it doesn't really matter.
            let mut command = command.clone();
            output.push_str("<h3 class=\"cli-reference\">Usage</h3>\n\n");
            output.push_str(&format!(
                "```\n{}\n```",
                command
                    .render_usage()
                    .to_string()
                    .trim_start_matches("Usage: "),
            ));
            output.push_str("\n\n");
        }

        // Display a list of child commands
        let mut subcommands = command.get_subcommands().peekable();
        let has_subcommands = subcommands.peek().is_some();
        if has_subcommands {
            output.push_str("<h3 class=\"cli-reference\">Commands</h3>\n\n");
            output.push_str("<dl class=\"cli-reference\">");

            for subcommand in subcommands {
                if subcommand.is_hide_set() {
                    continue;
                }
                let subcommand_name = format!("{name} {}", subcommand.get_name());
                output.push_str(&format!(
                    "<dt><a href=\"#{}\"><code>{subcommand_name}</code></a></dt>",
                    subcommand_name.replace(' ', "-")
                ));
                if let Some(about) = subcommand.get_about() {
                    output.push_str(&format!(
                        "<dd>{}</dd>\n",
                        markdown::to_html(&about.to_string())
                    ));
                }
            }

            output.push_str("</dl>\n\n");
        }

        // Do not display options for commands with children
        if !has_subcommands {
            let name_key = name.replace(' ', "-");

            // Display positional arguments
            let mut arguments = command
                .get_positionals()
                .filter(|arg| !arg.is_hide_set())
                .peekable();

            if arguments.peek().is_some() {
                output.push_str("<h3 class=\"cli-reference\">Arguments</h3>\n\n");
                output.push_str("<dl class=\"cli-reference\">");

                for arg in arguments {
                    let id = format!("{name_key}--{}", arg.get_id());
                    output.push_str(&format!("<dt id=\"{id}\">"));
                    output.push_str(&format!(
                        "<a href=\"#{id}\"><code>{}</code></a>",
                        arg.get_value_names()
                            .unwrap()
                            .iter()
                            .next()
                            .unwrap()
                            .to_string()
                            .to_uppercase(),
                    ));
                    output.push_str("</dt>");
                    if let Some(help) = arg.get_long_help().or_else(|| arg.get_help()) {
                        output.push_str("<dd>");
                        output.push_str(&format!("{}\n", markdown::to_html(&help.to_string())));
                        output.push_str("</dd>");
                    }
                }

                output.push_str("</dl>\n\n");
            }

            // Display options and flags
            let mut options = command
                .get_arguments()
                .filter(|arg| !arg.is_positional())
                .filter(|arg| !arg.is_hide_set())
                .sorted_by_key(|arg| arg.get_id())
                .peekable();

            if options.peek().is_some() {
                output.push_str("<h3 class=\"cli-reference\">Options</h3>\n\n");
                output.push_str("<dl class=\"cli-reference\">");
                for opt in options {
                    let Some(long) = opt.get_long() else { continue };
                    let id = format!("{name_key}--{long}");

                    output.push_str(&format!("<dt id=\"{id}\">"));
                    output.push_str(&format!("<a href=\"#{id}\"><code>--{long}</code></a>"));
                    for long_alias in opt.get_all_aliases().into_iter().flatten() {
                        output.push_str(&format!(", <code>--{long_alias}</code>"));
                    }
                    if let Some(short) = opt.get_short() {
                        output.push_str(&format!(", <code>-{short}</code>"));
                    }
                    for short_alias in opt.get_all_short_aliases().into_iter().flatten() {
                        output.push_str(&format!(", <code>-{short_alias}</code>"));
                    }

                    // Re-implements private `Arg::is_takes_value_set` used in `Command::get_opts`
                    if opt
                        .get_num_args()
                        .unwrap_or_else(|| 1.into())
                        .takes_values()
                    {
                        if let Some(values) = opt.get_value_names() {
                            for value in values {
                                output.push_str(&format!(
                                    " <i>{}</i>",
                                    value.to_lowercase().replace('_', "-")
                                ));
                            }
                        }
                    }
                    output.push_str("</dt>");
                    if let Some(help) = opt.get_long_help().or_else(|| opt.get_help()) {
                        output.push_str("<dd>");
                        output.push_str(&format!("{}\n", markdown::to_html(&help.to_string())));
                        emit_env_option(opt, output);
                        emit_default_option(opt, output);
                        emit_possible_options(opt, output);
                        output.push_str("</dd>");
                    }
                }

                output.push_str("</dl>");
            }

            output.push_str("\n\n");
        }

        parents.push(command);

        // Recurse to all the subcommands.
        for subcommand in command.get_subcommands() {
            generate_command(output, subcommand, parents);
        }

        parents.pop();
    }

    fn emit_env_option(opt: &clap::Arg, output: &mut String) {
        if opt.is_hide_env_set() {
            return;
        }
        if let Some(env) = opt.get_env() {
            output.push_str(&markdown::to_html(&format!(
                "May also be set with the `{}` environment variable.",
                env.to_string_lossy()
            )));
        }
    }

    fn emit_default_option(opt: &clap::Arg, output: &mut String) {
        if opt.is_hide_default_value_set() || !opt.get_num_args().expect("built").takes_values() {
            return;
        }

        let values = opt.get_default_values();
        if !values.is_empty() {
            let value = format!(
                "\n[default: {}]",
                opt.get_default_values()
                    .iter()
                    .map(|s| s.to_string_lossy())
                    .join(",")
            );
            output.push_str(&markdown::to_html(&value));
        }
    }

    fn emit_possible_options(opt: &clap::Arg, output: &mut String) {
        if opt.is_hide_possible_values_set() {
            return;
        }

        let values = opt.get_possible_values();
        if !values.is_empty() {
            let value = format!(
                "\nPossible values:\n{}",
                values
                    .into_iter()
                    .filter(|value| !value.is_hide_set())
                    .map(|value| {
                        let name = value.get_name();
                        value.get_help().map_or_else(
                            || format!(" - `{name}`"),
                            |help| format!(" - `{name}`:  {help}"),
                        )
                    })
                    .collect_vec()
                    .join("\n"),
            );
            output.push_str(&markdown::to_html(&value));
        }
    }

    #[test]
    fn generate_cli_reference() -> Result<()> {
        let mode = if EnvVars::PREK_GENERATE.is_set() {
            Mode::Write
        } else {
            Mode::Check
        };

        let reference_string = generate(Cli::command());
        let filename = "reference/cli.md";
        let reference_path = PathBuf::from(ROOT_DIR)
            .join("docs")
            .join("reference")
            .join("cli.md");

        match mode {
            Mode::Check => match fs_err::read_to_string(&reference_path) {
                Ok(current) => {
                    if current == reference_string {
                        anstream::println!("Up-to-date: {filename}");
                    } else {
                        let comparison = StrComparison::new(&current, &reference_string);
                        bail!(
                            "{filename} changed, please run `mise run generate` to update:\n{comparison}"
                        );
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    bail!("{filename} not found, please run `mise run generate` to generate");
                }
                Err(err) => {
                    bail!("{filename} changed, please run `mise run generate` to update:\n{err}");
                }
            },
            Mode::Write => match fs_err::read_to_string(&reference_path) {
                Ok(current) => {
                    if current == reference_string {
                        anstream::println!("Up-to-date: {filename}");
                    } else {
                        anstream::println!("Updating: {filename}");
                        fs_err::write(reference_path, reference_string.as_bytes())?;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    anstream::println!("Updating: {filename}");
                    fs_err::write(reference_path, reference_string.as_bytes())?;
                }
                Err(err) => {
                    bail!(
                        "{filename} changed, please run `cargo dev generate-cli-reference`:\n{err}"
                    );
                }
            },
        }

        Ok(())
    }
}
