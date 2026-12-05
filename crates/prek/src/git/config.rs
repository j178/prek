//! Query Git's effective configuration and edit individual files with `git config`.

use std::ffi::OsStr;
use std::path::Path;

use anyhow::{Context, Result};
use itertools::Itertools;
use rustc_hash::FxHashSet;
use tempfile::{Builder, TempPath};

use super::{Error, git_cmd, git_cmd_at};
use crate::process::{self, Cmd};

pub(super) fn command(file: &Path) -> Result<Cmd, Error> {
    let mut cmd = git_cmd()?;
    cmd.arg("config").arg("--file").arg(file);
    Ok(cmd)
}

pub(crate) async fn get(file: &Path, key: &str) -> Result<Option<Vec<u8>>, Error> {
    read_value(&mut command(file)?, key).await
}

pub(super) async fn scoped_value(scope: Option<&str>, key: &str) -> Result<Option<Vec<u8>>, Error> {
    let mut cmd = git_cmd()?;
    cmd.args(["config", "--includes"]);
    if let Some(scope) = scope {
        cmd.arg(scope);
    }
    // A hooksPath probe also runs outside repositories and on older Git clients.
    // A scope that Git cannot read contributes no setting to the probe.
    match read_value(&mut cmd, key).await {
        Err(Error::Command(process::Error::Status { .. })) => Ok(None),
        result => result,
    }
}

async fn read_value(cmd: &mut Cmd, key: &str) -> Result<Option<Vec<u8>>, Error> {
    let Some(mut value) = lookup(cmd.args(["--null", "--get", key])).await? else {
        return Ok(None);
    };
    value.pop(); // --null terminates even an empty value.
    Ok(Some(value))
}

async fn lookup(cmd: &mut Cmd) -> Result<Option<Vec<u8>>, Error> {
    let out = cmd.check(false).output().await?;
    if out.status.code() == Some(1) {
        return Ok(None);
    }
    Ok(Some(cmd.check_output(out)?.stdout))
}

pub(crate) struct KeyOrigins(Vec<u8>);

impl KeyOrigins {
    pub(crate) async fn matching(dir: &Path, pattern: &str) -> Result<Self, Error> {
        let mut cmd = git_cmd_at(dir)?;
        cmd.args([
            "config",
            "--null",
            "--show-origin",
            "--name-only",
            "--get-regexp",
            pattern,
        ]);
        Ok(Self(lookup(&mut cmd).await?.unwrap_or_default()))
    }

    /// Yield each origin and key name in Git's config order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.0.split(|&b| b == 0).tuples()
    }
}

pub(crate) async fn keys(file: &Path) -> Result<FxHashSet<Vec<u8>>, Error> {
    let out = command(file)?
        .args(["--null", "--name-only", "--list"])
        .output()
        .await?;
    Ok(out
        .stdout
        .split(|&b| b == 0)
        .filter(|key| !key.is_empty())
        .map(<[u8]>::to_vec)
        .collect())
}

pub(crate) async fn set(file: &Path, key: &str, value: impl AsRef<OsStr>) -> Result<(), Error> {
    command(file)?
        .args(["--replace-all", key])
        .arg(value)
        .output()
        .await?;
    Ok(())
}

pub(crate) async fn remove_section(file: &Path, section: &str) -> Result<(), Error> {
    command(file)?
        .args(["--remove-section", section])
        .output()
        .await?;
    Ok(())
}

pub(crate) async fn add_include(file: &Path, include: &OsStr) -> Result<(), Error> {
    // Other include.path entries can belong to the user.
    command(file)?
        .args(["--fixed-value", "--replace-all", "include.path"])
        .arg(include)
        .arg(include)
        .output()
        .await?;
    Ok(())
}

pub(crate) async fn remove_include(file: &Path, include: &OsStr) -> Result<(), Error> {
    let mut cmd = command(file)?;
    let out = cmd
        .args(["--fixed-value", "--unset-all", "include.path"])
        .arg(include)
        .check(false)
        .output()
        .await?;
    if out.status.code() != Some(5) {
        cmd.check_output(out)?;
    }
    Ok(())
}

/// Use Git's lock filename so concurrent config writers cannot overwrite the draft.
/// Renaming it into place publishes all edits to the file together.
pub(crate) fn lock(file: &Path, mode_from: &Path) -> Result<TempPath> {
    let lock = Builder::new()
        .prefix(file.file_name().context("Missing Git config filename")?)
        .suffix(".lock")
        .rand_bytes(0)
        .tempfile_in(file.parent().context("Missing Git config directory")?)?
        .into_temp_path();
    if file.try_exists()? {
        fs_err::copy(file, &lock)?;
    } else {
        fs_err::set_permissions(&lock, fs_err::metadata(mode_from)?.permissions())?;
    }
    Ok(lock)
}
