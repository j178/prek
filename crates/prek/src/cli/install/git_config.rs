use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use bstr::ByteSlice;
use itertools::Itertools;
use owo_colors::OwoColorize;
use prek_consts::env_vars::EnvVars;
use tempfile::{Builder, TempPath};

use super::{HookInvocation, HookScope, Shim};
use crate::cli::HookType;
use crate::fs::{CWD, Simplified, path_from_bytes};
use crate::git::{self, GitCommandExt};
use crate::printer::Printer;
use crate::process::Cmd;

const REPO_INCLUDE: &str = "prek-repo-hooks.config";
const WORKTREE_INCLUDE: &str = "prek-worktree-hooks.config";
const GLOBAL_EXTENSION: &str = "prek-hooks.config";

pub(super) fn supported() -> bool {
    git::GIT_VERSION
        .as_ref()
        .is_some_and(|version| (version.major, version.minor) >= (2, 54))
}

pub(super) fn repo_file() -> Result<PathBuf> {
    Ok(git::common_dir()?.join(REPO_INCLUDE))
}

/// Follow Git's global write location, including an explicit `GIT_CONFIG_GLOBAL`.
async fn global_config() -> Result<&'static Path> {
    static CONFIG: tokio::sync::OnceCell<PathBuf> = tokio::sync::OnceCell::const_new();
    let path = CONFIG
        .get_or_try_init(|| async {
            if let Some(path) = EnvVars::GIT_CONFIG_GLOBAL.os_str() {
                return Ok::<_, anyhow::Error>(std::path::absolute(path)?);
            }
            let out = git::git_cmd()?
                .args(["var", "GIT_CONFIG_GLOBAL"])
                .output()
                .await?;
            // Git lists the XDG config before ~/.gitconfig. It writes to ~/.gitconfig
            // unless only the XDG config exists. Keep an existing installation in
            // its original file if the user later creates a second global config.
            let paths = out
                .stdout
                .lines()
                .rev()
                .map(path_from_bytes)
                .collect::<Result<Vec<_>, _>>()?;
            let selected = paths
                .iter()
                .find(|p| p.with_added_extension(GLOBAL_EXTENSION).is_file())
                .or_else(|| paths.iter().find(|p| p.exists()))
                .or_else(|| paths.first())
                .context("Git did not report a global configuration file")?;
            Ok(CWD.join(selected))
        })
        .await?;
    Ok(path)
}

pub(super) async fn registered(file: &Path, event: HookType) -> Result<bool> {
    Ok(file.try_exists()?
        && value(file, &format!("hook.prek-managed-{event}.event"), false)
            .await?
            .is_some())
}

pub(super) async fn install(
    scope: HookScope,
    hooks: &[HookInvocation],
    printer: Printer,
) -> Result<()> {
    let events = hooks.iter().map(|hook| hook.hook_type).collect::<Vec<_>>();
    match scope {
        HookScope::Global => check_names(&CWD, &events, None).await?,
        HookScope::Repo => {
            for checkout in checkouts().await? {
                check_checkout(&checkout, scope, &events).await?;
            }
        }
        HookScope::Worktree => {
            check_checkout(git::root()?, scope, &events).await?;
            enable_worktree_config(git::common_dir()?).await?;
        }
    }
    let changes = hooks
        .iter()
        .map(|hook| (hook.hook_type, Some(hook.config_command(scope))))
        .collect::<Vec<_>>();
    update(scope, &changes).await?;
    for hook in hooks {
        writeln!(
            printer.stdout(),
            "Registered `{}` for {}{}",
            hook.hook_type.as_ref().cyan(),
            scope.description(),
            hook.hint
        )?;
    }
    Ok(())
}

async fn check_checkout(checkout: &Path, scope: HookScope, events: &[HookType]) -> Result<()> {
    let hooks_dir = git_path(checkout, &["--git-path", "hooks"]).await?;
    for event in events {
        let path = hooks_dir.join(event.as_ref());
        if let Some(shim) = Shim::read(&path, true)? {
            let uninstall = match shim {
                Shim::Prek => format!("prek uninstall --scope repo --hook-type {event}"),
                Shim::PreCommit => format!("pre-commit uninstall --hook-type {event}"),
            };
            bail!(
                "Git already runs a shim at `{}`. To register `{event}` for {}, first remove the existing shim with `{uninstall}` in the checkout that owns it.",
                path.user_display(),
                scope.description()
            );
        }
    }
    let private_file = git_path(checkout, &["--absolute-git-dir"])
        .await?
        .join(WORKTREE_INCLUDE);
    check_names(checkout, events, Some((&repo_file()?, &private_file))).await
}

