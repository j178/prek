mod git_config;

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;

use anyhow::{Context, Result};
use bstr::ByteSlice;
use clap::ValueEnum;
use itertools::Itertools;
use owo_colors::OwoColorize;
use same_file::is_same_file;

use crate::cli::reporter::HookInitReporter;
use crate::cli::run;
use crate::cli::run::{SelectorSource, Selectors};
use crate::cli::{ExitStatus, HookSelectorArgs, HookType, InitTemplateDirArgs, InstallArgs};
use crate::config::load_config;
use crate::fs::{CWD, Simplified};
use crate::git::git_cmd;
use crate::printer::Printer;
use crate::store::Store;
use crate::workspace::{Error as WorkspaceError, HookInitFilters, Project, Workspace};
use crate::{git, warn_user};

/// The installing executable or a user-provided command prefix, quoted for the shell.
#[derive(Debug, Clone)]
pub(crate) enum HookCommand {
    CurrentExe {
        path: String,
        expansion: &'static str,
    },
    Custom(String),
}

impl FromStr for HookCommand {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        let args = shlex::split(value).context("unbalanced quotes or trailing escape")?;
        if args.first().is_none_or(String::is_empty) {
            anyhow::bail!("command cannot be empty");
        }

        Ok(Self::Custom(shlex::try_join(
            args.iter().map(String::as_str),
        )?))
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum HookScope {
    Global,
    Repo,
    Worktree,
}

impl HookScope {
    fn description(self) -> &'static str {
        match self {
            Self::Global => "this user",
            Self::Repo => "this repository",
            Self::Worktree => "this worktree",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum HookTarget<'a> {
    Scoped(HookScope),
    Directory(&'a Path),
}

impl<'a> HookTarget<'a> {
    pub(crate) fn from_args(scope: Option<HookScope>, git_dir: Option<&'a Path>) -> Result<Self> {
        if let Some(dir) = git_dir {
            return Ok(Self::Directory(dir));
        }
        let scope = match scope {
            Some(scope) => scope,
            None if is_same_file(git::git_dir()?, git::common_dir()?)? => HookScope::Repo,
            None => HookScope::Worktree,
        };
        Ok(Self::Scoped(scope))
    }

    /// A shim written to the shared hooks directory or the one selected by
    /// `core.hooksPath` needs the repository lock and conflict checks, even
    /// when the caller selects that directory with `--git-dir`.
    async fn repository_target(self) -> Self {
        if let Self::Directory(dir) = self {
            let hooks = dir.join("hooks");
            let matches =
                |active: &Path| active == hooks || is_same_file(active, &hooks).unwrap_or(false);
            if git::common_dir().is_ok_and(|common| matches(&common.join("hooks")))
                || git::hooks_dir().await.is_ok_and(matches)
            {
                return Self::Scoped(HookScope::Repo);
            }
        }
        self
    }
}

// Repository and worktree installers can choose different backends for the same
// event. Hold the common lock from the conflict check through publication.
fn lock_installation(target: HookTarget<'_>) -> Result<Option<tempfile::NamedTempFile>> {
    if matches!(
        target,
        HookTarget::Directory(_) | HookTarget::Scoped(HookScope::Global)
    ) {
        return Ok(None);
    }
    let common = git::common_dir()?;
    match tempfile::Builder::new()
        .prefix("prek-install.lock")
        .rand_bytes(0)
        .tempfile_in(common)
    {
        Ok(lock) => Ok(Some(lock)),
        Err(err)
            if matches!(target, HookTarget::Scoped(HookScope::Repo))
                && matches!(
                    err.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
                ) =>
        {
            // A shim may live in a writable hooksPath even when shared Git
            // metadata is read-only. Config installations need the common lock.
            Ok(None)
        }
        Err(err) => Err(err).with_context(|| {
            format!(
                "Failed to lock hook installation at `{}`",
                common.join("prek-install.lock").display()
            )
        }),
    }
}

async fn shim_install_dir(force: bool) -> Result<PathBuf> {
    // Upstream `pre-commit` deliberately refuses to install whenever
    // `git config core.hooksPath` resolves to a non-empty value. It does not
    // distinguish whether that effective value comes from local, worktree,
    // global, or system config. Once Git sees any effective `core.hooksPath`,
    // it stops consulting `.git/hooks` and runs hooks only from that configured
    // directory. If the value is external to this repository, "installing
    // anyway" would mean either writing into a user-managed shared hooks
    // directory or mutating the user's Git config to point back at this repo.
    // Both cross the repository's ownership boundary.
    //
    // In prek, we keep that safety boundary but narrow the refusal to the
    // actual unsafe case. Repo-owned `core.hooksPath` values are safe to honor
    // implicitly when they come from local/worktree scope, including repo
    // config reached through `include.path` / `includeIf`, because those values
    // are part of the repository's own Git setup. For an external value,
    // `--force` deliberately installs into the repository's default hooks
    // directory without touching the shared configured directory. `--git-dir`
    // remains the escape hatch for an explicit target.
    if git::has_external_hooks_path().await? {
        if !force {
            anyhow::bail!(
                concat!(
                    "Refusing to install hooks because `core.hooksPath` is configured outside this repository.\n",
                    "\n{} Git will execute hooks from the configured global/system hooks directory, not from this repository's hooks directory.\n",
                    "\n{} To install into this repository's default hooks directory anyway, rerun with:\n",
                    "  {}\n",
                    "\nOtherwise, remove the global/system setting or move `core.hooksPath` into repo scope:\n",
                    "  {}\n",
                    "  {}\n",
                    "  {}\n",
                ),
                "note:".yellow().bold(),
                "hint:".yellow().bold(),
                "prek install --scope repo --force".cyan(),
                "git config --unset-all --global core.hooksPath".cyan(),
                "git config --unset-all --system core.hooksPath".cyan(),
                "git config --local core.hooksPath <path>".cyan(),
            );
        }

        let hooks_path = git::common_dir()?.join("hooks");
        warn_user!(
            "`core.hooksPath` is configured outside this repository. Installing Git shims to `{}` because `--force` was used.",
            hooks_path.user_display().cyan()
        );
        return Ok(hooks_path);
    }
    Ok(git::hooks_dir().await?.to_path_buf())
}

/// Choose the repository installation method per event. An existing shim can
/// have a `.legacy` script that runs before prek. An existing config hook stays
/// in Git config even on older Git, since adding a shim would run prek twice
/// when a newer Git client next handles that event.
pub(crate) async fn install(
    store: &Store,
    project_dir: &Path,
    config: Option<PathBuf>,
    args: InstallArgs,
    refresh: bool,
    printer: Printer,
) -> Result<ExitStatus> {
    let target = HookTarget::from_args(args.scope, args.git_dir.as_deref())?;
    let global = matches!(target, HookTarget::Scoped(HookScope::Global));
    let (project, config) = if global {
        if !git_config::supported() {
            anyhow::bail!("Global hooks require Git 2.54 or later");
        }
        if args.prepare_hooks {
            git::root().context("Preparing hook environments requires a Git working tree")?;
        }
        // A global launcher runs in other repositories. Only an explicit config
        // may bind it to a path in the installer's current directory.
        (None, config.map(std::path::absolute).transpose()?)
    } else {
        let project = match Project::discover(config.as_deref(), project_dir) {
            Ok(project) => Some(project),
            Err(err) => {
                if let WorkspaceError::Config(err) = &err {
                    err.warn_parse_error();
                }
                None
            }
        };
        (project, config)
    };
    let hook_types = get_hook_types(args.hook_types, project.as_ref(), config.as_deref(), target);

    let selector_root = if global {
        Some(project_dir)
    } else {
        project.as_ref().map(Project::path)
    };
    let HookSelectorArgs { includes, skips } = &args.selectors;
    let selectors = if let Some(root) = selector_root {
        Some(Selectors::load(includes, skips, root)?)
    } else if !includes.is_empty() || !skips.is_empty() {
        anyhow::bail!("Cannot use `--include` or `--skip` outside of a git repository");
    } else {
        None
    };

    let invocation = HookInvocation::new(
        project.as_ref(),
        config.as_deref(),
        selectors.as_ref(),
        args.hook_command,
        args.allow_missing_config,
        match target {
            HookTarget::Scoped(HookScope::Global) => "prek install --scope global",
            HookTarget::Scoped(HookScope::Repo) => "prek install --scope repo",
            HookTarget::Scoped(HookScope::Worktree) => "prek install --scope worktree",
            HookTarget::Directory(_) => "prek install",
        },
    )?;

    let repository_target = target.repository_target().await;
    let lock = lock_installation(repository_target)?;
    let mut shims = Vec::new();
    let mut configured = Vec::new();
    let hooks_path = match target {
        HookTarget::Directory(dir) => {
            shims = hook_types;
            Some(dir.join("hooks"))
        }
        HookTarget::Scoped(HookScope::Global) => {
            configured = hook_types;
            None
        }
        HookTarget::Scoped(HookScope::Worktree) => {
            git::root()?;
            if !git_config::supported() {
                anyhow::bail!(
                    "Worktree-scoped hooks require Git 2.54 or later. To install for all worktrees, run `prek install --scope repo`."
                );
            }
            configured = hook_types;
            None
        }
        HookTarget::Scoped(HookScope::Repo) => {
            let active = git::effective_hooks_dir()?;
            let supports_config = git_config::supported();
            let registered = git_config::repo_hooks().await?;
            for event in hook_types {
                if Shim::read(&active.join(event.as_ref()), false)?.is_some()
                    || (!supports_config && !registered.contains(event.as_ref().as_bytes()))
                {
                    shims.push(event);
                } else {
                    configured.push(event);
                }
            }
            if shims.is_empty() {
                None
            } else {
                Some(shim_install_dir(args.force).await?)
            }
        }
    };
    if let Some(path) = &hooks_path
        && matches!(repository_target, HookTarget::Scoped(HookScope::Repo))
    {
        git_config::check_shim_install(path, &shims).await?;
    }
    if let HookTarget::Scoped(scope) = target
        && !configured.is_empty()
    {
        if matches!(scope, HookScope::Repo) && lock.is_none() {
            anyhow::bail!("Cannot register hooks in read-only Git configuration");
        }
        git_config::install(scope, &configured, &invocation, printer).await?;
    }
    if let Some(hooks_path) = hooks_path {
        fs_err::create_dir_all(&hooks_path)?;
        let mode = git::shared_repository_file_mode(0o755)
            .await
            .unwrap_or(0o755);
        for event in shims {
            install_hook_script(&invocation, event, &hooks_path, args.force, mode, printer).await?;
        }
    }

    drop(lock);

    if args.prepare_hooks {
        prepare_hooks(store, config, args.selectors, refresh, printer).await?;
    }

    Ok(ExitStatus::Success)
}

pub(crate) async fn prepare_hooks(
    store: &Store,
    config: Option<PathBuf>,
    args: HookSelectorArgs,
    refresh: bool,
    printer: Printer,
) -> Result<ExitStatus> {
    let workspace_root = Workspace::find_root(config.as_deref(), &CWD)?;
    let selectors = Selectors::load(&args.includes, &args.skips, &workspace_root)?;
    let workspace = Workspace::discover(store, workspace_root, config, Some(&selectors), refresh)?;

    let reporter = HookInitReporter::new(printer);
    let write_guard = store.write_lock().await?;

    let hooks = workspace
        .init_hooks(
            &write_guard,
            HookInitFilters::new(Some(&selectors), None),
            Some(&reporter),
        )
        .await
        .context("Failed to init hooks")?;
    let filtered_hooks: Vec<_> = hooks
        .into_iter()
        .filter(|h| selectors.matches_hook(h))
        .map(Arc::new)
        .collect();

    run::install_hooks(filtered_hooks, &write_guard, printer).await?;

    Ok(ExitStatus::Success)
}

fn get_hook_types(
    hook_types: Vec<HookType>,
    project: Option<&Project>,
    config: Option<&Path>,
    target: HookTarget<'_>,
) -> Vec<HookType> {
    let hook_types = if !hook_types.is_empty() {
        hook_types
    } else if let Some(project) = project {
        project
            .config()
            .default_install_hook_types
            .clone()
            .unwrap_or_default()
    } else {
        // Default events for a global registration apply in every repository.
        // Only take them from a config the user explicitly chose.
        let path = match (config, target) {
            (Some(config), _) => Some(config.to_path_buf()),
            (None, HookTarget::Scoped(HookScope::Global)) => None,
            (None, _) => Project::find_config(&CWD),
        };
        if let Some(path) = path {
            match load_config(&path) {
                Ok(cfg) => cfg.default_install_hook_types.unwrap_or_default(),
                Err(err) => {
                    err.warn_parse_error();
                    vec![]
                }
            }
        } else {
            vec![]
        }
    };
    if hook_types.is_empty() {
        vec![HookType::PreCommit]
    } else {
        hook_types.into_iter().unique().collect()
    }
}

struct HookInvocation {
    command: HookCommand,
    selectors: Vec<String>,
    options: Vec<String>,
    hint: String,
}

async fn install_hook_script(
    hook: &HookInvocation,
    event: HookType,
    hooks_path: &Path,
    overwrite: bool,
    hook_mode: u32,
    printer: Printer,
) -> Result<()> {
    let hook_path = hooks_path.join(event.as_ref());
    let legacy_path = hook_path.with_added_extension("legacy");

    if hook_path.try_exists()? {
        if overwrite {
            writeln!(
                printer.stdout(),
                "Overwriting existing hook at `{}`",
                hook_path.user_display().cyan()
            )?;
        } else if Shim::read(&hook_path, false)?.is_none() {
            crate::fs::rename_with_retry(&hook_path, &legacy_path).await?;
            writeln!(
                printer.stdout(),
                "Hook already exists at `{}`, moved it to `{}`",
                hook_path.user_display().cyan(),
                legacy_path.user_display().yellow()
            )?;
        }
    }

    if legacy_path.try_exists()? {
        if overwrite {
            // Remove existing legacy script too if we're overwriting.
            fs_err::remove_file(&legacy_path)?;
        } else {
            writeln!(
                printer.stdout(),
                "Migration mode: prek will also run legacy hook `{}`. Use `--force` to remove legacy hooks.",
                legacy_path.user_display().yellow()
            )?;
        }
    }

    fs_err::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&hook_path)?
        .write_all(hook.shim(event).as_bytes())?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let mut perms = hook_path.metadata()?.permissions();
        perms.set_mode(hook_mode);
        fs_err::set_permissions(&hook_path, perms)?;
    }

