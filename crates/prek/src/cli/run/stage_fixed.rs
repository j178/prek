use std::io::{Seek, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use bstr::ByteSlice;
use prek_consts::env_vars::{EnvVars, EnvVarsRead};
use rustc_hash::FxHashSet;

use super::HookRunReporter;
use super::diff::RunChanges;
use crate::fs::CWD;
use crate::git;
use crate::hook::Hook;
use crate::hooks::{self, AfterRun, HookOutput, HookReport};

pub(super) fn supports_current_commit() -> Result<bool> {
    // A merge can select paths from MERGE_MSG that aren't in the staged diff.
    if git::is_in_merge_conflict()? {
        return Ok(false);
    }

    // Path-limited commits use a second index. Updating only the hook's
    // temporary index would leave a reverse diff after Git publishes the commit.
    let Some(index) = EnvVars.var_os(EnvVars::GIT_INDEX_FILE) else {
        return Ok(true);
    };

    let active = CWD.join(index);
    let Some(parent) = active.parent() else {
        return Ok(false);
    };
    let git_dir = git::git_dir()?;

    // Git replaces the index by renaming its lockfile. Two hard links to the
    // same inode are different write destinations: compare the directory entry.
    Ok(active.ends_with("index")
        && (parent == git_dir || same_file::is_same_file(parent, git_dir).unwrap_or(false)))
}

/// The scheduler runs this hook alone until its fixes have been staged.
pub(super) async fn run(
    hook: &Hook,
    matching: &[&Path],
    reporter: &HookRunReporter,
    execute: impl AsyncFn() -> Result<HookOutput>,
) -> Result<(HookOutput, RunChanges)> {
    let before = Snapshot::read().await?;
    let mut output = execute().await?;

    let written = if let HookReport::Known { written, after } = &output.report {
        if written.is_empty() {
            return Ok((output, RunChanges::Unchanged));
        }
        if *after == AfterRun::NeedsReview {
            return Ok(review(output, "the hook could not resolve all findings"));
        }
        Some(written.as_slice())
    } else {
        None
    };

    let after = Snapshot::read().await?;
    if before.index != after.index {
        return Ok(review(output, "the hook changed the index itself"));
    }
    if before.diff == after.diff {
        if output.report.modified() {
            return Ok(review(output, "no Git-visible fix"));
        }
        return Ok((output, RunChanges::Unchanged));
    }
    if !before.diff.is_empty() {
        return Ok(review(output, "there were already unstaged changes"));
    }
    if output.report == HookReport::Interrupted {
        return Ok(review(output, "the hook was interrupted"));
    }

    let Some(patch) = after.patch_for(hook.project().path(), matching, written)? else {
        return Ok(review(
            output,
            "the changes are not confined to the hook's staged files",
        ));
    };

    let verification = match &output.report {
        HookReport::Known {
            written,
            after: AfterRun::CheckWritten,
        } => Some(hooks::check_fixes(hook, written, reporter).await?),
        HookReport::ExitCode if output.exit_status != 0 => Some(execute().await?),
        _ => None,
    };
    if let Some(verification) = verification {
        output.output.extend_from_slice(&verification.output);
        output.exit_status = verification.exit_status;

        if output.exit_status != 0 || Snapshot::read().await? != after {
            return Ok(review(
                output,
                "the verification run did not pass without further changes",
            ));
        }
    }

    stage(patch).await?;
    Ok((output, RunChanges::Staged))
}

#[derive(PartialEq, Eq)]
struct Snapshot {
    index: String,
    diff: Vec<u8>,
}

impl Snapshot {
    async fn read() -> Result<Self> {
        let index = git::write_tree()?;
        // A user's diff.context may be zero. git apply needs context for interior hunks.
        let diff = git::raw_diff_cmd()?
            .current_dir(git::root()?)
            .args(["--unified=3", "--binary", "--no-textconv", "--no-color"])
            .args(["--src-prefix=a/", "--dst-prefix=b/"])
            .args(["--submodule=short", "--ignore-submodules=none"])
            .output()
            .await?
            .stdout;

        Ok(Self { index, diff })
    }

    /// Validate paths from the very same diff that will be applied to the index.
    fn patch_for(
        &self,
        project: &Path,
        matching: &[&Path],
        written: Option<&[PathBuf]>,
    ) -> Result<Option<&[u8]>> {
        let mut allowed: FxHashSet<_> = matching.iter().map(|path| project.join(path)).collect();
        if let Some(written) = written {
            let written: FxHashSet<_> = written.iter().map(|path| project.join(path)).collect();
            if !written.is_subset(&allowed) {
                return Ok(None);
            }
            allowed = written;
        }

        // Git separates its NUL-delimited raw records from the binary patch with an empty field.
        let (raw, patch) = self
            .diff
            .split_once_str(b"\0\0")
            .context("Missing Git patch after raw diff")?;
        let root = git::root()?;
        for record in git::raw_diff_records(raw) {
            let record = record?;
            if record.is_gitlink() || !allowed.contains(&root.join(record.path)) {
                return Ok(None);
            }
        }

        if patch.is_empty() {
            return Ok(None);
        }
        Ok(Some(patch))
    }
}

/// Apply the inspected bytes, not a fresh read of the working files.
async fn stage(bytes: &[u8]) -> Result<()> {
    let mut file = tempfile::tempfile()?;
    file.write_all(bytes)?;
    file.rewind()?;

    git::git_cmd()?
        .current_dir(git::root()?)
        .args(["apply", "--cached", "--whitespace=nowarn", "-p1", "-"])
        .stdin(file)
        .output()
        .await
        .context("Failed to stage hook fixes")?;
    Ok(())
}

fn review(mut output: HookOutput, reason: &str) -> (HookOutput, RunChanges) {
    if !output.output.is_empty() && !output.output.ends_with(b"\n") {
        output.output.push(b'\n');
    }
    output.output.extend_from_slice(b"Fixes not staged: ");
    output.output.extend_from_slice(reason.as_bytes());
    output.output.push(b'\n');
    (output, RunChanges::Modified)
}
