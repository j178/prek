//! Query Git's effective configuration and edit individual files with `git config`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use bstr::ByteSlice;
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

pub(crate) async fn values(file: &Path, key: &str) -> Result<FxHashSet<Vec<u8>>, Error> {
    let Some(mut out) = lookup(command(file)?.args(["--null", "--get-all", key])).await? else {
        return Ok(FxHashSet::default());
    };
    out.pop(); // --null terminates the final value too.
    Ok(out.split(|&b| b == 0).map(<[u8]>::to_vec).collect())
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

pub(crate) async fn is_true(file: &Path, key: &str) -> Result<bool, Error> {
    let value = read_value(command(file)?.arg("--bool"), key).await?;
    Ok(value.as_deref() == Some(b"true"))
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

pub(crate) struct Entries(Vec<u8>);

pub(crate) struct Entry<'a> {
    pub(crate) scope: &'a [u8],
    pub(crate) origin: &'a [u8],
    pub(crate) key: &'a [u8],
    pub(crate) value: &'a [u8],
}

impl Entries {
    pub(crate) async fn matching(dir: &Path, pattern: &str) -> Result<Self, Error> {
        let mut cmd = git_cmd_at(dir)?;
        cmd.args([
            "config",
            "--null",
            "--show-origin",
            "--show-scope",
            "--get-regexp",
            pattern,
        ]);
        Ok(Self(lookup(&mut cmd).await?.unwrap_or_default()))
    }

    /// Git NUL-delimits the scope, origin, and entry. Within the entry the
    /// first newline separates the key from its value. A bare key has no value.
    pub(crate) fn iter(&self) -> impl Iterator<Item = Entry<'_>> {
        self.0
            .split(|&b| b == 0)
            .tuples()
            .map(|(scope, origin, entry)| {
                let (key, value) = entry.split_once_str("\n").unwrap_or((entry, &[]));
                Entry {
                    scope,
                    origin,
                    key,
                    value,
                }
            })
    }
}

pub(crate) async fn set(file: &Path, key: &str, value: impl AsRef<OsStr>) -> Result<(), Error> {
    command(file)?
        .args(["--replace-all", key])
        .arg(value)
        .output()
        .await?;
    Ok(())
}

/// Add the value once, preserving other values of the same key.
pub(crate) async fn add_value(file: &Path, key: &str, value: &str) -> Result<(), Error> {
    command(file)?
        .args(["--fixed-value", "--replace-all", key, value, value])
        .output()
        .await?;
    Ok(())
}

/// Remove the matching entries, including when an earlier edit already removed them.
pub(crate) async fn unset(file: &Path, key: &str, value: Option<&str>) -> Result<(), Error> {
    let mut cmd = command(file)?;
    match value {
        Some(value) => cmd.args(["--fixed-value", "--unset-all", key, value]),
        None => cmd.args(["--unset-all", key]),
    };
    let out = cmd.check(false).output().await?;
    if out.status.code() != Some(5) {
        cmd.check_output(out)?;
    }
    Ok(())
}

pub(crate) struct LockedConfig {
    target: PathBuf,
    pub(crate) draft: TempPath,
}

impl LockedConfig {
    pub(crate) fn commit(self) -> Result<()> {
        self.draft.persist(self.target)?;
        Ok(())
    }
}

/// Use Git's lock filename so concurrent writers cannot overwrite the draft.
/// Follow symlinks before taking the lock so publishing the edit preserves
/// the link, including when a dotfile manager links to a file yet to be created.
pub(crate) fn lock(file: &Path, mode_from: Option<&Path>) -> Result<LockedConfig> {
    let mut file = file.to_owned();
    if file.try_exists()? && !file.is_file() {
        bail!(
            "Git configuration `{}` is not a regular file",
            file.display()
        );
    }
    while file.is_symlink() {
        file = file.with_file_name(fs_err::read_link(&file)?);
    }
    let lock = Builder::new()
        .prefix(file.file_name().context("Missing Git config filename")?)
        .suffix(".lock")
        .rand_bytes(0)
        .tempfile_in(file.parent().context("Missing Git config directory")?)?
        .into_temp_path();
    if file.try_exists()? {
        fs_err::copy(&file, &lock)?;
    } else if let Some(source) = mode_from {
        fs_err::set_permissions(&lock, fs_err::metadata(source)?.permissions())?;
    }
    Ok(LockedConfig {
        target: file,
        draft: lock,
    })
}
