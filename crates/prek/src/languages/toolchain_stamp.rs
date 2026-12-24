use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::debug;

const STAMP_FILE: &str = ".prek-toolchain.json";

/// Identifies the executable that last passed an environment's health check.
///
/// Starting an interpreter only to read its version can take longer than the rest of a small run.
/// Package managers and restored caches replace the file, which changes its ctime even when they
/// preserve the mtime.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ToolchainStamp {
    path: PathBuf,
    inode: u64,
    size: u64,
    ctime: i64,
    ctime_nsec: i64,
}

impl ToolchainStamp {
    /// Capture this before querying the executable, so a replacement during the query is noticed
    /// by the next run.
    #[cfg(unix)]
    pub(crate) fn capture(executable: &Path) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;

        let path = fs_err::canonicalize(executable).ok()?;
        let metadata = fs_err::metadata(&path).ok()?;
        Some(Self {
            path,
            inode: metadata.ino(),
            size: metadata.size(),
            ctime: metadata.ctime(),
            ctime_nsec: metadata.ctime_nsec(),
        })
    }

    /// Windows virtual environments contain a launcher that stays the same when the base
    /// interpreter changes.
    #[cfg(not(unix))]
    pub(crate) fn capture(_executable: &Path) -> Option<Self> {
        None
    }

    pub(crate) fn is_verified(&self, env_path: &Path) -> bool {
        let Ok(content) = fs_err::read(env_path.join(STAMP_FILE)) else {
            return false;
        };
        serde_json::from_slice::<Self>(&content).is_ok_and(|verified| verified == *self)
    }

    /// Whether `executable` is this file, rather than a program it delegated to.
    pub(crate) fn is_executable(&self, executable: &Path) -> bool {
        fs_err::canonicalize(executable).is_ok_and(|path| path == self.path)
    }

    pub(crate) fn mark_verified(&self, env_path: &Path) {
        let result = serde_json::to_vec(self)
            .map_err(std::io::Error::from)
            .and_then(|content| fs_err::write(env_path.join(STAMP_FILE), content));
        if let Err(err) = result {
            debug!(%err, "Failed to save toolchain stamp");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::ToolchainStamp;

    /// A stamp must stop matching when the executable is replaced, even with identical content.
    #[test]
    fn replaced_executable_is_not_verified() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let executable = temp.path().join("node");
        fs_err::write(&executable, "same")?;

        let stamp = ToolchainStamp::capture(&executable);
        let Some(stamp) = stamp else {
            anyhow::bail!("Expected a stamp for an existing executable");
        };
        assert!(!stamp.is_verified(temp.path()));
        stamp.mark_verified(temp.path());
        assert!(stamp.is_verified(temp.path()));

        let replacement = temp.path().join("replacement");
        fs_err::write(&replacement, "same")?;
        fs_err::rename(&replacement, &executable)?;

        let replaced = ToolchainStamp::capture(&executable);
        assert!(replaced.is_some_and(|stamp| !stamp.is_verified(temp.path())));
        Ok(())
    }
}
