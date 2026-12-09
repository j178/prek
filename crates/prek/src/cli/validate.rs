use std::fmt::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use owo_colors::OwoColorize;

use crate::cli::ExitStatus;
use crate::config::read_manifest;
use crate::fs::Simplified;
use crate::printer::{Printer, display_error};
use crate::store::Store;
use crate::warn_user;
use crate::workspace::Project;

enum Coverage {
    Complete,
    Partial,
}

pub(crate) async fn validate_configs(
    store: &Store,
    configs: Vec<PathBuf>,
    full: bool,
    printer: Printer,
) -> Result<ExitStatus> {
    validate_files(configs, "configs", printer, async |path| {
        let skipped = Project::from_config_file(path.into(), None)?
            .validate_hooks(store, full)
            .await
            .with_context(|| format!("Failed to validate hooks in `{}`", path.user_display()))?;
        if skipped == 0 {
            return Ok(Coverage::Complete);
        }
        let noun = if skipped == 1 {
            "repository"
        } else {
            "repositories"
        };
        warn_user!(
            "Skipped hooks from {skipped} uncached {noun} in `{}`. Use `--full` to validate them.",
            path.user_display()
        );
        Ok(Coverage::Partial)
    })
    .await
}

pub(crate) async fn validate_manifest(
    manifests: Vec<PathBuf>,
    printer: Printer,
) -> Result<ExitStatus> {
    validate_files(manifests, "manifests", printer, async |path| {
        for hook in read_manifest(path)?.hooks {
            hook.validate(path).with_context(|| {
                format!("Invalid hook `{}` in `{}`", hook.id, path.user_display())
            })?;
        }
        Ok(Coverage::Complete)
    })
    .await
}

async fn validate_files(
    paths: Vec<PathBuf>,
    kind: &str,
    printer: Printer,
    validate: impl AsyncFn(&Path) -> Result<Coverage>,
) -> Result<ExitStatus> {
    let mut status = ExitStatus::Success;
    let mut checked = kind;

    if paths.is_empty() {
        warn_user!("No {kind} to check");
        return Ok(ExitStatus::Success);
    }

    for path in paths {
        match validate(&path).await {
            Ok(Coverage::Complete) => {}
            Ok(Coverage::Partial) => checked = "available hooks",
            Err(err) => {
                writeln!(printer.stderr(), "{}", display_error(&err))?;
                status = ExitStatus::Failure;
            }
        }
    }

    if status == ExitStatus::Success {
        writeln!(
            printer.stderr(),
            "{}: All {checked} are valid",
            "success".green().bold()
        )?;
    }

    Ok(status)
}
