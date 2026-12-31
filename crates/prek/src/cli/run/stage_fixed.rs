use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use bstr::ByteSlice;
use prek_consts::env_vars::EnvVars;
use rustc_hash::FxHashSet;

use super::HookRunReporter;
use super::diff::RunChanges;
use crate::fs::CWD;
use crate::git;
use crate::hook::Hook;
use crate::hooks::{AfterRun, HookOutput, HookReport};

pub(super) fn supports_current_commit() -> Result<bool> {
    // A merge can select paths from MERGE_MSG that aren't in the staged diff.
    if git::is_in_merge_conflict()? {
        return Ok(false);
    }

    // Path-limited commits use a second index. Updating only the hook's
    // temporary index would leave a reverse diff after Git publishes the commit.
    let Some(index) = EnvVars::GIT_INDEX_FILE.os_str() else {
        return Ok(true);
    };

    let active = CWD.join(index);
    let Some(parent) = active.parent() else {
        return Ok(false);
    };
    let git_dir = git::git_dir()?;

    // Git reports a canonical git dir. Resolve directory aliases, not the
    // index itself: Git replaces this name even if the file has hard links.
    Ok(active.ends_with("index")
        && (parent == git_dir || dunce::canonicalize(parent).is_ok_and(|dir| dir == git_dir)))
}

/// The scheduler runs this hook alone in its project until its fixes have been staged.
pub(super) async fn run(
    hook: &Hook,
    matching: &[&Path],
    reporter: &HookRunReporter,
    execute: impl AsyncFn() -> Result<HookOutput>,
) -> Result<(HookOutput, RunChanges)> {
    let project = hook.project().path();
    let before = Snapshot::read(project).await?;
    let mut output = execute().await?;

    if let HookReport::Known { written, after } = &output.report {
        if written.is_empty() {
            return Ok((output, RunChanges::Unchanged));
        }
        if *after == AfterRun::NeedsReview {
            return Ok(review(output, "the hook could not resolve all findings"));
        }
    }

    let after = Snapshot::read(project).await?;
    let patch = match after.hook_diff(&before, project, matching, &output.report)? {
        HookDiff::Unchanged => return Ok((output, RunChanges::Unchanged)),
        HookDiff::NeedsReview(reason) => return Ok(review(output, reason)),
        HookDiff::Eligible(patch) => patch,
    };

    if !verify_fix(hook, &mut output, reporter, execute, &after).await? {
        return Ok(review(
            output,
            "the verification run did not pass without further changes",
        ));
    }

    git::stage_patch(patch)
        .await
        .context("Failed to stage hook fixes")?;
    Ok((output, RunChanges::Staged))
}

/// A verification run must both pass and leave the inspected patch and index intact.
async fn verify_fix(
    hook: &Hook,
    output: &mut HookOutput,
    reporter: &HookRunReporter,
    execute: impl AsyncFn() -> Result<HookOutput>,
    expected: &Snapshot,
) -> Result<bool> {
    let check = match &output.report {
        HookReport::Known {
            written,
            after: AfterRun::CheckWritten(check),
        } => check.run(hook, written, reporter).await?,
        HookReport::ExitCode if output.exit_status != 0 => execute().await?,
        _ => return Ok(true),
    };

    output.output.extend(check.output);
    output.exit_status = check.exit_status;
    Ok(check.exit_status == 0 && Snapshot::read(hook.project().path()).await? == *expected)
}

#[derive(PartialEq, Eq)]
struct Snapshot {
    index: Vec<u8>,
    worktree: Vec<u8>,
}

enum HookDiff<'a> {
    /// No Git-visible change and no reported write.
    Unchanged,
    /// Why prek cannot safely stage a fix.
    NeedsReview(&'static str),
    /// The patch only touches matching staged files. It may still need verification.
    Eligible(&'a [u8]),
}

impl Snapshot {
    async fn read(project: &Path) -> Result<Self> {
        // Wait for both commands even on error. A worktree diff can refresh
        // the index, so it must finish before we restore unstaged changes.
        let (index, worktree) =
            tokio::join!(git::staged_diff(project), git::worktree_patch(project));
        Ok(Self {
            index: index?,
            worktree: worktree?,
        })
    }

    fn hook_diff(
        &self,
        before: &Self,
        project: &Path,
        matching: &[&Path],
        report: &HookReport,
    ) -> Result<HookDiff<'_>> {
        if self.index != before.index {
            return Ok(HookDiff::NeedsReview("the hook changed the index itself"));
        }
        let written = report.written_files();
        if self.worktree == before.worktree {
            return Ok(match written {
                None | Some([]) => HookDiff::Unchanged,
                Some(_) => HookDiff::NeedsReview("no Git-visible fix"),
            });
        }
        if !before.worktree.is_empty() {
            return Ok(HookDiff::NeedsReview("there were already unstaged changes"));
        }
        if matches!(report, HookReport::Interrupted) {
            return Ok(HookDiff::NeedsReview("the hook was interrupted"));
        }

        Ok(match self.patch_for(project, matching, written)? {
            Some(patch) => HookDiff::Eligible(patch),
            None => {
                HookDiff::NeedsReview("the changes are not confined to the hook's staged files")
            }
        })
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
            .worktree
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

fn review(mut output: HookOutput, reason: &str) -> (HookOutput, RunChanges) {
    if !output.output.is_empty() && !output.output.ends_with(b"\n") {
        output.output.push(b'\n');
    }
    output.output.extend_from_slice(b"Fixes not staged: ");
    output.output.extend_from_slice(reason.as_bytes());
    output.output.push(b'\n');
    (output, RunChanges::Modified)
}