    // Unused on non-Unix platforms
    #[cfg(not(unix))]
    let _ = hook_mode;

    writeln!(
        printer.stdout(),
        "Installed Git hook at `{}`{}",
        hook_path.user_display().cyan(),
        hook.hint
    )?;

    Ok(())
}

impl HookInvocation {
    fn new(
        project: Option<&Project>,
        config: Option<&Path>,
        selectors: Option<&Selectors>,
        hook_command: Option<HookCommand>,
        skip_on_missing_config: bool,
        install_command: &str,
    ) -> Result<Self> {
        let mut selector_args = Vec::new();

        // Save command-line selectors in the launcher. Each hook invocation
        // reads skip variables from its own environment.
        if let Some(selectors) = selectors {
            for include in selectors.includes() {
                selector_args.push(shlex::try_quote(&include.as_normalized_flag())?.into_owned());
            }

            if let Some(env_var) = selectors.skips().iter().find_map(|skip| {
                if let SelectorSource::EnvVar(var) = skip.source() {
                    Some(var)
                } else {
                    None
                }
            }) {
                warn_user!(
                    "Skip selectors from environment variables `{}` are ignored during installing hooks.",
                    env_var.cyan()
                );
            }

            for skip in selectors.skips() {
                if let SelectorSource::CliFlag(flag) = skip.source() {
                    selector_args.push(format!("{flag}={}", shlex::try_quote(&skip.to_string())?));
                }
            }
        }

        let mut options = Vec::new();
        let mut hint = String::new();

        // An explicit config pins the file the hook reads. For a discovered
        // subproject, record its directory relative to the Git root so the hook
        // can discover the corresponding project in whichever checkout runs it.
        if let Some(config) = config {
            options.push(format!(
                "--config={}",
                shlex::try_quote(&config.display().to_string())?
            ));

            write!(hint, " with specified config `{}`", config.display().cyan())?;
        } else if let Some(project) = project {
            let git_root = git::root()?;
            let project_path = project.path();
            let relative_path = project_path.strip_prefix(git_root).unwrap_or(project_path);
            if !relative_path.is_empty() {
                options.push(format!(
                    "--cd={}",
                    shlex::try_quote(&relative_path.display().to_string())?
                ));
            }

            // Show workspace path if it's not the root project.
            if project_path != git_root {
                writeln!(hint, " for workspace `{}`", project_path.display().cyan())?;
                write!(
                    hint,
                    "\n{} Run `{install_command}` from `{}` to include all projects in this checkout.",
                    "hint:".bold().yellow(),
                    git_root.display().cyan()
                )?;
            }
        }

        if skip_on_missing_config {
            options.push("--skip-on-missing-config".to_string());
        }

        let command = if let Some(command) = hook_command {
            command
        } else {
            let path = std::env::current_exe()?.simplified_display().to_string();
            let quoted = shlex::try_quote(&path)?;
            // PREK holds either this path or the bare word `prek`. A path that shlex
            // leaves bare can also be expanded without field splitting or globbing.
            let expansion = if quoted == path {
                "$PREK"
            } else {
                r#""$PREK""#
            };
            HookCommand::CurrentExe {
                path: quoted.into_owned(),
                expansion,
            }
        };
        Ok(Self {
            command,
            selectors: selector_args,
            options,
            hint,
        })
    }

