use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Result, bail};
use bstr::ByteSlice;
use itertools::Itertools;
use owo_colors::OwoColorize;
use rustc_hash::FxHashSet;

use super::{HookInvocation, Shim};
use crate::cli::HookType;
use crate::fs::{Simplified, path_from_bytes};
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

pub(super) async fn install(
    events: &[HookType],
    invocation: &HookInvocation,
    printer: Printer,
) -> Result<()> {
    let file = git::common_dir()?.join("config");
    // A Git writer can claim a hook name too. Validate against the installed
    // configuration while holding the target file's lock.
    let edit = config::lock(&file)?;
    // Each checkout can select its own hooks directory through `core.hooksPath`.
    for checkout in worktree::list().await? {
        check_checkout(&checkout, &file, events).await?;
    }
    for &event in events {
        let section = format!("hook.prek-managed-{event}");
        config::add_value(&edit.draft, MANAGED_HOOK, event.as_ref()).await?;
        config::set(&edit.draft, &format!("{section}.event"), event.as_ref()).await?;
        config::set(
            &edit.draft,
            &format!("{section}.command"),
            invocation.config_command(event),
        )
        .await?;
    }
    edit.commit()?;
    writeln!(
        printer.stdout(),
        "Registered {} for this repository{}",
        format_hook_names(events),
        invocation.hint
    )?;
    Ok(())
}

async fn check_checkout(checkout: &Path, file: &Path, events: &[HookType]) -> Result<()> {
    let hooks_dir = worktree::git_path(checkout, "hooks").await?;
    for event in events {
        let path = hooks_dir.join(event.as_ref());
        if let Some(shim) = Shim::read(&path, true)? {
            let uninstall = match shim {
                Shim::Prek => format!("prek uninstall --hook-type {event}"),
                Shim::PreCommit => format!("pre-commit uninstall --hook-type {event}"),
            };
            bail!(
                "Git already runs a shim at `{}`. To register `{event}` for this repository, first remove the existing shim with `{uninstall}` in the checkout that owns it.",
                path.user_display()
            );
        }
    }
    check_names(checkout, events, file).await
}

pub(super) async fn uninstall(events: &[HookType], printer: Printer) -> Result<()> {
    let file = git::common_dir()?.join("config");
    if !file.try_exists()? || config::get(&file, MANAGED_HOOK).await?.is_none() {
        return Ok(());
    }
    let edit = config::lock(&file)?;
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
            "Unregistered {} from this repository",
            format_hook_names(&removed)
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

pub(super) async fn check_shim_install(events: &[HookType]) -> Result<()> {
    let registered = repo_hooks().await?;
    if let Some(event) = events
        .iter()
        .find(|event| registered.contains(event.as_ref().as_bytes()))
    {
        bail!(
            "`{event}` is already registered in Git config. Run `prek uninstall --hook-type {event}` before installing a shim."
        );
    }
    Ok(())
}

/// Git uses the last command for a hook name across all its events. For example,
/// a user-defined `pre-push` event under `prek-managed-pre-commit` would also
/// run prek's pre-commit command on push. Check each definition's scope and
/// source file to distinguish prek's own registrations from a name collision.
async fn check_names(checkout: &Path, events: &[HookType], file: &Path) -> Result<()> {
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
        let Some((event, _)) = entry
            .key
            .strip_prefix(b"hook.prek-managed-")
            .and_then(|rest| rest.split_once_str("."))
        else {
            continue;
        };
        // An included file has the same scope as its parent. Only trust an
        // ownership marker from the file where prek registers that event.
        if entry.scope == b"local"
            && managed.contains(&(entry.scope, entry.origin, event))
            && let Some(path) = entry.origin.strip_prefix(b"file:")
        {
            let path = checkout.join(path_from_bytes(path)?);
            if same_file::is_same_file(&path, file).unwrap_or(false) {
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
