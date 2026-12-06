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
    let hook_config = HookConfig::repository()?;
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
        check_names(&checkout, &events, &[&hook_config.path]).await?;
    }

    hook_config.register(hooks).await?;
    if let Some(first) = hooks.first() {
        // All hooks in an install share the same project or pinned config.
        writeln!(
            printer.stdout(),
            "Registered {} for this repository{}",
            format_hook_names(&events),
            first.hint
        )?;
    }
    Ok(())
}

pub(super) async fn uninstall(events: &[HookType], printer: Printer) -> Result<()> {
    let hook_config = HookConfig::repository()?;
    let removed = hook_config.unregister(events).await?;
    if !removed.is_empty() {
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
        .unique()
        .map(|name| format!("`{}`", name.cyan()))
        .collect_vec();
    let last = names.pop().unwrap_or_default();
    if names.is_empty() {
        last
    } else {
        format!("{} and {last}", names.join(", "))
    }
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

/// Git includes a separate file for prek's hook definitions. Removing its
/// include leaves other settings in the parent config intact.
struct HookConfig {
    parent_config: PathBuf,
    path: PathBuf,
}

impl HookConfig {
    fn repository() -> Result<Self> {
        Ok(Self {
            parent_config: git::common_dir()?.join("config"),
            path: repo_file()?,
        })
    }

    fn lock(&self) -> Result<tempfile::TempPath> {
        config::lock(&self.path, &self.parent_config)
    }

    async fn register(&self, hooks: &[HookInvocation]) -> Result<()> {
        let draft = self.lock()?;
        for hook in hooks {
            let event = hook.hook_type;
            let section = format!("hook.prek-managed-{event}");
            config::set(&draft, &format!("{section}.event"), event.as_ref()).await?;
            // During `git worktree add`, Git may run the source worktree's
            // `post-checkout` command in the new worktree.
            let command = hook.config_command();
            config::set(&draft, &format!("{section}.command"), command).await?;
        }
        // Git skips a missing include. Add it before the rename releases the lock
        // so an uninstall cannot run between the two writes.
        config::add_include(&self.parent_config, REPO_INCLUDE.as_ref()).await?;
        draft.persist(&self.path)?;
        Ok(())
    }

    async fn unregister(&self, events: &[HookType]) -> Result<Vec<HookType>> {
        if !self.path.try_exists()? {
            return Ok(Vec::new());
        }
        let draft = self.lock()?;

        let mut keys = config::keys(&draft).await?;
        let mut removed = Vec::new();
        for &event in events {
            let section = format!("hook.prek-managed-{event}");
            if keys.remove(format!("{section}.event").as_bytes()) {
                config::remove_section(&draft, &section).await?;
                removed.push(event);
            }
        }
        if removed.is_empty() {
            return Ok(removed);
        }
        if config::keys(&draft).await?.is_empty() {
            config::remove_include(&self.parent_config, REPO_INCLUDE.as_ref()).await?;
            fs_err::remove_file(&self.path)?;
        } else {
            draft.persist(&self.path)?;
        }
        Ok(removed)
    }
}
