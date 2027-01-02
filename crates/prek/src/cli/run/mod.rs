use owo_colors::{Style, Styled};

pub(crate) use filter::{
    CollectOptions, FileSelection, FileTagCache, FileTagFilter, HookFileFilter, ProjectFiles,
    RunFileIndex, RunInput, collect_run_input,
};
pub(crate) use install::{InstallCache, install_hooks};
pub(crate) use reporter::{HookRunReporter, project_status_marker};
pub(crate) use run::{RunOrigin, WorktreeCheck, run};
pub(crate) use selector::{ConfiguredHook, GroupFilters, SelectorSource, Selectors};

mod diff;
mod filter;
mod install;
mod output;
mod reporter;
#[allow(clippy::module_inception)]
mod run;
mod selector;
mod stage_fixed;
mod stash;

const PASSED: Styled<&str> = Style::new().green().reversed().style("Passed");
const FIXED: Styled<&str> = Style::new().green().reversed().style("Fixed (staged)");
const FAILED: Styled<&str> = Style::new().red().reversed().style("Failed");
const SKIPPED: Styled<&str> = Style::new().cyan().reversed().style("Skipped");
const DRY_RUN: Styled<&str> = Style::new().yellow().reversed().style("Dry Run");
