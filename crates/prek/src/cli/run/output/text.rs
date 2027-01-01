//! Incremental text reports and their coordination with the live progress UI.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::Stdio;

use anyhow::Result;
use owo_colors::{OwoColorize, Styled};
use prek_consts::env_vars::EnvVars;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use unicode_width::UnicodeWidthStr;

use crate::cli::RunOutputFormat;
use crate::config::HideStatus;
use crate::git;
use crate::printer::{Printer, Stdout};
use crate::terminal::{USE_COLOR, sanitize_output};
use crate::workspace::Project;

use crate::cli::run::run::{
    HookGroupResult, HookRunResult, ModificationScope, ProjectRunResult, RunStatus, ScheduledHook,
    SkipReason,
};
use crate::cli::run::{
    DRY_RUN, FAILED, FIXED, HookRunReporter, PASSED, SKIPPED, project_status_marker,
};

#[derive(Clone, Copy, Eq, PartialEq)]
enum ReportTiming {
    AfterGroup,
    AfterLevel,
}

pub(crate) struct TextReport {
    pub(crate) progress: HookRunReporter,
    layout: StatusLayout,
    printer: Printer,
    verbose: bool,
    show_project_headers: bool,
    timing: ReportTiming,
}

impl TextReport {
    pub(super) fn new(
        hooks: &[ScheduledHook],
        format: RunOutputFormat,
        verbose: bool,
        printer: Printer,
    ) -> Self {
        let show_project_headers = hooks.iter().any(|hook| !hook.project().is_root());
        let layout = StatusLayout::new(format, hooks);
        let progress = HookRunReporter::new(printer, layout.bar_len(), show_project_headers);
        // Only a lone root project has no header. Headers include the final
        // project status, so they cannot be printed after an intermediate group.
        let timing = if !show_project_headers && progress.is_hidden() {
            ReportTiming::AfterGroup
        } else {
            ReportTiming::AfterLevel
        };
        Self {
            progress,
            layout,
            printer,
            verbose,
            show_project_headers,
            timing,
        }
    }

    pub(crate) fn on_project_complete(&self, result: &ProjectRunResult<'_>) {
        if result.has_visible_report() {
            self.progress
                .on_project_complete(result.project, result.failed());
        } else {
            self.progress.hide_project(result.project);
        }
    }

    fn render_project_header(&self, project: &Project, failed: bool) -> Result<()> {
        self.progress.suspend(|| {
            writeln!(
                self.printer.stdout(),
                "{} {}",
                project_status_marker(failed),
                project.display_name().cyan().bold()
            )
        })?;

        Ok(())
    }

    pub(crate) fn on_group_complete(
        &self,
        group: &HookGroupResult,
        filter: ReportFilter<'_>,
    ) -> Result<()> {
        if self.timing == ReportTiming::AfterGroup {
            self.progress.clear_completed();
            self.render_group(group, "", filter)?;
            anstream::stdout().flush()?;
            return Ok(());
        }

        for result in &group.results {
            let status = result.status;
            match status {
                RunStatus::Passed | RunStatus::Fixed | RunStatus::Failed
                    if filter.shows(status) =>
                {
                    self.progress.on_run_result(&result.hook, status);
                }
                RunStatus::Passed | RunStatus::Fixed | RunStatus::Failed => {
                    self.progress.hide_run_result(&result.hook);
                }
                RunStatus::DryRun | RunStatus::Skipped(_) => {}
            }
        }
        Ok(())
    }

    pub(crate) fn write_project(&self, project_result: &ProjectRunResult<'_>) -> Result<()> {
        if self.timing == ReportTiming::AfterGroup {
            // Writing log files between groups could affect later hooks and
            // their file modification checks.
            for group in &project_result.groups {
                self.write_group_logs(group)?;
            }
            return Ok(());
        }

        let show_project_header = self.show_project_headers && project_result.has_visible_report();
        if show_project_header {
            self.render_project_header(project_result.project, project_result.failed())?;
        }
        let hook_prefix = if show_project_header { "  " } else { "" };

        for group in &project_result.groups {
            self.write_group(group, hook_prefix, project_result.report_filter)?;
        }

        Ok(())
    }