    fn args(&self, event: HookType) -> String {
        let hook_type = format!("--hook-type={event}");
        self.selectors
            .iter()
            .chain([&hook_type])
            .chain(&self.options)
            .join(" ")
    }

    fn shim(&self, event: HookType) -> String {
        let (setup, command) = match &self.command {
            HookCommand::CurrentExe { path, .. } => (
                indoc::formatdoc! {r#"
                    PREK={path}

                    # Check if the full path to prek is executable, otherwise fallback to PATH
                    if [ ! -x "$PREK" ]; then
                        PREK="prek"
                    fi
                "#},
                r#""$PREK""#,
            ),
            HookCommand::Custom(command) => (String::new(), command.as_str()),
        };
        indoc::formatdoc! {r#"
        #!/bin/sh
        # File generated by prek: https://github.com/j178/prek
        # ID: {SCRIPT_ID}

        HERE="$(cd "$(dirname "$0")" && pwd)"
        {setup}
        exec {command} hook-impl --hook-dir="$HERE" --script-version={CUR_SCRIPT_VERSION} {args} -- "$@"

        "#,
            args = self.args(event),
        }
    }

    fn config_command(&self, event: HookType, scope: HookScope) -> String {
        let launcher = match &self.command {
            HookCommand::CurrentExe { path, expansion } => {
                format!("PREK={path}; [ -x {expansion} ] || PREK=prek; exec {expansion}")
            }
            HookCommand::Custom(command) => format!("exec {command}"),
        };
        let global = match scope {
            HookScope::Global => " --from-global",
            HookScope::Repo | HookScope::Worktree => "",
        };
        format!("{launcher} hook-impl {}{global} --", self.args(event))
    }
}

/// The version of the hook script. Increment this when the script changes in a way that
/// requires re-installation.
pub(crate) static CUR_SCRIPT_VERSION: usize = 4;

const SCRIPT_ID: &str = "182c10f181da4464a3eec51b83331688";

// Current and historical hook IDs recognized by pre-commit:
// https://github.com/pre-commit/pre-commit/blob/main/pre_commit/commands/install_uninstall.py
const PRE_COMMIT_SCRIPT_IDS: &[&str] = &[
    "138fd403232d2ddd5efb44317e38bf03",
    "4d9958c90bc262f47553e2c073f14cfe",
    "d8ee923c46731b42cd95cc869add4062",
    "49fd668cb42069aa1b6048464be5d395",
    "79f09a650522a87b0da915d0d983b2de",
    "e358c9dae00eac5d06b38dfdb1e33a8c",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shim {
    Prek,
    PreCommit,
}

impl Shim {
    fn read(path: &Path, executable_only: bool) -> Result<Option<Self>> {
        let metadata = match fs_err::metadata(path) {
            Ok(metadata) => metadata,
            Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                return Ok(None);
            }
            Err(err) => return Err(err.into()),
        };
        if !metadata.is_file() {
            return Ok(None);
        }
        #[cfg(unix)]
        if executable_only && !crate::fs::has_executable_bit(&metadata) {
            return Ok(None);
        }
        #[cfg(not(unix))]
        let _ = executable_only;
        // Other tools may install binary hooks. The generators put their IDs in the header.
        let mut reader = BufReader::new(fs_err::File::open(path)?);
        let header = reader.fill_buf()?;
        if header.contains_str(SCRIPT_ID) {
            Ok(Some(Self::Prek))
        } else if PRE_COMMIT_SCRIPT_IDS
            .iter()
            .any(|id| header.contains_str(id))
        {
            Ok(Some(Self::PreCommit))
        } else {
            Ok(None)
        }
    }
}

pub(super) fn has_active_shim(event: HookType) -> Result<bool> {
    Ok(Shim::read(&git::effective_hooks_dir()?.join(event.as_ref()), true)?.is_some())
}

async fn shim_uninstall_dir() -> Result<PathBuf> {
    if git::has_external_hooks_path().await? {
        anyhow::bail!(
            concat!(
                "Refusing to uninstall hooks because `core.hooksPath` is configured outside this repository.\n",
                "\n{} Git will execute hooks from the configured global/system hooks directory, not from this repository's hooks directory.\n",
                "\n{} Remove the global/system setting, or move `core.hooksPath` into repo scope for this repository instead.\n",
                "  {}\n",
                "  {}\n",
                "  {}\n",
            ),
            "note:".yellow().bold(),
            "hint:".yellow().bold(),
            "git config --unset-all --global core.hooksPath".cyan(),
            "git config --unset-all --system core.hooksPath".cyan(),
            "git config --local core.hooksPath <path>".cyan(),
        );
    }
    Ok(git::hooks_dir().await?.to_path_buf())
}

pub(crate) async fn uninstall(
    config: Option<PathBuf>,
    hook_types: Vec<HookType>,
    all: bool,
    printer: Printer,
    target: HookTarget<'_>,
) -> Result<ExitStatus> {
    let project = match target {
        HookTarget::Scoped(HookScope::Global) => None,
        _ => Project::discover(config.as_deref(), &CWD).ok(),
    };
    let types: Vec<HookType> = if all {
        HookType::value_variants().to_vec()
    } else {
        get_hook_types(hook_types, project.as_ref(), config.as_deref(), target)
    };

    let lock = lock_installation(target.repository_target().await)?;
    if let HookTarget::Scoped(scope @ (HookScope::Global | HookScope::Worktree)) = target {
        git_config::uninstall(scope, &types, printer).await?;
        return Ok(ExitStatus::Success);
    }
    let with_config = matches!(target, HookTarget::Scoped(HookScope::Repo))
        && !git_config::repo_hooks().await?.is_empty();
    let shims = if with_config {
        let mut shims = Vec::new();
        // Repositories can have both config hooks and shims, including a prek
        // shim that another installer moved to `<event>.legacy`. If the hooks
        // directory is configured only outside this repository, leave it alone
        // because its shims may serve other repositories.
        if !git::has_external_hooks_path().await? {
            let active = git::effective_hooks_dir()?;
            for &event in &types {
                let path = active.join(event.as_ref());
                if Shim::read(&path, false)? == Some(Shim::Prek)
                    || Shim::read(&path.with_added_extension("legacy"), false)? == Some(Shim::Prek)
                {
                    shims.push(event);
                }
            }
        }
        shims
    } else {
        types.clone()
    };
    let hooks_path = if shims.is_empty() {
        None
    } else if let HookTarget::Directory(dir) = target {
        Some(dir.join("hooks"))
    } else {
        Some(shim_uninstall_dir().await?)
    };
    if with_config {
        if lock.is_none() {
            anyhow::bail!("Cannot unregister hooks from read-only Git configuration");
        }
        git_config::uninstall(HookScope::Repo, &types, printer).await?;
    }
    let Some(hooks_path) = hooks_path else {
        return Ok(ExitStatus::Success);
    };

    for hook_type in shims {
        let hook_path = hooks_path.join(hook_type.as_ref());
        let legacy_path = hook_path.with_added_extension("legacy");

        if Shim::read(&legacy_path, false)? == Some(Shim::Prek) {
            fs_err::remove_file(&legacy_path)?;
            writeln!(
                printer.stderr(),
                "Found legacy hook at `{}`, removing it.",
                legacy_path.user_display().cyan()
            )?;
        }

        if Shim::read(&hook_path, false)? != Some(Shim::Prek) {
            if !all {
                let reason = if hook_path.try_exists()? {
                    "is not managed by prek"
                } else {
                    "does not exist"
                };
                writeln!(
                    printer.stderr(),
                    "`{}` {reason}, skipping.",
                    hook_path.user_display().cyan()
                )?;
            }
            continue;
        }

        fs_err::remove_file(&hook_path)?;
        writeln!(
            printer.stdout(),
            "Uninstalled `{}`",
            hook_type.as_ref().cyan()
        )?;

        if legacy_path.try_exists()? {
            crate::fs::rename_with_retry(&legacy_path, &hook_path).await?;
            writeln!(
                printer.stdout(),
                "Restored `{}` to `{}`",
                legacy_path.user_display().cyan(),
                hook_path.user_display().cyan()
            )?;
        }
    }

    Ok(ExitStatus::Success)
}

pub(crate) async fn init_template_dir(
    store: &Store,
    config: Option<PathBuf>,
    args: InitTemplateDirArgs,
    refresh: bool,
    printer: Printer,
) -> Result<ExitStatus> {
    let directory = args.directory;
    let install_args = InstallArgs {
        git_dir: Some(directory.clone()),
        hook_types: args.hook_types,
        hook_command: args.hook_command,
        force: true,
        allow_missing_config: !args.no_allow_missing_config,
        ..InstallArgs::default()
    };
    install(store, &CWD, config, install_args, refresh, printer).await?;

    let output = git_cmd()?
        .arg("config")
        .arg("init.templateDir")
        .check(false)
        .output()
        .await?;
    let template_dir = String::from_utf8_lossy(output.stdout.trim_ascii()).to_string();

    if template_dir.is_empty() || !is_same_file(&directory, &template_dir)? {
        warn_user!(
            "`init.templateDir` does not point to the target directory. Run `{}` to set it",
            format!(
                "git config --global init.templateDir '{}'",
                directory.display()
            )
            .cyan()
        );
    }

    Ok(ExitStatus::Success)
}
