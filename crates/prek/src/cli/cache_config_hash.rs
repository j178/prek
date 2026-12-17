use std::fmt::Write;
use std::path::{Path, PathBuf};

use anyhow::Result;
use aws_lc_rs::digest::{Context, SHA256, digest};

use crate::cli::run::Selectors;
use crate::cli::{ExitStatus, RunOptions};
use crate::config::read_config_for_hash;
use crate::fs::{CWD, PathClean, relative_to};
use crate::printer::Printer;
use crate::store::Store;
use crate::workspace::Workspace;

pub(crate) fn cache_config_hash(
    store: &Store,
    base: &Path,
    config: Option<PathBuf>,
    options: &RunOptions,
    printer: Printer,
) -> Result<ExitStatus> {
    let root = Workspace::find_root(config.as_deref(), &CWD)?;
    let selectors = Selectors::load(&options.includes, &options.skips, &root)?;

    // Earlier steps in the job may have added projects since the last discovery.
    let workspace = Workspace::discover(store, root, config, Some(&selectors), true)?;

    // Match prek-action's JavaScript string sort, including non-BMP filenames.
    let mut files: Vec<_> = workspace.config_files().collect();
    files.sort_by_cached_key(|path| path.to_string_lossy().encode_utf16().collect::<Vec<_>>());

    let mut hash = Context::new(&SHA256);
    for path in files {
        let relative = relative_to(path.clean(), base)?;
        let content = read_config_for_hash(path)?;

        // A NUL-terminated path and fixed-width digest keep file boundaries unambiguous.
        hash.update(relative.as_os_str().as_encoded_bytes());
        hash.update(b"\0");
        hash.update(digest(&SHA256, &content).as_ref());
    }

    writeln!(printer.stdout_important(), "{}", hex::encode(hash.finish()))?;
    Ok(ExitStatus::Success)
}
