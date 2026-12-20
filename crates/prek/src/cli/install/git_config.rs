use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use bstr::ByteSlice;
use itertools::Itertools;
use owo_colors::OwoColorize;
use prek_consts::env_vars::EnvVars;
use rustc_hash::FxHashSet;

use super::{HookInvocation, HookScope, Shim};
use crate::cli::HookType;
use crate::fs::{CWD, Simplified, path_from_bytes};
use crate::git::{self, config, worktree};
use crate::printer::Printer;

// A hand-written hook can have the same name or command. Record ownership in
// the same file as the registration so each scope can be edited independently.
const MANAGED_HOOK: &str = "prek.managedHook";

pub(super) fn supported() -> bool {
    git::GIT_VERSION
        .as_ref()
        .is_some_and(|version| (version.major, version.minor) >= (2, 54))
}

pub(super) async fn repo_hooks() -> Result<FxHashSet<Vec<u8>>> {
    Ok(config::values(&git::common_dir()?.join("config"), MANAGED_HOOK).await?)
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
            for path in &paths {
                if path.is_file() && config::get(path, MANAGED_HOOK).await?.is_some() {
                    return Ok(CWD.join(path));
                }
            }
            let selected = paths
                .iter()
                .find(|p| p.exists())
                .or_else(|| paths.first())
                .context("Git did not report a global configuration file")?;
            Ok(CWD.join(selected))
        })
        .await?;
    Ok(path)
}

async fn config_file(scope: HookScope) -> Result<PathBuf> {
    match scope {
        HookScope::Global => Ok(global_config().await?.to_owned()),
        HookScope::Repo => Ok(git::common_dir()?.join("config")),
        HookScope::Worktree => {
            git::root()?;
            // `git worktree add` copies the source checkout's config.worktree.
            // The new checkout inherits these hooks and can uninstall its copy.
            Ok(git::git_dir()?.join("config.worktree"))
        }
    }
}

pub(super) async fn install(
    scope: HookScope,
    events: &[HookType],
    invocation: &HookInvocation,
    printer: Printer,
) -> Result<()> {
    let file = config_file(scope).await?;
    let mode_from = if matches!(scope, HookScope::Worktree) {
        let common = git::common_dir()?;
        if !worktree::config_enabled(common).await? {
            // Reject conflicts before changing the repository. Migration may
            // write the main config.worktree, so finish it before taking our draft.
            check_checkout(git::root()?, scope, events).await?;
            worktree::enable_config(common).await?;
        }
        Some(common.join("config"))
    } else {
        None
    };
    // A Git writer can claim a hook name too. Validate against the installed
    // configuration while holding the target file's lock.
    let edit = config::lock(&file, mode_from.as_deref())?;
    match scope {
        HookScope::Global => check_names(&CWD, events, None).await?,
        HookScope::Repo => {
            // Each checkout can select its own hooks directory through `core.hooksPath`.
            for checkout in worktree::list().await? {
                check_checkout(&checkout, scope, events).await?;
            }
        }
        HookScope::Worktree => check_checkout(git::root()?, scope, events).await?,
    }
    for &event in events {
        let section = format!("hook.prek-managed-{event}");
        config::add_value(&edit.draft, MANAGED_HOOK, event.as_ref()).await?;
        config::set(&edit.draft, &format!("{section}.event"), event.as_ref()).await?;
        // During `git worktree add`, Git may run the source worktree's
        // `post-checkout` command in the new worktree.
        config::set(
            &edit.draft,
            &format!("{section}.command"),
            invocation.config_command(event, scope),
        )
        .await?;
    }
    edit.commit()?;
    writeln!(
        printer.stdout(),
        "Registered {} for {}{}",
        format_hook_names(events),
        scope.description(),
        invocation.hint
    )?;
    Ok(())
}

async fn check_checkout(checkout: &Path, scope: HookScope, events: &[HookType]) -> Result<()> {
    let hooks_dir = worktree::git_path(checkout, "hooks").await?;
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
    let private = worktree::git_path(checkout, "config.worktree").await?;
    check_names(checkout, events, Some(&private)).await
}

