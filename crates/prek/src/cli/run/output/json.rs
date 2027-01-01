//! Versioned run report. The order and membership come from the plan, even
//! when fail-fast prevents later hooks or whole projects from starting.

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use rustc_hash::FxHashMap;
use serde::Serialize;

use crate::cli::ExitStatus;
use crate::cli::run::run::{
    HookRunResult, ModificationScope, ProjectRunResult, RunStatus, ScheduledHook, SkipReason,
};
use crate::cli::run::{FileSelection, RunInput};
use crate::config::{Language, Stage};
use crate::fs::CWD;
use crate::hook::{HookKey, Repo};
use crate::hooks::HookReport;
use crate::terminal::sanitize_output;
use crate::version;

pub(super) struct JsonExport {
    path: PathBuf,
    started_at: Instant,
    pub(super) stage: Option<Stage>,
    selection: &'static str,
    dry_run: bool,
    input_file_count: usize,
    pub(super) changes_reverted: bool,
    selected: Vec<ScheduledHook>,
    results: FxHashMap<HookKey, Outcome>,
}

impl JsonExport {
    pub(super) fn new(path: PathBuf, stage: Option<Stage>, dry_run: bool) -> Self {
        Self {
            path,
            started_at: Instant::now(),
            stage,
            selection: "default",
            dry_run,
            input_file_count: 0,
            changes_reverted: false,
            selected: Vec::new(),
            results: FxHashMap::default(),
        }
    }

    pub(super) fn set_selection(&mut self, selection: &FileSelection) {
        self.selection = match selection {
            FileSelection::Default => "default",
            FileSelection::All { .. } => "all",
            FileSelection::Diff { .. } => "diff",
            FileSelection::Explicit { .. } => "explicit",
        };
    }

    pub(super) fn start(&mut self, hooks: &[ScheduledHook], input: &RunInput) {
        self.selected.extend_from_slice(hooks);
        self.input_file_count = match input {
            RunInput::Files(files) => files.len(),
            RunInput::MessageFile(_) => 1,
        };
    }

    pub(super) fn record(&mut self, project: ProjectRunResult<'_>) {
        for group in project.groups {
            for result in group.results {
                let outcome = Outcome::from_result(&result, self.started_at, group.modification);
                self.results.insert(result.hook.key(), outcome);
            }
        }
    }

    pub(super) fn write(mut self, status: ExitStatus) -> Result<()> {
        let run = RunInfo {
            exit_code: status.code(),
            duration_secs: self.started_at.elapsed().as_secs_f64(),
            stage: self.stage,
            file_selection: self.selection,
            dry_run: self.dry_run,
            input_file_count: self.input_file_count,
            changes_reverted: self.changes_reverted,
        };
        let mut summary = Summary::default();
        let mut hooks = Vec::with_capacity(self.selected.len());
        for hook in &self.selected {
            let outcome = match (hook, self.results.remove(&hook.key())) {
                (_, Some(outcome)) => outcome,
                (ScheduledHook::Skip(_), None) => Outcome::skipped(SkipReason::Explicit),
                (ScheduledHook::Run(_), None) => Outcome::NotRun {
                    reason: "fail-fast",
                },
            };
            summary.include(&outcome);
            hooks.push(Hook::new(hook, outcome));
        }
        let report = Report {
            schema_version: 1,
            prek_version: version::version().version,
            run,
            summary,
            hooks,
        };
        if self.path.as_os_str() == "-" {
            return report
                .write_to(io::stdout().lock())
                .context("Failed to export JSON report to stdout");
        }

        // Hooks run from the workspace root, which may differ from the caller's cwd.
        let path = CWD.join(self.path);
        report
            .write_file(&path)
            .with_context(|| format!("Failed to export JSON report to `{}`", path.display()))
    }
}

#[derive(Serialize)]
struct Report<'a> {
    schema_version: u32,
    prek_version: String,
    run: RunInfo,
    summary: Summary,
    hooks: Vec<Hook<'a>>,
}

impl Report<'_> {
    fn write_to(&self, writer: impl Write) -> Result<()> {
        let mut writer = io::BufWriter::new(writer);
        serde_json::to_writer_pretty(&mut writer, self)?;
        writeln!(writer)?;
        writer.flush()?;
        Ok(())
    }

    fn write_file(&self, path: &Path) -> Result<()> {
        // Readers should see either the previous report or the complete new run.
        let parent = path.parent().context("Missing report directory")?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        self.write_to(&mut file)?;
        file.persist(path)?;
        Ok(())
    }
}

#[derive(Serialize)]
struct RunInfo {
    exit_code: u8,
    duration_secs: f64,
    stage: Option<Stage>,
    file_selection: &'static str,
    dry_run: bool,
    input_file_count: usize,
    changes_reverted: bool,
}

#[derive(Default, Serialize)]
struct Summary {
    passed: usize,
    failed: usize,
    fixed: usize,
    skipped: usize,
    dry_run: usize,
    not_run: usize,
}

