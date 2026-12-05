use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use itertools::Itertools;
use owo_colors::OwoColorize;

use super::{HookInvocation, Shim};
use crate::cli::HookType;
use crate::fs::{Simplified, path_from_bytes};
use crate::git::{self, config, worktree};
use crate::printer::Printer;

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
        && config::get(&file, &format!("hook.prek-managed-{event}.event"))
            .await?
            .is_some())
}

pub(super) async fn install(hooks: &[HookInvocation], printer: Printer) -> Result<()> {
    let events = hooks.iter().map(|hook| hook.hook_type).collect::<Vec<_>>();
    let common = git::common_dir()?;
    let file = common.join(REPO_INCLUDE);
    // Each checkout can select its own hooks directory through `core.hooksPath`.
    for checkout in worktree::list().await? {
        let hooks_dir = worktree::git_path(&checkout, "hooks").await?;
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

    update(HookChanges::Install(hooks)).await?;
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
    for event in update(HookChanges::Uninstall(events)).await? {
        writeln!(
            printer.stdout(),
            "Unregistered `{}` from this repository",
            event.as_ref().cyan()
        )?;
    }
    Ok(())
}

pub(super) async fn check_shim_install(hooks: &[HookInvocation]) -> Result<()> {
    if let Some(event) = registered_event(&repo_file()?, hooks).await? {
        bail!(
            "`{event}` is already registered in Git config. Run `prek uninstall -t {event}` before installing a shim."
        );
    }
    Ok(())
}

async fn registered_event(file: &Path, hooks: &[HookInvocation]) -> Result<Option<HookType>> {
    if !file.try_exists()? {
        return Ok(None);
    }
    let keys = config::keys(file).await?;
    Ok(hooks
        .iter()
        .map(|hook| hook.hook_type)
        .find(|event| keys.contains(format!("hook.prek-managed-{event}.event").as_bytes())))
}

/// Git uses the last command for a hook name across all its events. Check the
/// source file so a registration cannot replace another hook's command.
async fn check_names(checkout: &Path, events: &[HookType], owned: &[&Path]) -> Result<()> {
    let pattern = format!(r"^hook\.prek-managed-({})\.", events.iter().join("|"));
    let definitions = config::KeyOrigins::matching(checkout, &pattern).await?;
    for (origin, key) in definitions.iter() {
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

enum HookChanges<'a> {
    Install(&'a [HookInvocation]),
    Uninstall(&'a [HookType]),
}

impl HookChanges<'_> {
    async fn apply(self, file: &Path) -> Result<Vec<HookType>> {
        let mut changed = Vec::new();
        match self {
            Self::Install(hooks) => {
                for hook in hooks {
                    let event = hook.hook_type;
                    let section = format!("hook.prek-managed-{event}");
                    config::set(file, &format!("{section}.event"), event.as_ref()).await?;
                    // During `git worktree add`, Git may run the source worktree's
                    // `post-checkout` command in the new worktree.
                    let command = hook.config_command();
                    config::set(file, &format!("{section}.command"), command).await?;
                    changed.push(event);
                }
            }
            Self::Uninstall(events) => {
                let mut keys = config::keys(file).await?;
                for &event in events {
                    let section = format!("hook.prek-managed-{event}");
                    if keys.remove(format!("{section}.event").as_bytes()) {
                        config::remove_section(file, &section).await?;
                        changed.push(event);
                    }
                }
            }
        }
        Ok(changed)
    }
}

/// Store hook definitions in a separate file. Only the matching `include.path`
/// belongs to prek in the parent config, so uninstall preserves other settings.
async fn update(changes: HookChanges<'_>) -> Result<Vec<HookType>> {
    let parent = git::common_dir()?.join("config");
    let file = repo_file()?;
    let include = REPO_INCLUDE.as_ref();
    let installing = matches!(changes, HookChanges::Install(_));
    if !installing && !file.try_exists()? {
        return Ok(Vec::new());
    }
    let draft = config::lock(&file, &parent)?;
    let changed = changes.apply(&draft).await?;
    if changed.is_empty() {
        return Ok(changed);
    }

    if !installing && config::keys(&draft).await?.is_empty() {
        config::remove_include(&parent, include).await?;
        fs_err::remove_file(file)?;
    } else {
        if installing {
            // Add the include before the rename releases the lock so an uninstall
            // cannot run between the two writes. Git skips a missing include.
            config::add_include(&parent, include).await?;
        }
        draft.persist(file)?;
    }
    Ok(changed)
}