pub(super) async fn uninstall(
    scope: HookScope,
    events: &[HookType],
    printer: Printer,
) -> Result<()> {
    if let HookScope::Worktree = scope {
        git::root()?;
    }
    let changes = events
        .iter()
        .map(|&event| (event, None))
        .collect::<Vec<_>>();
    for event in update(scope, &changes).await? {
        writeln!(
            printer.stdout(),
            "Unregistered `{}` from {}",
            event.as_ref().cyan(),
            scope.description()
        )?;
    }
    Ok(())
}

pub(super) async fn check_shim_install(hooks_dir: &Path, hooks: &[HookInvocation]) -> Result<()> {
    let common = git::common_dir()?;
    if let Some(event) = registered_event(&common.join(REPO_INCLUDE), hooks).await? {
        bail!(
            "`{event}` is already registered in Git config. Run `prek uninstall --scope repo --hook-type {event}` before installing a shim."
        );
    }

    // A script installed in the shared directory also runs in other worktrees.
    // Repositories with no private registrations don't need per-checkout Git lookups.
    if !admin_dirs(common)?
        .iter()
        .any(|dir| dir.join(WORKTREE_INCLUDE).is_file())
    {
        return Ok(());
    }
    for checkout in checkouts().await? {
        let dir = git_path(&checkout, &["--absolute-git-dir"]).await?;
        if let Some(event) = registered_event(&dir.join(WORKTREE_INCLUDE), hooks).await? {
            let active = git_path(&checkout, &["--git-path", "hooks"]).await?;
            if active == hooks_dir || same_file::is_same_file(&active, hooks_dir).unwrap_or(false) {
                bail!(
                    "`{event}` is already registered for the worktree at `{}`. Run `prek uninstall --scope worktree --hook-type {event}` there before installing a shim in its hooks directory.",
                    checkout.user_display()
                );
            }
        }
    }
    Ok(())
}

async fn registered_event(file: &Path, hooks: &[HookInvocation]) -> Result<Option<HookType>> {
    for hook in hooks {
        if registered(file, hook.hook_type).await? {
            return Ok(Some(hook.hook_type));
        }
    }
    Ok(None)
}

fn git_at(dir: &Path) -> Result<Cmd> {
    let mut cmd = git::git_cmd()?;
    cmd.sanitize_git_repo_env().current_dir(dir);
    Ok(cmd)
}

async fn git_path(checkout: &Path, args: &[&str]) -> Result<PathBuf> {
    let out = git_at(checkout)?
        .arg("rev-parse")
        .args(args)
        .output()
        .await?
        .stdout;
    Ok(checkout.join(path_from_bytes(out.strip_suffix(b"\n").unwrap_or(&out))?))
}

/// A repository registration affects each checkout, including ones with their own `core.hooksPath`.
async fn checkouts() -> Result<Vec<PathBuf>> {
    let output = git::git_cmd()?
        .args(["worktree", "list", "--porcelain", "-z"])
        .output()
        .await?;
    let mut roots = Vec::new();
    for record in output.stdout.split_str(b"\0\0") {
        let mut fields = record.split(|&byte| byte == 0);
        if let Some(path) = fields
            .next()
            .and_then(|field| field.strip_prefix(b"worktree "))
            && !fields.any(|field| field.starts_with(b"prunable"))
        {
            let path = path_from_bytes(path)?;
            if path.is_dir() {
                roots.push(path);
            }
        }
    }
    Ok(roots)
}

