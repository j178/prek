use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use anyhow::{Context, Result};
use asyncband::once::OnceMap;
use rustc_hash::FxBuildHasher;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::store::{CacheBucket, Store};

pub(crate) enum CacheValue<T> {
    Persistent(T),
    MemoryOnly(T),
}

impl<T> CacheValue<T> {
    /// A shim may select a different binary on the next run without changing
    /// on disk. Only persist the result if the tool reports the path we ran.
    pub(crate) fn for_executable(path: &Path, reported: &Path, value: T) -> Self {
        if reported == path || fs_err::canonicalize(reported).is_ok_and(|p| p == path) {
            Self::Persistent(value)
        } else {
            Self::MemoryOnly(value)
        }
    }
}

/// Caches the result of one query per executable across calls and runs.
pub(crate) struct ExecutableCache<T> {
    namespace: &'static str,
    entries: LazyLock<OnceMap<Executable, Arc<T>, FxBuildHasher>>,
}

impl<T: Serialize + DeserializeOwned> ExecutableCache<T> {
    /// Each distinct query needs its own namespace on disk.
    pub(crate) const fn new(namespace: &'static str) -> Self {
        Self {
            namespace,
            entries: LazyLock::new(OnceMap::default),
        }
    }

    /// The probe receives the canonical path when available. Errors are never cached.
    pub(crate) async fn query(
        &self,
        store: &Store,
        executable: &Path,
        probe: impl AsyncFnOnce(&Path) -> Result<CacheValue<T>>,
    ) -> Result<Arc<T>> {
        // The in-memory lookup and the persisted result must refer to the same
        // file, even if a package manager replaces it mid-run.
        let executable = Executable::new(executable);
        self.entries
            .try_compute(executable.clone(), async move || {
                let path = executable.cache_path(store, self.namespace);
                if let Some(path) = &path
                    && let Some(value) = executable.load(path)
                {
                    return Ok(Arc::new(value));
                }

                let value = match probe(&executable.path).await? {
                    CacheValue::Persistent(value) => value,
                    CacheValue::MemoryOnly(value) => return Ok(Arc::new(value)),
                };
                if let Some(path) = path
                    && let Err(err) = executable.save(&path, &value)
                {
                    debug!(%err, path = %path.display(), "Failed to cache executable query");
                }
                Ok(Arc::new(value))
            })
            .await
    }
}

#[derive(Clone, Eq, Hash, PartialEq, Serialize, Deserialize)]
struct Executable {
    path: PathBuf,
    fingerprint: Option<Fingerprint>,
}

#[derive(Clone, Eq, Hash, PartialEq, Serialize, Deserialize)]
struct Fingerprint {
    device: u64,
    inode: u64,
    size: u64,
    ctime: i64,
    ctime_nsec: i64,
}

impl Fingerprint {
    /// Package managers can preserve mtime when replacing an executable.
    #[cfg(unix)]
    fn capture(path: &Path) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;

        let metadata = fs_err::metadata(path).ok()?;
        Some(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.size(),
            ctime: metadata.ctime(),
            ctime_nsec: metadata.ctime_nsec(),
        })
    }

    // Windows launchers can outlive the executable they delegate to.
    #[cfg(not(unix))]
    fn capture(_path: &Path) -> Option<Self> {
        None
    }
}

#[derive(Serialize, Deserialize)]
struct CacheEntry<T> {
    executable: Executable,
    value: T,
}

impl Executable {
    fn new(executable: &Path) -> Self {
        let Ok(path) = fs_err::canonicalize(executable) else {
            return Self {
                path: executable.to_owned(),
                fingerprint: None,
            };
        };
        Self {
            fingerprint: Fingerprint::capture(&path),
            path,
        }
    }

    fn cache_path(&self, store: &Store, namespace: &str) -> Option<PathBuf> {
        self.fingerprint.as_ref()?;
        // Replace the entry on upgrades. The full path and fingerprint are
        // checked on read, so a hash collision only costs another probe.
        let hash = seahash::hash(self.path.as_os_str().as_encoded_bytes());
        Some(
            store
                .cache_path(CacheBucket::Prek)
                .join("executables")
                .join(namespace)
                .join(format!("{hash:016x}")),
        )
    }

    fn load<T: DeserializeOwned>(&self, path: &Path) -> Option<T> {
        let bytes = fs_err::read(path).ok()?;
        let entry: CacheEntry<T> = serde_json::from_slice(&bytes).ok()?;
        if entry.executable != *self {
            return None;
        }
        Some(entry.value)
    }

    fn save<T: Serialize>(self, path: &Path, value: &T) -> Result<()> {
        let bytes = serde_json::to_vec(&CacheEntry {
            executable: self,
            value,
        })?;
        let dir = path
            .parent()
            .context("Missing executable cache directory")?;
        fs_err::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&bytes)?;
        file.persist(path)?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::{CacheValue, ExecutableCache};
    use crate::store::Store;
    use std::path::Path;

    /// If an upgrade finishes during a probe, neither cache may attribute the
    /// old result to the replacement, even when the path and size are unchanged.
    #[tokio::test]
    async fn replacement_during_probe_invalidates_both_caches() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::init_at(temp.path())?;
        let executable = temp.path().join("node");
        let replacement = temp.path().join("replacement");
        fs_err::write(&executable, "20")?;
        fs_err::write(&replacement, "22")?;

        let cache = ExecutableCache::new("node-version");
        let probe = async |path: &Path| {
            let info = fs_err::read_to_string(path)?;
            if info == "20" {
                fs_err::rename(&replacement, path)?;
            }
            Ok(CacheValue::Persistent(info))
        };
        assert_eq!(*cache.query(&store, &executable, probe).await?, "20");
        assert_eq!(*cache.query(&store, &executable, probe).await?, "22");
        Ok(())
    }
}
