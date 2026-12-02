//! Machine-readable report for `prek run --output-format json`.

use std::fmt::Write as _;

use anyhow::Result;
use rustc_hash::FxHashSet;
use serde::Serialize;

use crate::hook::HookKey;
use crate::printer::Printer;
use crate::terminal::sanitize_output;

use super::run::{
    HookRunResult, ModificationScope, ProjectRunResult, RunStatus, ScheduledHook, SkipReason,
};

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
enum JsonStatus {
    Passed,
    /// The hook modified files and prek staged the verified fixes.
    Fixed,
    Failed,
    Skipped,
    DryRun,
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
enum JsonSkipReason {
    Explicit,
    NoFiles,
    /// An earlier failure stopped the run before this hook started.
    FailFast,
}

/// Which hooks are responsible for files changed while a priority group ran.
#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
enum JsonModification {
    /// Exactly one hook ran in the group, so it made the changes.
    Hook,
    /// Several hooks ran concurrently, so the changes cannot be attributed to one of them.
    Group,
}

#[derive(Serialize)]
struct JsonHook {
    /// Project path relative to the workspace root. Empty for the root project.
    project: String,
    id: String,
    name: String,
    alias: String,
    status: JsonStatus,
    skip_reason: Option<JsonSkipReason>,
    exit_code: i32,
    duration_secs: f64,
    files_modified: Option<JsonModification>,
    /// Captured output with terminal control sequences resolved and ANSI styles removed. Not parsed.
    output: String,
}

#[derive(Default, Serialize)]
pub(super) struct JsonReport {
    failed: bool,
    hooks: Vec<JsonHook>,
    #[serde(skip)]
    reported: FxHashSet<HookKey>,
}

impl JsonReport {
    pub(super) fn add(&mut self, project_result: &ProjectRunResult<'_>) {
        let project = project_result.project.relative_path().display().to_string();
        for group in &project_result.groups {
            for result in &group.results {
                self.reported.insert(result.hook.key());
                self.hooks
                    .push(JsonHook::new(&project, result, group.modification));
            }
        }
    }

    /// Completes the report. `selected` lists every hook chosen for the run, so hooks that
    /// fail-fast stopped before they started still appear.
    pub(super) fn finalize(mut self, failed: bool, selected: &[ScheduledHook]) -> Self {
        for hook in selected {
            if !self.reported.contains(&hook.key()) {
                self.hooks.push(JsonHook::not_started(hook));
            }
        }
        self.failed = failed;
        self
    }

    /// Writes the report. `changes_reverted` marks a run whose hook changes were discarded
    /// while restoring the worktree, which counts as a failure.
    pub(super) fn write(mut self, changes_reverted: bool, printer: Printer) -> Result<()> {
        self.failed |= changes_reverted;
        let json = serde_json::to_string_pretty(&self)?;
        writeln!(printer.stdout_important(), "{json}")?;
        Ok(())
    }
}

impl JsonHook {
    fn not_started(hook: &ScheduledHook) -> Self {
        Self {
            project: hook.project().relative_path().display().to_string(),
            id: hook.id.clone(),
            name: hook.name.clone(),
            alias: hook.alias.clone(),
            status: JsonStatus::Skipped,
            // An explicitly skipped hook keeps its own reason even when fail-fast stopped the run first.
            skip_reason: Some(match hook {
                ScheduledHook::Run(_) => JsonSkipReason::FailFast,
                ScheduledHook::Skip(_) => JsonSkipReason::Explicit,
            }),
            exit_code: 0,
            duration_secs: 0.0,
            files_modified: None,
            output: String::new(),
        }
    }

    fn new(project: &str, result: &HookRunResult, modification: Option<ModificationScope>) -> Self {
        let (status, skip_reason) = match result.status {
            RunStatus::Passed => (JsonStatus::Passed, None),
            RunStatus::Fixed => (JsonStatus::Fixed, None),
            RunStatus::Failed => (JsonStatus::Failed, None),
            RunStatus::DryRun => (JsonStatus::DryRun, None),
            RunStatus::Skipped(SkipReason::Explicit) => {
                (JsonStatus::Skipped, Some(JsonSkipReason::Explicit))
            }
            RunStatus::Skipped(SkipReason::NoFiles) => {
                (JsonStatus::Skipped, Some(JsonSkipReason::NoFiles))
            }
        };

        // Hooks that did not run cannot have modified files.
        let files_modified = if result.status.was_executed() {
            match modification {
                Some(ModificationScope::SingleHook) => Some(JsonModification::Hook),
                Some(ModificationScope::HookGroup) => Some(JsonModification::Group),
                None => None,
            }
        } else {
            None
        };

        Self {
            project: project.to_string(),
            id: result.hook.id.clone(),
            name: result.hook.name.clone(),
            alias: result.hook.alias.clone(),
            status,
            skip_reason,
            exit_code: result.exit_status,
            duration_secs: result.duration.as_secs_f64(),
            files_modified,
            output: anstream::adapter::strip_str(&sanitize_output(result.output.trim_ascii()))
                .to_string(),
        }
    }
}
