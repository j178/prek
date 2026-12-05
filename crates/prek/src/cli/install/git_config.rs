use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use itertools::Itertools;
use owo_colors::OwoColorize;
use tempfile::{Builder, TempPath};

use super::{HookInvocation, Shim};
use crate::cli::HookType;
use crate::fs::{Simplified, path_from_bytes};
use crate::git::{self, GitCommandExt};
use crate::printer::Printer;
use crate::process::Cmd;

const REPO_INCLUDE: &str = "prek-repo-hooks.config";

pub(super) fn supported() -> bool {
    git::GIT_VERSION
        .as_ref()
        .is_some_and(|version| (version.major, version.minor) >= (2, 54))
}

pub(super) fn repo_file() -> Result<PathBuf> {
    Ok(git::common_dir()?.join(REPO_INCLUDE))
}

pub(super) async fn registered(event: HookType) -> Result<bool> {
    let file = repo_file()?;
    Ok(file.try_exists()?
        && value(&file, &format!("hook.prek-managed-{event}.event"))
            .await?
            .is_some())
}

pub(super) async fn install(hooks: &[HookInvocation], printer: Printer) -> Result<()> {
    let events = hooks.iter().map(|hook| hook.hook_type).collect::<Vec<_>>();
    let common = git::common_dir()?;
    let file = common.join(REPO_INCLUDE);
    for checkout in checkouts().await? {
        let mut cmd = git_at(&checkout)?;
        let hooks_dir = cmd
            .args(["rev-parse", "--git-path", "hooks"])
            .output()
            .await?
            .stdout;
        let hooks_dir = checkout.join(path_from_bytes(
            hooks_dir.strip_suffix(b"\n").unwrap_or(&hooks_dir),
        )?);
        for event in &events {
            let path = hooks_dir.join(event.as_ref());
            if Shim::read(&path, true)?.is_some() {
                bail!(
                    "Git already runs a prek or pre-commit shim at `{}`. Uninstall that shim before registering `{event}` in Git config.",
                    path.user_display()
                );
            }
        }
        check_names(&checkout, &events, &[&file]).await?;
    }

    let changes = hooks
        .iter()
        .map(|hook| (hook.hook_type, Some(hook.config_command())))
        .collect::<Vec<_>>();
    update(common, REPO_INCLUDE, &common.join("config"), &changes).await?;
    for hook in hooks {
        writeln!(
            printer.stdout(),
            "Registered `{}` for this repository{}",
            hook.hook_type.as_ref().cyan(),
            hook.hint
        )?;
    }
    Ok(())
}

pub(super) async fn uninstall(events: &[HookType], printer: Printer) -> Result<()> {
    let common = git::common_dir()?;
    let changes = events
        .iter()
        .map(|&event| (event, None))
        .collect::<Vec<_>>();
    for event in update(common, REPO_INCLUDE, &common.join("config"), &changes).await? {
        writeln!(
            printer.stdout(),
            "Unregistered `{}` from this repository",
            event.as_ref().cyan()
        )?;
    }
    Ok(())
}

pub(super) async fn check_shim_install(hooks: &[HookInvocation]) -> Result<()> {
    for hook in hooks {
        let event = hook.hook_type;
        if registered(event).await? {
            bail!(
                "`{event}` is already registered in Git config. Run `prek uninstall -t {event}` before installing a shim."
            );
        }
    }
    Ok(())
}

fn git_at(dir: &Path) -> Result<Cmd> {
    let mut cmd = git::git_cmd()?;
    cmd.sanitize_git_repo_env().current_dir(dir);
    Ok(cmd)
}

/// A repository registration affects each checkout, including ones with their own `core.hooksPath`.
async fn checkouts() -> Result<Vec<PathBuf>> {
    let output = git::git_cmd()?
        .args(["worktree", "list", "--porcelain", "-z"])
        .output()
        .await?;
    let mut roots = Vec::new();
    for field in output.stdout.split(|&byte| byte == 0) {
        if let Some(path) = field.strip_prefix(b"worktree ") {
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
async fn check_names(checkout: &Path, events: &[HookType], owned: &[&Path]) -> Result<()> {
    let mut cmd = git_at(checkout)?;
    cmd.args([
        "config",
        "--null",
        "--show-origin",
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
    for (origin, key) in data.split(|&b| b == 0).tuples() {
        if let Some(path) = origin.strip_prefix(b"file:") {
            let path = checkout.join(path_from_bytes(path)?);
            if owned
                .iter()
                .any(|file| same_file::is_same_file(&path, file).unwrap_or(false))
            {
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

async fn value(file: &Path, key: &str) -> Result<Option<Vec<u8>>> {
    let mut cmd = config(file)?;
    cmd.args(["--null", "--get", key]).check(false);
    let out = cmd.output().await?;
    if out.status.code() == Some(1) {
        return Ok(None);
    }
    let mut data = cmd.check_output(out)?.stdout;
    data.pop(); // --null terminates even an empty value.
    Ok(Some(data))
}

/// Git's config writer uses the same lock name. Publish every requested event in
/// one rename so a Git operation cannot see an event with a missing command.
fn lock_config(file: &Path) -> Result<TempPath> {
    let lock = Builder::new()
        .prefix(file.file_name().context("Missing Git config filename")?)
        .suffix(".lock")
        .rand_bytes(0)
        .tempfile_in(file.parent().context("Missing Git config directory")?)?
        .into_temp_path();
    if file.try_exists()? {
        fs_err::copy(file, &lock)?;
    } else {
        fs_err::set_permissions(
            &lock,
            fs_err::metadata(git::common_dir()?.join("config"))?.permissions(),
        )?;
    }
    Ok(lock)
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
    } else if value(file, &key).await?.is_some() {
        config(file)?
            .args(["--remove-section", &section])
            .output()
            .await?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

async fn update(
    dir: &Path,
    include: &str,
    parent: &Path,
    changes: &[(HookType, Option<String>)],
) -> Result<Vec<HookType>> {
    let file = dir.join(include);
    let installing = changes.iter().any(|(_, cmd)| cmd.is_some());
    if !installing && !file.try_exists()? {
        return Ok(Vec::new());
    }
    let draft = lock_config(&file)?;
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
        let mut cmd = config(parent)?;
        cmd.args(["--fixed-value", "--unset-all", "include.path", include])
            .check(false);
        let out = cmd.output().await?;
        if out.status.code() != Some(5) {
            cmd.check_output(out)?;
        }
        fs_err::remove_file(file)?;
    } else {
        if installing {
            config(parent)?
                .args([
                    "--fixed-value",
                    "--replace-all",
                    "include.path",
                    include,
                    include,
                ])
                .output()
                .await?;
        }
        draft.persist(file)?;
    }
    Ok(changed)
}