    fn write_group(
        &self,
        group: &HookGroupResult,
        hook_prefix: &str,
        filter: ReportFilter<'_>,
    ) -> Result<()> {
        self.progress.clear_completed();
        self.write_group_logs(group)?;
        self.progress
            .suspend(|| self.render_group(group, hook_prefix, filter))?;

        Ok(())
    }

    fn write_group_logs(&self, group: &HookGroupResult) -> Result<()> {
        for result in &group.results {
            if result.shows_details(self.verbose) {
                result.write_log_file()?;
            }
        }
        Ok(())
    }

    fn render_group(
        &self,
        group: &HookGroupResult,
        hook_prefix: &str,
        filter: ReportFilter<'_>,
    ) -> Result<()> {
        // A silent run still writes hook logs, but can skip formatting the
        // captured output for the terminal.
        if self.printer == Printer::Silent {
            return Ok(());
        }
        let group_results = &group.results;
        let modifications_belong_to_single_hook =
            group.modification == Some(ModificationScope::SingleHook);
        let show_group_failure = group.shows_group_failure(filter);

        // Hooks that did not run cannot have modified files, so report them outside
        // the modification group.
        let mut visible_results = group_results
            .iter()
            .filter(|result| filter.shows(result.status))
            .filter(|result| !show_group_failure || result.status.was_executed())
            .peekable();
        let mut first_result = true;
        let group_output_prefix = if show_group_failure {
            Some(format!("{hook_prefix}{}", "  │ ".dimmed()))
        } else {
            None
        };
        if show_group_failure {
            self.write_status(
                "Files were modified by following hooks",
                hook_prefix,
                RunStatus::Failed,
            )?;
        }

        while let Some(result) = visible_results.next() {
            let status = result.status;

            let connector = if show_group_failure {
                if visible_results.peek().is_none() {
                    "  └ "
                } else if first_result {
                    "  ┌ "
                } else {
                    "  │ "
                }
            } else {
                ""
            };
            first_result = false;
            let prefix = format!("{hook_prefix}{connector}");
            self.write_status(&result.hook.name, &prefix, status)?;

            if !status.is_skipped() && result.shows_details(self.verbose) {
                self.render_hook_details(
                    result,
                    hook_prefix,
                    group_output_prefix.as_deref(),
                    modifications_belong_to_single_hook,
                )?;
            }
        }

        if show_group_failure {
            for result in group_results {
                if !result.status.was_executed() && filter.shows(result.status) {
                    self.write_status(&result.hook.name, hook_prefix, result.status)?;
                }
            }
        }

        Ok(())
    }

    fn stdout(&self, status: RunStatus) -> Stdout {
        if status.is_failure() {
            self.printer.stdout_important()
        } else {
            self.printer.stdout()
        }
    }

    fn write_status(&self, name: &str, prefix: &str, status: RunStatus) -> std::fmt::Result {
        // Printer handles each write separately. Keep ANSI sequences intact
        // so it can strip styling when stdout is redirected.
        let line = self.layout.format(name, prefix, status);
        writeln!(self.stdout(status), "{line}")
    }

