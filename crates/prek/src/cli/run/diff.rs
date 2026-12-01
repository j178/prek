use std::path::Path;

use anyhow::Result;

use crate::git;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RunChanges {
    /// No files changed, regardless of the hook's exit code.
    Unchanged,
    /// Changes need review and fail the group.
    Modified,
    /// No write report is available. Compare the worktree before and after the group.
    Unknown,
    /// The accepted fixes are already in the index.
    Staged,
}

/// Tracks project worktree changes across hook groups.
pub(super) struct DiffTracker<'a> {
    path: &'a Path,
    /// None until the first comparison, or after a known write invalidates it.
    baseline: Option<Vec<u8>>,
}

impl<'a> DiffTracker<'a> {
    pub(super) fn new(path: &'a Path, clean: bool) -> Self {
        let baseline = if clean { Some(Vec::new()) } else { None };
        Self { path, baseline }
    }

    /// Captures an unknown baseline before a group that requires diff tracking.
    pub(super) async fn prepare_for_group(
        &mut self,
        needs_diff: impl FnOnce() -> bool,
    ) -> Result<()> {
        if self.baseline.is_none() && needs_diff() {
            self.baseline = Some(git::diff_worktree(self.path).await?);
        }
        Ok(())
    }

    /// Returns whether the group left changes for review.
    pub(super) async fn finish_group(
        &mut self,
        changes: impl Iterator<Item = RunChanges>,
    ) -> Result<bool> {
        let mut needs_diff = false;
        for change in changes {
            match change {
                RunChanges::Modified | RunChanges::Staged => {
                    // A staged fix is alone in its group. Either write invalidates the baseline,
                    // but only an unstaged one should fail the group.
                    self.baseline = None;
                    return Ok(change == RunChanges::Modified);
                }
                RunChanges::Unknown => needs_diff = true,
                RunChanges::Unchanged => {}
            }
        }
        if !needs_diff {
            return Ok(false);
        }

        debug_assert!(
            self.baseline.is_some(),
            "hooks that do not report writes need a pre-run worktree baseline"
        );
        let current = git::diff_worktree(self.path).await?;
        // In release builds, a missing baseline must block the commit and allow stash restoration.
        let modified = self.baseline.as_ref() != Some(&current);
        self.baseline = Some(current);
        Ok(modified)
    }
}