/// Git merges same-named hooks across config files. A user-defined event or command
/// under one of our names would change what runs for that user's other events.
async fn check_names(
    checkout: &Path,
    events: &[HookType],
    local_files: Option<(&Path, &Path)>,
) -> Result<()> {
    let mut cmd = git_at(checkout)?;
    cmd.args([
        "config",
        "--null",
        "--show-origin",
        "--show-scope",
        "--name-only",
        "--get-regexp",
        &format!(r"^hook\.prek-managed-({})\.", events.iter().join("|")),
    ])
    .check(false);
    let out = cmd.output().await?;
    if out.status.code() == Some(1) {
        return Ok(());
    }
    let data = cmd.check_output(out)?.stdout;
    for (scope, origin, key) in data.split(|&b| b == 0).tuples() {
        // Git lets users disable an inherited hook by setting its `enabled` key.
        if key.ends_with(b".enabled") {
            continue;
        }
        if local_files.is_none() && !matches!(scope, b"system" | b"global") {
            continue;
        }
        if let Some(path) = origin.strip_prefix(b"file:") {
            let path = checkout.join(path_from_bytes(path)?);
            let is_source = |owned: &Path| same_file::is_same_file(&path, owned).unwrap_or(false);
            if match (scope, local_files) {
                (b"global", _) => is_source(
                    &global_config()
                        .await?
                        .with_added_extension(GLOBAL_EXTENSION),
                ),
                (b"local", Some((repo, _))) => is_source(repo),
                (b"worktree", Some((_, private))) => is_source(private),
                _ => false,
            } {
                continue;
            }
        }
        bail!(
            "Git setting `{}` in `{}` already uses a hook name reserved by prek.",
            String::from_utf8_lossy(key),
            String::from_utf8_lossy(origin)
        );
    }
    Ok(())
}

fn config(file: &Path) -> Result<Cmd> {
    let mut cmd = git::git_cmd()?;
    cmd.arg("config").arg("--file").arg(file);
    Ok(cmd)
}

async fn value(file: &Path, key: &str, boolean: bool) -> Result<Option<Vec<u8>>> {
    let mut cmd = config(file)?;
    if boolean {
        cmd.arg("--bool");
    }
    cmd.args(["--null", "--get", key]).check(false);
    let out = cmd.output().await?;
    if out.status.code() == Some(1) {
        return Ok(None);
    }
    let mut data = cmd.check_output(out)?.stdout;
    data.pop(); // --null terminates each value, including an empty one.
    Ok(Some(data))
}

/// Git's config writer uses the same lock name. Publish every requested event in
/// one rename so a Git operation cannot see an event with a missing command.
fn lock_config(file: &Path, mode_from: Option<&Path>) -> Result<TempPath> {
    let lock = Builder::new()
        .prefix(file.file_name().context("Missing Git config filename")?)
        .suffix(".lock")
        .rand_bytes(0)
        .tempfile_in(file.parent().context("Missing Git config directory")?)?
        .into_temp_path();
    if file.try_exists()? {
        fs_err::copy(file, &lock)?;
    } else if let Some(source) = mode_from {
        fs_err::set_permissions(&lock, fs_err::metadata(source)?.permissions())?;
    }
    Ok(lock)
}

fn admin_dirs(common: &Path) -> Result<Vec<PathBuf>> {
    let mut dirs = vec![common.to_owned()];
    let linked = common.join("worktrees");
    if linked.try_exists()? {
        for entry in fs_err::read_dir(linked)? {
            let path = entry?.path();
            if path.is_dir() {
                dirs.push(path);
            }
        }
    }
    Ok(dirs)
}

async fn enable_worktree_config(common: &Path) -> Result<()> {
    let file = dunce::canonicalize(common.join("config"))?;
    let extension = "extensions.worktreeConfig";
    if value(&file, extension, true).await?.as_deref() == Some(b"true") {
        return Ok(());
    }
    let draft = lock_config(&file, None)?;
    if value(&draft, extension, true).await?.as_deref() == Some(b"true") {
        return Ok(());
    }

    // Without the extension, Git applies these common settings only to the main
    // worktree. Publish their removal together with enabling the extension so a
    // linked checkout can never see the main checkout's path or become bare.
    let bare = value(&draft, "core.bare", true).await?.as_deref() == Some(b"true");
    let worktree = value(&draft, "core.worktree", false).await?;
    check_inactive_configs(common, bare, worktree.as_deref()).await?;
    config(&draft)?
        .args(["--replace-all", extension, "true"])
        .output()
        .await?;
    if bare || worktree.is_some() {
        let main = common.join("config.worktree");
        let main_draft = lock_config(&main, Some(&file))?;
        if bare {
            config(&main_draft)?
                .args(["--replace-all", "core.bare", "true"])
                .output()
                .await?;
            config(&draft)?
                .args(["--unset-all", "core.bare"])
                .output()
                .await?;
        }
        if let Some(path) = worktree {
            config(&main_draft)?
                .args(["--replace-all", "core.worktree"])
                .arg(path_from_bytes(&path)?)
                .output()
                .await?;
            config(&draft)?
                .args(["--unset-all", "core.worktree"])
                .output()
                .await?;
        }
        main_draft.persist(&main)?;
    }
    draft.persist(file)?;
    Ok(())
}