pub(super) async fn uninstall(
    scope: HookScope,
    events: &[HookType],
    printer: Printer,
) -> Result<()> {
    let file = config_file(scope).await?;
    if !file.try_exists()? || config::get(&file, MANAGED_HOOK).await?.is_none() {
        return Ok(());
    }
    let edit = config::lock(&file, None)?;
    let managed = config::values(&edit.draft, MANAGED_HOOK).await?;
    let mut removed = Vec::new();
    for &event in events {
        if managed.contains(event.as_ref().as_bytes()) {
            let section = format!("hook.prek-managed-{event}");
            config::unset(&edit.draft, &format!("{section}.event"), None).await?;
            config::unset(&edit.draft, &format!("{section}.command"), None).await?;
            config::unset(&edit.draft, MANAGED_HOOK, Some(event.as_ref())).await?;
            removed.push(event);
        }
    }
    if !removed.is_empty() {
        edit.commit()?;
        writeln!(
            printer.stdout(),
            "Unregistered {} from {}",
            format_hook_names(&removed),
            scope.description()
        )?;
    }
    Ok(())
}

fn format_hook_names(events: &[HookType]) -> String {
    let mut names = events
        .iter()
        .map(AsRef::as_ref)
        .map(|name| format!("`{}`", name.cyan()))
        .collect_vec();
    let last = names.pop().unwrap_or_default();
    if names.is_empty() {
        last
    } else {
        format!("{} and {last}", names.join(", "))
    }
}

/// Git runs configured hooks and executable shims for the same event. A private
/// registration conflicts with the new shim only if that checkout searches
/// `hooks_dir`, which depends on its own `core.hooksPath`.
pub(super) async fn check_shim_install(hooks_dir: &Path, events: &[HookType]) -> Result<()> {
    let common = git::common_dir()?;
    let repo = repo_hooks().await?;
    let registered = |managed: &FxHashSet<Vec<u8>>| {
        events
            .iter()
            .find(|event| managed.contains(event.as_ref().as_bytes()))
    };
    if let Some(event) = registered(&repo) {
        bail!(
            "`{event}` is already registered in Git config. Run `prek uninstall --scope repo --hook-type {event}` before installing a shim."
        );
    }

    if !worktree::config_enabled(common).await? {
        return Ok(());
    }
    for checkout in worktree::list().await? {
        let file = worktree::git_path(&checkout, "config.worktree").await?;
        if file.try_exists()?
            && let Some(event) = registered(&config::values(&file, MANAGED_HOOK).await?)
        {
            let active = worktree::git_path(&checkout, "hooks").await?;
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

/// Git uses the last command for a hook name across all its events. For example,
/// a user-defined `pre-push` event under `prek-managed-pre-commit` would also
/// run prek's pre-commit command on push. Check each definition's scope and
/// source file to distinguish prek's own registrations from a name collision.
async fn check_names(
    checkout: &Path,
    events: &[HookType],
    private_file: Option<&Path>,
) -> Result<()> {
    let pattern = format!(
        r"^(prek\.managedhook|hook\.prek-managed-({})\.[^.]+)$",
        events.iter().join("|")
    );
    let entries = config::Entries::matching(checkout, &pattern).await?;
    let managed: FxHashSet<_> = entries
        .iter()
        .filter(|entry| entry.key.eq_ignore_ascii_case(MANAGED_HOOK.as_bytes()))
        .map(|entry| (entry.scope, entry.origin, entry.value))
        .collect();
    for entry in entries.iter() {
        let Some((event, field)) = entry
            .key
            .strip_prefix(b"hook.prek-managed-")
            .and_then(|rest| rest.split_once_str("."))
        else {
            continue;
        };
        // Git lets users disable an inherited hook by setting its `enabled` key.
        if field == b"enabled" {
            continue;
        }
        // A global installation is independent of the repository it runs in.
        if private_file.is_none() && !matches!(entry.scope, b"system" | b"global") {
            continue;
        }
        // An included file has the same scope as its parent. Only trust an
        // ownership marker from the file where prek registers that event.
        if managed.contains(&(entry.scope, entry.origin, event))
            && let Some(path) = entry.origin.strip_prefix(b"file:")
        {
            let path = checkout.join(path_from_bytes(path)?);
            let is_source = |file: &Path| same_file::is_same_file(&path, file).unwrap_or(false);
            let owned = match (entry.scope, private_file) {
                (b"global", _) => is_source(global_config().await?),
                (b"local", Some(_)) => is_source(&git::common_dir()?.join("config")),
                (b"worktree", Some(file)) => is_source(file),
                _ => false,
            };
            if owned {
                continue;
            }
        }
        bail!(
            "Git setting `{}` in `{}` already uses a hook name reserved by prek.",
            String::from_utf8_lossy(entry.key),
            String::from_utf8_lossy(entry.origin)
        );
    }
    Ok(())
}