    fn render_hook_details(
        &self,
        result: &HookRunResult,
        hook_prefix: &str,
        group_output_prefix: Option<&str>,
        modified_files: bool,
    ) -> Result<()> {
        let detail_prefix = group_output_prefix.unwrap_or(hook_prefix);
        let mut stdout = self.stdout(result.status);

        writeln!(
            stdout,
            "{detail_prefix}{}",
            format!("- hook id: {}", result.hook.id).dimmed()
        )?;
        if !result.hook.alias.is_empty() && result.hook.alias != result.hook.id {
            writeln!(
                stdout,
                "{detail_prefix}{}",
                format!("- hook alias: {}", result.hook.alias).dimmed()
            )?;
        }
        if let Some(description) = result.hook.description.as_deref()
            && let Some(description) = description.trim().lines().next()
        {
            let description = description.trim_end().trim_end_matches('.');
            writeln!(
                stdout,
                "{detail_prefix}{}",
                format!("- description: {description}").dimmed()
            )?;
        }
        if self.verbose || result.hook.verbose {
            writeln!(
                stdout,
                "{detail_prefix}{}",
                format!("- duration: {:.2?}s", result.duration.as_secs_f64()).dimmed()
            )?;
        }
        if result.execution.exit_status != 0 {
            writeln!(
                stdout,
                "{detail_prefix}{}",
                format!("- exit code: {}", result.execution.exit_status).dimmed()
            )?;
        }
        if modified_files {
            writeln!(
                stdout,
                "{detail_prefix}{}",
                "- files were modified by this hook".dimmed()
            )?;
        }

        let output = result.execution.output.trim_ascii();
        if output.is_empty() || result.hook.log_file.is_some() {
            return Ok(());
        }
        let text = sanitize_output(output);
        if text.is_empty() {
            return Ok(());
        }

        let separator = if group_output_prefix.is_some() {
            format!("{hook_prefix}{}", "  │".dimmed())
        } else {
            String::new()
        };
        writeln!(stdout, "{separator}")?;
        for line in text.lines() {
            if line.is_empty() {
                writeln!(stdout, "{separator}")?;
            } else if let Some(group_output_prefix) = group_output_prefix {
                writeln!(stdout, "{group_output_prefix}{line}")?;
            } else {
                writeln!(stdout, "{hook_prefix}  {line}")?;
            }
        }

        Ok(())
    }

    pub(crate) async fn finish(&self, root: &Path, show_diff: bool) -> Result<()> {
        self.progress.on_complete();
        // The patch is streamed directly to stdout, bypassing the printer.
        if show_diff && self.printer != Printer::Silent {
            self.render_final_diff(root).await?;
        }
        Ok(())
    }

    async fn render_final_diff(&self, root: &Path) -> Result<()> {
        let color = if *USE_COLOR {
            "--color=always"
        } else {
            "--color=never"
        };
        let mut child = git::git_cmd()?
            .current_dir(root)
            .arg("--no-pager")
            .arg("diff")
            .hidden_args(["--no-ext-diff"])
            .arg(color)
            .arg("--")
            .arg(root)
            .stdout(Stdio::piped())
            .spawn()?;
        let mut diff = child.stdout.take().expect("stdout was configured as piped");

        // Delay the heading until Git produces output, without buffering the whole patch.
        let mut buffer = [0; 4096];
        let len = diff.read(&mut buffer).await?;
        if len > 0 {
            if EnvVars::is_under_ci() {
                writeln!(
                    self.printer.stdout(),
                    "{}",
                    indoc::formatdoc! {
                        "\n{}: Some hooks made changes to the files.
                        If you are seeing this message in CI, reproduce locally with: `{}`
                        To run prek as part of Git workflow, use `{}` to set up Git shims.\n",
                        "hint".yellow().bold(),
                        "prek run --all-files".cyan(),
                        "prek install".cyan()
                    }
                )?;
            }

            writeln!(
                self.printer.stdout_important(),
                "All changes made by hooks:"
            )?;

            let mut stdout = tokio::io::stdout();
            stdout.write_all(&buffer[..len]).await?;
            tokio::io::copy(&mut diff, &mut stdout).await?;
            stdout.flush().await?;
        }

        // Git errors are already written to stderr; an empty stdout alone is not conclusive.
        let status = child.wait().await?;
        if len == 0 && status.success() {
            writeln!(
                self.printer.stdout_important(),
                "Hooks made changes, but the final diff is empty; later hooks may have reverted them."
            )?;
        }

        Ok(())
    }
}

impl ProjectRunResult<'_> {
    fn has_visible_report(&self) -> bool {
        self.groups
            .iter()
            .any(|group| group.has_visible_report(self.report_filter))
    }
}

impl HookGroupResult {
    fn shows_group_failure(&self, filter: ReportFilter<'_>) -> bool {
        self.modification == Some(ModificationScope::HookGroup) && filter.shows(RunStatus::Failed)
    }