/// Enabling the extension activates config.worktree in every checkout. A
/// previous installation or a user may have left dormant settings there.
async fn check_inactive_configs(common: &Path, bare: bool, worktree: Option<&[u8]>) -> Result<()> {
    for dir in admin_dirs(common)? {
        let file = dir.join("config.worktree");
        if !file.try_exists()? {
            continue;
        }
        let settings = config(&file)?
            .args(["--null", "--list"])
            .output()
            .await?
            .stdout;
        for entry in settings.split(|&b| b == 0).filter(|s| !s.is_empty()) {
            // A retry may find the main-only values we prepared for migration.
            if dir == common
                && ((bare && entry == b"core.bare\ntrue")
                    || entry
                        .strip_prefix(b"core.worktree\n")
                        .is_some_and(|path| Some(path) == worktree))
            {
                continue;
            }
            bail!(
                "Enabling worktree configuration would activate existing settings in `{}`. Review that file and enable `extensions.worktreeConfig` before retrying.",
                file.user_display()
            );
        }
    }
    Ok(())
}

async fn update_event(file: &Path, event: HookType, command: Option<&str>) -> Result<bool> {
    let section = format!("hook.prek-managed-{event}");
    let key = format!("{section}.event");
    if let Some(command) = command {
        config(file)?
            .args(["--replace-all", &key, event.as_ref()])
            .output()
            .await?;
        // During `git worktree add`, Git may run the source worktree's
        // `post-checkout` command in the new worktree.
        config(file)?
            .args(["--replace-all", &format!("{section}.command"), command])
            .output()
            .await?;
    } else if value(file, &key, false).await?.is_some() {
        config(file)?
            .args(["--remove-section", &section])
            .output()
            .await?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

async fn remove_include(parent: &Path, include: &OsStr) -> Result<()> {
    let mut cmd = config(parent)?;
    cmd.args(["--fixed-value", "--unset-all", "include.path"])
        .arg(include)
        .check(false);
    let out = cmd.output().await?;
    if out.status.code() != Some(5) {
        cmd.check_output(out)?;
    }
    Ok(())
}

async fn update(scope: HookScope, changes: &[(HookType, Option<String>)]) -> Result<Vec<HookType>> {
    let (parent, file) = match scope {
        HookScope::Global => {
            let parent = global_config().await?;
            if parent.try_exists()? && !parent.is_file() {
                bail!(
                    "Global Git configuration `{}` is not a regular file",
                    parent.user_display()
                );
            }
            (
                parent.to_owned(),
                parent.with_added_extension(GLOBAL_EXTENSION),
            )
        }
        HookScope::Repo => (git::common_dir()?.join("config"), repo_file()?),
        HookScope::Worktree => {
            let dir = git::git_dir()?;
            (dir.join("config.worktree"), dir.join(WORKTREE_INCLUDE))
        }
    };
    // Git copies config.worktree during worktree add. Relative includes resolve
    // against each config file, so a new checkout starts without private overrides.
    let include = file
        .file_name()
        .context("Missing Git hook config filename")?;
    let installing = changes.iter().any(|(_, cmd)| cmd.is_some());
    if !installing
        && !file.try_exists()?
        && (matches!(scope, HookScope::Repo) || !parent.try_exists()?)
    {
        return Ok(Vec::new());
    }
    let mode_from = match scope {
        HookScope::Global => None,
        HookScope::Repo | HookScope::Worktree => Some(git::common_dir()?.join("config")),
    };
    let draft = lock_config(&file, mode_from.as_deref())?;
    if !installing && !file.try_exists()? {
        // A copied worktree config or an interrupted install can leave just the
        // include. Hold the same lock as install while removing it.
        remove_include(&parent, include).await?;
        return Ok(Vec::new());
    }
    let mut changed = Vec::new();
    for (event, command) in changes {
        if update_event(&draft, *event, command.as_deref()).await? {
            changed.push(*event);
        }
    }
    if changed.is_empty() {
        return Ok(changed);
    }

    if config(&draft)?
        .arg("--list")
        .output()
        .await?
        .stdout
        .is_empty()
    {
        remove_include(&parent, include).await?;
        fs_err::remove_file(file)?;
    } else {
        if installing {
            config(&parent)?
                .args(["--fixed-value", "--replace-all", "include.path"])
                .arg(include)
                .arg(include)
                .output()
                .await?;
        }
        draft.persist(file)?;
    }
    Ok(changed)
}
