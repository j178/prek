//! Text format and progress settings shared by all stages of a run.

use crate::cli::{RunArgs, RunOutputFormat};
use crate::printer::Printer;

use super::run::ScheduledHook;

pub(super) use text::{ReportFilter, TextReport};

mod text;

pub(super) struct RunOutput {
    pub(super) printer: Printer,
    verbose: bool,
    format: RunOutputFormat,
}

impl RunOutput {
    pub(super) fn new(args: &RunArgs, verbose: bool, printer: Printer) -> Self {
        let printer = match (args.output_format, printer) {
            (RunOutputFormat::Concise, Printer::Default) => Printer::NoProgress,
            _ => printer,
        };
        Self {
            printer,
            verbose,
            format: args.output_format,
        }
    }

    pub(super) fn start(self, hooks: &[ScheduledHook]) -> TextReport {
        TextReport::new(hooks, self.format, self.verbose, self.printer)
    }
}