    fn has_visible_report(&self, filter: ReportFilter<'_>) -> bool {
        self.shows_group_failure(filter)
            || self
                .results
                .iter()
                .any(|result| filter.shows(result.status))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ReportFilter<'a> {
    hidden_statuses: &'a [HideStatus],
}

impl<'a> ReportFilter<'a> {
    pub(crate) fn new(hidden_statuses: &'a [HideStatus]) -> Self {
        Self { hidden_statuses }
    }

    fn shows(self, status: RunStatus) -> bool {
        let Some(hide_status) = status.hide_status() else {
            return true;
        };
        !self.hidden_statuses.contains(&hide_status)
    }
}

impl RunStatus {
    fn hide_status(self) -> Option<HideStatus> {
        match self {
            Self::Passed | Self::Fixed => Some(HideStatus::Passed),
            Self::Failed => Some(HideStatus::Failed),
            Self::Skipped(_) => Some(HideStatus::Skipped),
            Self::DryRun => None,
        }
    }

    pub(crate) fn label(self) -> Styled<&'static str> {
        match self {
            Self::Passed => PASSED,
            Self::Fixed => FIXED,
            Self::Failed => FAILED,
            Self::DryRun => DRY_RUN,
            Self::Skipped(_) => SKIPPED,
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Skipped(SkipReason::NoFiles) => "(no files to check)",
            Self::Passed
            | Self::Fixed
            | Self::Failed
            | Self::DryRun
            | Self::Skipped(SkipReason::Explicit) => "",
        }
    }
}

enum StatusLayout {
    PreCommit { columns: usize },
    Concise,
}

impl StatusLayout {
    fn new(format: RunOutputFormat, hooks: &[ScheduledHook]) -> Self {
        if matches!(format, RunOutputFormat::Concise) {
            return Self::Concise;
        }
        let name_len = hooks
            .iter()
            .map(|hook| hook.name.width())
            .max()
            .unwrap_or(0);
        let widest_status = RunStatus::Skipped(SkipReason::NoFiles);
        let status_width = widest_status.suffix().width() + widest_status.label().inner().width();
        let columns = std::cmp::max(
            79,
            // Hook name...(no files to check)Skipped
            name_len + 3 + status_width,
        );
        Self::PreCommit { columns }
    }

    fn bar_len(&self) -> usize {
        match self {
            Self::PreCommit { columns } => columns - RunStatus::Passed.label().inner().width(),
            Self::Concise => 0,
        }
    }

    fn format(&self, hook_name: &str, prefix: &str, status: RunStatus) -> String {
        let suffix = status.suffix();
        let status_line = status.label();
        let prefix_width = prefix.width();
        let prefix = if prefix.is_empty() {
            String::new()
        } else {
            prefix.dimmed().to_string()
        };
        match self {
            Self::PreCommit { columns } => {
                let used_width =
                    prefix_width + hook_name.width() + suffix.width() + status_line.inner().width();
                let dots = ".".repeat(columns.saturating_sub(used_width));
                format!("{prefix}{hook_name}{}{suffix}{status_line}", dots.green())
            }
            Self::Concise => {
                let space = if suffix.is_empty() { "" } else { " " };
                format!("{prefix}{status_line} {hook_name}{space}{suffix}")
            }
        }
    }
}

impl HookRunResult {
    fn shows_details(&self, verbose: bool) -> bool {
        verbose || self.hook.verbose || self.status.is_failure()
    }

    fn write_log_file(&self) -> Result<()> {
        let Some(file) = self.hook.log_file.as_deref() else {
            return Ok(());
        };
        let output = self.execution.output.trim_ascii();
        if output.is_empty() {
            return Ok(());
        }

        let file = Path::new(file);
        let file = if file.is_relative() {
            self.hook.project().config_dir().join(file)
        } else {
            file.to_path_buf()
        };
        let mut file = fs_err::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)?;
        file.write_all(output)?;
        file.flush()?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_leave_no_room_for_padding() {
        let layout = StatusLayout::PreCommit { columns: 10 };
        let long_name = "this hook name is definitely longer than ten columns";
        let line = layout.format(long_name, "", RunStatus::Failed);
        assert_eq!(
            anstream::adapter::strip_str(&line).to_string(),
            format!("{long_name}Failed")
        );
    }
}