impl Summary {
    fn include(&mut self, outcome: &Outcome) {
        match outcome {
            Outcome::Passed(_) => self.passed += 1,
            Outcome::Failed(_) => self.failed += 1,
            Outcome::Fixed(_) => self.fixed += 1,
            Outcome::Skipped { .. } => self.skipped += 1,
            Outcome::DryRun { .. } => self.dry_run += 1,
            Outcome::NotRun { .. } => self.not_run += 1,
        }
    }
}

#[derive(Serialize)]
struct Hook<'a> {
    project: String,
    id: &'a str,
    name: &'a str,
    alias: Option<&'a str>,
    repo: String,
    rev: Option<&'a str>,
    language: Language,
    implementation: &'static str,
    groups: &'a BTreeSet<String>,
    priority: Option<u32>,
    #[serde(flatten)]
    outcome: Outcome,
}

impl<'a> Hook<'a> {
    fn new(hook: &'a ScheduledHook, outcome: Outcome) -> Self {
        let (repo, rev) = match hook.repo() {
            Repo::Remote { url, rev, .. } => (repo_source(url), Some(rev.as_str())),
            Repo::Local => ("local".to_owned(), None),
            Repo::Meta => ("meta".to_owned(), None),
            Repo::Builtin => ("builtin".to_owned(), None),
        };
        let implementation = if hook.builtin().is_some() {
            "builtin"
        } else if matches!(hook.repo(), Repo::Meta) {
            "meta"
        } else {
            "language"
        };
        Self {
            project: if hook.project().is_root() {
                ".".to_owned()
            } else {
                hook.project().relative_path().display().to_string()
            },
            id: &hook.id,
            name: &hook.name,
            alias: if hook.alias.is_empty() {
                None
            } else {
                Some(&hook.alias)
            },
            repo,
            rev,
            language: hook.language,
            implementation,
            groups: &hook.groups,
            priority: hook.priority,
            outcome,
        }
    }
}

// CI often publishes the report. Never copy URL credentials or signed query
// parameters into repository metadata.
fn repo_source(source: &str) -> String {
    if let Ok(mut url) = url::Url::parse(source)
        && url.has_host()
    {
        let _ = url.set_password(None);
        let _ = url.set_username("");
        url.set_query(None);
        url.set_fragment(None);
        return url.into();
    }
    if source.contains("://") {
        return "remote".to_owned();
    }
    let source = source
        .split_once(['?', '#'])
        .map_or(source, |(path, _)| path);
    source
        .rsplit_once('@')
        .map_or(source, |(_, path)| path)
        .to_owned()
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
enum Outcome {
    Passed(Execution),
    Failed(Execution),
    Fixed(Execution),
    Skipped { reason: &'static str },
    DryRun { filename_count: usize },
    NotRun { reason: &'static str },
}

#[derive(Serialize)]
struct Execution {
    exit_code: Option<i32>,
    start_offset_secs: Option<f64>,
    duration_secs: f64,
    filename_count: usize,
    modification_scope: Option<&'static str>,
    written_files: Option<Vec<String>>,
    output: String,
}

impl Outcome {
    fn skipped(reason: SkipReason) -> Self {
        Self::Skipped {
            reason: match reason {
                SkipReason::Explicit => "explicit",
                SkipReason::NoFiles => "no-files",
            },
        }
    }

    fn from_result(
        result: &HookRunResult,
        start: Instant,
        modification: Option<ModificationScope>,
    ) -> Self {
        let execution = || {
            let output = &result.execution;
            let text = sanitize_output(&output.output);
            Execution {
                exit_code: if matches!(output.report, HookReport::Interrupted) {
                    None
                } else {
                    Some(output.exit_status)
                },
                start_offset_secs: result
                    .started_at
                    .map(|time| time.duration_since(start).as_secs_f64()),
                duration_secs: result.duration.as_secs_f64(),
                filename_count: result.filename_count,
                modification_scope: modification.map(|scope| match scope {
                    ModificationScope::SingleHook => "hook",
                    ModificationScope::HookGroup => "group",
                }),
                written_files: output.report.written_files().map(|paths| {
                    paths
                        .iter()
                        .map(|path| path.display().to_string())
                        .collect()
                }),
                output: anstream::adapter::strip_str(&text).to_string(),
            }
        };
        match result.status {
            RunStatus::Passed => Self::Passed(execution()),
            RunStatus::Failed => Self::Failed(execution()),
            RunStatus::Fixed => Self::Fixed(execution()),
            RunStatus::Skipped(reason) => Self::skipped(reason),
            RunStatus::DryRun => Self::DryRun {
                filename_count: result.filename_count,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::repo_source;

    /// CI artifacts can expose credentials embedded in a remote URL.
    #[test]
    fn repository_metadata_omits_credentials() {
        assert_eq!(
            repo_source("https://user:secret@example.org/org/hooks?key=secret#fragment"),
            "https://example.org/org/hooks"
        );
        assert_eq!(
            repo_source("git@example.org:org/hooks.git"),
            "example.org:org/hooks.git"
        );
        assert_eq!(repo_source("https://user:secret@"), "remote");
    }
}
