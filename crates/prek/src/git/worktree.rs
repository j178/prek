use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use bstr::ByteSlice;

use super::{config, git_cmd, git_cmd_at};
use crate::fs::{Simplified, path_from_bytes};

/// Resolve a path using this checkout's Git directory and config, including `core.hooksPath`.
pub(crate) async fn git_path(checkout: &Path, name: &str) -> Result<PathBuf> {
    let out = git_cmd_at(checkout)?
        .args(["rev-parse", "--git-path", name])
        .output()
        .await?;
    let path = out.stdout.strip_suffix(b"\n").unwrap_or(&out.stdout);
    Ok(checkout.join(path_from_bytes(path)?))
}

/// Worktrees that can be entered to inspect their effective Git configuration.
pub(crate) async fn list() -> Result<Vec<PathBuf>> {
    let output = git_cmd()?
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

/// Include administrative directories even when their checkout is unavailable.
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

const WORKTREE_CONFIG: &str = "extensions.worktreeConfig";

pub(crate) async fn config_enabled(common: &Path) -> Result<bool> {
    Ok(config::is_true(&common.join("config"), WORKTREE_CONFIG).await?)
}

/// Without `extensions.worktreeConfig`, Git treats a shared `core.worktree` or
/// `core.bare` as a setting of the main checkout. With the extension enabled,
/// a shared `core.worktree=/repo` would redirect linked checkouts to `/repo`,
/// and `core.bare=true` would make checkouts of a bare repository appear bare.
/// Move those values to the main checkout's private config to keep their scope.
/// A shared `core.bare=false` is safe for linked checkouts.
pub(crate) async fn enable_config(common: &Path) -> Result<()> {
    let file = common.join("config");
    let shared = config::lock(&file, None)?;
    if config::is_true(&shared.draft, WORKTREE_CONFIG).await? {
        return Ok(());
    }

    let bare = config::is_true(&shared.draft, "core.bare").await?;
    let worktree = config::get(&shared.draft, "core.worktree").await?;
    check_inactive_configs(common, bare, worktree.as_deref()).await?;
    config::set(&shared.draft, WORKTREE_CONFIG, "true").await?;
    if bare || worktree.is_some() {
        let main = config::lock(&common.join("config.worktree"), Some(&file))?;
        if bare {
            config::set(&main.draft, "core.bare", "true").await?;
            config::unset(&shared.draft, "core.bare", None).await?;
        }
        if let Some(path) = worktree {
            config::set(&main.draft, "core.worktree", path_from_bytes(&path)?).await?;
            config::unset(&shared.draft, "core.worktree", None).await?;
        }
        // Git only starts reading this file once the shared config below enables
        // the extension and removes the old values. Publish the private copy first
        // so the main checkout never sees the extension without its settings.
        main.commit()?;
    }
    shared.commit()
}

/// Enabling the extension activates config.worktree in every checkout. A
/// previous installation or a user may have left dormant settings there.
async fn check_inactive_configs(common: &Path, bare: bool, worktree: Option<&[u8]>) -> Result<()> {
    for dir in admin_dirs(common)? {
        let file = dir.join("config.worktree");
        if !file.try_exists()? {
            continue;
        }
        let settings = config::command(&file)?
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
