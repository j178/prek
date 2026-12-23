//! Text reports are incremental. An optional JSON export is finalized after
//! worktree restoration, independently of the text format.

use anyhow::Result;

use crate::cli::{ExitStatus, RunArgs, RunOutputFormat};
use crate::config::Stage;
use crate::printer::Printer;

use super::run::{ProjectRunResult, ScheduledHook};
use super::{FileSelection, RunInput};
use json::JsonExport;

pub(super) use text::{ReportFilter, TextReport};

mod json;
mod text;

/// A report outlives the progress UI. Restoring unstaged changes can still
/// change the exit code after the last hook has finished.
pub(super) struct RunOutput {
    pub(super) printer: Printer,
    verbose: bool,
    format: RunOutputFormat,
    json: Option<JsonExport>,
}

impl RunOutput {
    pub(super) fn new(args: &RunArgs, verbose: bool, printer: Printer) -> Self {
        let printer = match (args.output_format, printer) {
            (RunOutputFormat::Concise, Printer::Default) => Printer::NoProgress,
            _ => printer,
        };
        let json = args
            .export_json
            .clone()
            .map(|path| JsonExport::new(path, args.stage, args.options.dry_run));
        Self {
            printer,
            verbose,
            format: args.output_format,
            json,
        }
    }

    pub(super) fn set_selection(&mut self, selection: &FileSelection) {
        if let Some(report) = &mut self.json {
            report.set_selection(selection);
        }
    }

    pub(super) fn changes_reverted(&mut self) {
        if let Some(report) = &mut self.json {
            report.changes_reverted = true;
        }
    }

    pub(super) fn set_stage(&mut self, stage: Option<Stage>) {
        if let Some(report) = &mut self.json {
            report.stage = stage;
        }
    }

    pub(super) fn start(&mut self, hooks: &[ScheduledHook], input: &RunInput) -> TextReport {
        if let Some(report) = &mut self.json {
            report.start(hooks, input);
        }
        TextReport::new(hooks, self.format, self.verbose, self.printer)
    }

    pub(super) fn record(&mut self, project: ProjectRunResult<'_>) {
        if let Some(report) = &mut self.json {
            report.record(project);
        }
    }

    pub(super) fn finish(self, status: ExitStatus) -> Result<ExitStatus> {
        if let Some(report) = self.json {
            report.write(status)?;
        }
        Ok(status)
    }
}
