use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use asyncband::once::OnceMap;
use rustc_hash::FxBuildHasher;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::config::Language;
use crate::store::{CacheBucket, Store};

/// The executable reported by the interpreter can differ from the one we launched.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Probe<T> {
    pub(super) exec_path: PathBuf,
    #[serde(flatten)]
    pub(super) info: T,
}

/// Environments sharing an interpreter can expect different versions. Cache the
/// observed version even when it rules out the environment that requested it.
pub(super) struct InterpreterCache<T> {
    language: Language,
    entries: OnceMap<Interpreter, Arc<T>, FxBuildHasher>,
}

impl<T: Serialize + DeserializeOwned> InterpreterCache<T> {
    pub(super) fn new(language: Language) -> Self {
        Self {
            language,
            entries: OnceMap::default(),
        }
    }

    pub(super) async fn query<E>(
        &self,
        store: &Store,
        executable: &Path,
        probe: impl AsyncFnOnce(&Path) -> Result<Probe<T>, E>,
    ) -> Result<Arc<T>, E> {
        // The in-memory lookup and the persisted result must refer to the same
        // file, even if a package manager replaces it mid-run.
        let interpreter = Interpreter::new(executable);
        self.entries
            .try_compute(interpreter.clone(), async move || {
                let path = interpreter.cache_path(store, self.language);
                if let Some(path) = &path
                    && let Some(info) = interpreter.load(path)
                {
                    return Ok(Arc::new(info));
                }

                let result = probe(&interpreter.path).await?;
                if let Some(path) = &path
                    && let Err(err) = interpreter.save(path, &result)
                {
                    debug!(%err, path = %path.display(), "Failed to cache interpreter info");
                }
                Ok(Arc::new(result.info))
            })
            .await
    }
}

#[derive(Clone, Eq, Hash, PartialEq, Serialize, Deserialize)]
struct Interpreter {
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

    // Windows venv launchers can outlive the base interpreter they delegate to.
    #[cfg(not(unix))]
    fn capture(_path: &Path) -> Option<Self> {
        None
    }
}

#[derive(Serialize, Deserialize)]
struct CacheEntry<T> {
    interpreter: Interpreter,
    info: T,
}

impl Interpreter {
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

    fn cache_path(&self, store: &Store, language: Language) -> Option<PathBuf> {
        self.fingerprint.as_ref()?;
        // Replace the entry on upgrades. The full path and fingerprint are
        // checked on read, so a hash collision only costs another probe.
        let hash = seahash::hash(self.path.as_os_str().as_encoded_bytes());
        Some(
            store
                .cache_path(CacheBucket::Prek)
                .join("interpreters")
                .join(language.as_ref())
                .join(format!("{hash:016x}")),
        )
    }

    fn load<T: DeserializeOwned>(&self, path: &Path) -> Option<T> {
        let bytes = fs_err::read(path).ok()?;
        let entry: CacheEntry<T> = serde_json::from_slice(&bytes).ok()?;
        if entry.interpreter != *self {
            return None;
        }
        Some(entry.info)
    }

    fn save<T: Serialize>(self, path: &Path, probe: &Probe<T>) -> anyhow::Result<()> {
        // A version manager shim can select a different interpreter on the
        // next invocation without changing the shim itself.
        if probe.exec_path != self.path && fs_err::canonicalize(&probe.exec_path)? != self.path {
            return Ok(());
        }

        let bytes = serde_json::to_vec(&CacheEntry {
            interpreter: self,
            info: &probe.info,
        })?;
        let dir = path
            .parent()
            .context("Missing interpreter cache directory")?;
        fs_err::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&bytes)?;
        file.persist(path)?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::{InterpreterCache, Probe};
    use crate::config::Language;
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

        let cache = InterpreterCache::new(Language::Node);
        let probe = async |path: &Path| -> std::io::Result<_> {
            let info = fs_err::read_to_string(path)?;
            if info == "20" {
                fs_err::rename(&replacement, path)?;
            }
            Ok(Probe {
                exec_path: path.to_owned(),
                info,
            })
        };
        assert_eq!(*cache.query(&store, &executable, probe).await?, "20");
        assert_eq!(*cache.query(&store, &executable, probe).await?, "22");
        Ok(())
    }
}
