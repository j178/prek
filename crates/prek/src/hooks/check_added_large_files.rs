use std::io::Write;
use std::path::{Path, PathBuf};

use clap::Parser;
use rayon::iter::{IntoParallelIterator, ParallelIterator};
use rustc_hash::FxHashSet;

use crate::git::{lfs_files, staged_added_files};
use crate::hook::Hook;
use crate::hooks::{HookOutput, hook_filenames, parse_hook_args};

#[derive(Parser)]
#[command(disable_help_subcommand = true)]
#[command(disable_version_flag = true)]
#[command(disable_help_flag = true)]
pub(crate) struct Args {
    /// Check all files, not just those staged for addition.
    #[arg(long)]
    enforce_all: bool,
    /// Maximum allowed file size in KiB.
    #[arg(long = "maxkb", default_value = "500")]
    max_kb: u64,
    #[arg(value_name = "FILENAMES")]
    filenames: Vec<PathBuf>,
}

/// Runs the `check-added-large-files` hook.
pub(crate) async fn run(hook: &Hook, filenames: &[&Path]) -> anyhow::Result<HookOutput> {
    let args: Args = parse_hook_args(hook)?;
    let mut filenames = hook_filenames(&args.filenames, filenames).collect::<Vec<_>>();
    if !args.enforce_all {
        let added = staged_added_files(hook.work_dir())
            .await?
            .into_iter()
            .collect::<FxHashSet<_>>();
        filenames.retain(|file| added.contains(*file));
    }
    if filenames.is_empty() {
        return Ok(HookOutput::unchanged(0, Vec::new()));
    }

    let base = hook.project().relative_path().to_path_buf();
    let files = filenames
        .iter()
        .map(|file| file.to_path_buf())
        .collect::<Vec<_>>();

    // Small files pass regardless of Git attributes. Defer metadata errors until
    // we know whether Git LFS exempts the file.
    let candidates = tokio::task::spawn_blocking(move || {
        files
            .into_par_iter()
            .filter_map(|file| {
                let size = fs_err::metadata(base.join(&file)).map(|m| m.len().div_ceil(1024));
                match size {
                    Ok(size) if size <= args.max_kb => None,
                    _ => Some((file, size)),
                }
            })
            .collect::<Vec<_>>()
    })
    .await?;

    // With --enforce-all, check-attr must still reject paths outside the repository.
    // Git has already validated the paths of staged additions.
    let paths = if args.enforce_all {
        filenames
    } else {
        candidates.iter().map(|(file, _)| file.as_path()).collect()
    };
    let lfs_files = lfs_files(hook.work_dir(), &paths).await?;
    let mut output = Vec::new();
    for (file, size) in candidates {
        if lfs_files.contains(&file) {
            continue;
        }
        writeln!(
            output,
            "{} ({} KB) exceeds {} KB",
            file.display(),
            size?,
            args.max_kb
        )?;
    }
    Ok(HookOutput::unchanged(i32::from(!output.is_empty()), output))
}
