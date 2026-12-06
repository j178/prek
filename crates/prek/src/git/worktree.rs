use std::path::{Path, PathBuf};

use anyhow::Result;
use bstr::ByteSlice;

use super::{git_cmd, git_cmd_at};
use crate::fs::path_from_bytes;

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
