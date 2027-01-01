use std::fmt::Write;

use anyhow::Result;
use owo_colors::OwoColorize;

use crate::cli::ExitStatus;
use crate::printer::Printer;
use crate::store::Store;

pub(crate) fn dir(store: &Store, printer: Printer) -> Result<ExitStatus> {
    writeln!(
        printer.stdout_important(),
        "{}",
        store.path().display().cyan()
    )?;
    Ok(ExitStatus::Success)
}
