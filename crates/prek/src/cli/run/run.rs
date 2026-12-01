use std::fmt::Write as _;
use std::io::Write as _;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::slice;
use std::sync::Arc;

use anyhow::{Context, Result};
use asyncband::semaphore::Semaphore;
use futures_util::TryStreamExt;
use futures_util::future::join_all;
use futures_util::stream::FuturesUnordered;
use owo_colors::OwoColorize;
use prek_consts::env_vars::{EnvVars, EnvVarsRead};
use prek_identify::{TagSet, tags_from_path};
use rustc_hash::{FxBuildHasher, FxHashMap};
use tracing::{debug, error, trace};

use crate::cli::reporter::HookInitReporter;
use crate::cli::run::diff::{DiffTracker, RunChanges};
use crate::cli::run::filter::{RunInputMode, stage_uses_message_file_input};
use crate::cli::run::install::install_hooks;
use crate::cli::run::stash::{RestoreOutcome, WorktreeStash};
use crate::cli::run::{
    CollectOptions, FileSelection, FileTagCache, GroupFilters, HookFileFilter, ProjectFiles,
    RunFileIndex, RunInput, Selectors, collect_run_input,
};
use crate::cli::{ExitStatus, RunArgs, RunExtraArgs, RunOptions, RunOutputFormat, flag};
use crate::concurrency::HOOK_CONCURRENCY;
use crate::config::{HideStatus, PassFilenames, Stage};
use crate::fs::CWD;
use crate::hook::{Hook, InstalledHook};
use crate::printer::Printer;
use crate::settings::FilesystemOptions;
use crate::store::Store;
use crate::workspace::{HookInitFilters, Project, Workspace};
use crate::{fs, git, hooks, warn_user};

use super::json::JsonReport;
use super::output::{ReportFilter, RunReport};
use super::selector::HookSelection;
use super::stage_fixed;

#[derive(Clone)]
pub(super) enum HookPlan<T> {
    Run(T),
    Skip(Arc<Hook>),
}

impl<T> HookPlan<T> {
    fn as_run(&self) -> Option<&T> {
        match self {
            Self::Run(hook) => Some(hook),
            Self::Skip(_) => None,
        }
    }
}

impl<T> Deref for HookPlan<T>
where
    T: Deref<Target = Hook>,
{
    type Target = Hook;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Run(hook) => hook,
            Self::Skip(hook) => hook,
        }
    }
}

type SelectedHook = HookPlan<Arc<Hook>>;
pub(super) type ScheduledHook = HookPlan<InstalledHook>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunOrigin {
    /// A direct CLI run leaves fixes for review, even with `--stage pre-commit`.
    Command,
    /// An installed Git hook. Only `pre-commit` may stage fixes.
    GitHook,
}

pub(crate) async fn run(
    store: &Store,
    config: Option<PathBuf>,
    args: RunArgs,
    origin: RunOrigin,
    refresh: bool,
    verbose: bool,
    printer: Printer,
) -> Result<ExitStatus> {
    let RunArgs {
        options,
        stage: hook_stage,
        groups,
        required_groups,
        no_groups,
    } = args;
    options.validate()?;
    let RunOptions {
        includes,
        skips,
        file_selection,
        show_diff_on_failure,
        fail_fast,
        no_fail_fast,
        dry_run,
        hide_status,
        no_hide_status,
        output_format,
        extra: extra_args,
    } = options;

    let selection: FileSelection = file_selection.into();
    let fail_fast = flag(fail_fast, no_fail_fast);
    let hide_status = if no_hide_status {
        Some([].as_slice())
    } else if hide_status.is_empty() {
        None
    } else {
        Some(hide_status.as_slice())
    };

    // Prevent recursive post-checkout hooks.
    if hook_stage == Some(Stage::PostCheckout)
        && EnvVars.is_set(EnvVars::PREK_INTERNAL__SKIP_POST_CHECKOUT)
    {
        if output_format == RunOutputFormat::Json {
            JsonReport::default().write(false, printer)?;
        }
        return Ok(ExitStatus::Success);
    }

    let requires_clean_worktree = selection.requires_clean_worktree();
    let worktree = if requires_clean_worktree {
        // Status paths are repository-relative, so the worktree query can start
        // before repository discovery finishes. Preserve discovery errors first.
        let (root, status) = tokio::join!(
            tokio::task::spawn_blocking(git::root),
            git::worktree_status(&CWD),
        );
        let root = root??;
        let mut status = status?;
        if status.unmerged {
            anyhow::bail!(
                "Found unresolved merge conflicts. Resolve the conflicts, stage the files with `git add`, and try again"
            );
        }

        for path in status.unstaged.iter_mut().chain(&mut status.intent_to_add) {
            *path = root.join(&*path);
        }

        Some(status)
    } else {
        git::root()?;
        None
    };

    let filesystem = FilesystemOptions::user()?;

    let workspace_root = Workspace::find_root(config.as_deref(), &CWD)?;
    let selectors = Selectors::load(&includes, &skips, &workspace_root)?;
    let group_filters = GroupFilters::parse(&groups, &required_groups, &no_groups)?;
    let has_group_filters = group_filters.has_filters();
    let workspace = Workspace::discover(store, workspace_root, config, Some(&selectors), refresh)?;

    if let Some(status) = &worktree {
        workspace.check_configs_staged(&status.unstaged)?;
    }

    // JSON mode must not draw progress or styled text while hooks are prepared.
    let setup_printer = match output_format {
        RunOutputFormat::Text | RunOutputFormat::Concise => printer,
        RunOutputFormat::Json => Printer::Silent,
    };
    let reporter = HookInitReporter::new(setup_printer);
    let hooks = {
        let write_guard = store.write_lock().await?;
        write_guard.track_configs(workspace.config_files())?;

        workspace
            .init_hooks(
                &write_guard,
                HookInitFilters::new(Some(&selectors), Some(&group_filters)),
                Some(&reporter),
            )
            .await
            .context("Failed to init hooks")?
    };

    let mut selected_hooks = Vec::new();
    for hook in hooks {
        let hook = match selectors.select_hook(&hook) {
            HookSelection::Selected => HookPlan::Run(Arc::new(hook)),
            HookSelection::Skipped => HookPlan::Skip(Arc::new(hook)),
            HookSelection::NotSelected => continue,
        };

        if group_filters.matches_hook(&hook) {
            selected_hooks.push(hook);
        }
    }

    selectors.report_unused();
    group_filters.report_unused();

    if selected_hooks.is_empty() {
        writeln!(
            printer.stderr(),
            "{}: No hooks found after filtering with the given selectors",
            "error".red().bold(),
        )?;

        if selectors.has_project_selectors() {
            writeln!(
                printer.stderr(),
                "\n{} If you just added a project configuration, try rerunning your command with the `{}` flag to rescan the workspace.",
                "hint:".bold().yellow(),
                "--refresh".cyan(),
            )?;
        }

        return Ok(ExitStatus::Failure);
    }

    let (stage_filter, input_mode) =
        infer_stage_and_input_mode(hook_stage, has_group_filters, &selected_hooks, &selectors);
    if let Some(stage_filter) = stage_filter {
        selected_hooks.retain(|h| h.stages.contains(stage_filter));
    } else {
        // Group selection without an explicit stage uses normal file input, so
        // hooks that can only consume Git message files cannot run correctly.
        selected_hooks.retain(|hook| !uses_only_message_file_input(hook));
    }

    if selected_hooks.is_empty() {
        if let Some(stage) = hook_stage
            && origin == RunOrigin::Command
            && selectors.includes_only_hook_targets()
        {
            writeln!(
                printer.stderr(),
                "{}: No hooks matching `{}` run at stage `{stage}`",
                "error".red().bold(),
                includes.join("`, `"),
            )?;
            return Ok(ExitStatus::Failure);
        }

        if let Some(stage) = stage_filter {
            debug!("No hooks found for stage {stage} after filtering, exit early");
            if output_format == RunOutputFormat::Json {
                JsonReport::default().write(false, printer)?;
            }
        } else {
            warn_user!(
                "all hooks selected by group filters require `commit-msg` or `prepare-commit-msg` stage and were not run; pass `--stage commit-msg` or `--stage prepare-commit-msg` to run them"
            );
            return Ok(ExitStatus::Failure);
        }

        return Ok(ExitStatus::Success);
    }

    debug!(
        "Hooks going to run: {:?}",
        selected_hooks.iter().map(|h| &h.id).collect::<Vec<_>>()
    );

    let stage_fixes = origin == RunOrigin::GitHook
        && hook_stage == Some(Stage::PreCommit)
        && matches!(selection, FileSelection::Default)
        && !dry_run
        && selected_hooks
            .iter()
            .filter_map(HookPlan::as_run)
            .any(|hook| hook.stage_fixed)
        && stage_fixed::supports_current_commit()?;

    // Clear any unstaged changes from the git working directory.
    let stash = if let Some(status) = worktree
        && status
            .unstaged
            .iter()
            .any(|path| path.starts_with(workspace.root()))
    {
        Some(
            WorktreeStash::save(
                store,
                workspace.root(),
                status,
                output_format != RunOutputFormat::Json,
            )
            .context("Failed to clean work tree")?,
        )
    } else {
        None
    };

    let (from_ref, to_ref) = selection.refs();
    set_env_vars(stage_filter, from_ref, to_ref, &extra_args);

    let result = async {
        let input = collect_run_input(
            workspace.root(),
            CollectOptions {
                input_mode,
                selection,
                commit_msg_filename: extra_args.commit_msg_filename,
                include_deleted: selected_hooks
                    .iter()
                    .filter_map(HookPlan::as_run)
                    .any(|hook| hook.include_deleted),
            },
        )
        .await
        .context("Failed to collect files")?;

        // Change to the workspace root directory.
        std::env::set_current_dir(workspace.root()).with_context(|| {
            format!(
                "Failed to change directory to `{}`",
                workspace.root().display()
            )
        })?;

        let file_index = RunFileIndex::new(
            &input,
            workspace.all_projects(),
            selected_hooks
                .iter()
                .filter_map(HookPlan::as_run)
                .map(AsRef::as_ref),
        );
        let installed_hooks = ensure_hooks_installed(
            store,
            setup_printer,
            &workspace,
            &input,
            &file_index,
            selected_hooks,
        )
        .await?;

        run_hooks(
            &workspace,
            &input,
            &file_index,
            &installed_hooks,
            store,
            show_diff_on_failure,
            output_format,
            fail_fast,
            dry_run,
            hide_status,
            filesystem.as_ref(),
            requires_clean_worktree,
            stage_fixes,
            verbose,
            printer,
        )
        .await
    }
    .await;

    let restore = match stash {
        Some(stash) => stash.restore(),
        None => Ok(RestoreOutcome::Restored),
    };
    let (mut outcome, changes_reverted) = match (result, restore) {
        (result, Ok(RestoreOutcome::Restored)) => (result?, false),
        (result, Ok(RestoreOutcome::HookChangesReverted)) => {
            let mut outcome = result?;
            outcome.status = ExitStatus::Failure;
            (outcome, true)
        }
        (Ok(_), Err(err)) => return Err(err),
        (Err(err), Err(restore_err)) => {
            return Err(anyhow::anyhow!(
                "{err:#}\n\nWorktree restoration also failed:\n{restore_err:#}"
            ));
        }
    };

    // The JSON report is written last so that it reflects a failed worktree restoration.
    if let Some(json_report) = outcome.json_report.take() {
        json_report.write(changes_reverted, printer)?;
    }
    Ok(outcome.status)
}

fn infer_stage_and_input_mode(
    explicit_stage: Option<Stage>,
    has_group_filters: bool,
    selected_hooks: &[SelectedHook],
    selectors: &Selectors,
) -> (Option<Stage>, RunInputMode) {
    if let Some(stage) = explicit_stage {
        return (Some(stage), RunInputMode::from(stage));
    }

    if has_group_filters {
        return (None, RunInputMode::Files);
    }

    // Preserve legacy direct-hook execution: try `manual` only when the user
    // named hooks directly and none of those hooks can run as `pre-commit`.
    let has_runnable_pre_commit_hook = selected_hooks
        .iter()
        .filter_map(HookPlan::as_run)
        .any(|hook| hook.stages.contains(Stage::PreCommit));
    let stage = if selectors.includes_only_hook_targets() && !has_runnable_pre_commit_hook {
        Stage::Manual
    } else {
        Stage::PreCommit
    };

    (Some(stage), RunInputMode::from(stage))
}

fn uses_only_message_file_input(hook: &Hook) -> bool {
    !hook.stages.is_empty() && hook.stages.iter().all(stage_uses_message_file_input)
}

// `pre-commit` sets these environment variables for other git hooks.
fn set_env_vars(
    stage: Option<Stage>,
    from_ref: Option<&str>,
    to_ref: Option<&str>,
    args: &RunExtraArgs,
) {
    unsafe {
        std::env::set_var("PRE_COMMIT", "1");
        if let Some(stage) = stage {
            std::env::set_var(EnvVars::PREK_HOOK_STAGE, stage.as_ref());
        } else {
            std::env::remove_var(EnvVars::PREK_HOOK_STAGE);
        }

        if let Some(source) = &args.prepare_commit_message_source {
            std::env::set_var("PRE_COMMIT_COMMIT_MSG_SOURCE", source);
        }
        if let Some(object) = &args.commit_object_name {
            std::env::set_var("PRE_COMMIT_COMMIT_OBJECT_NAME", object);
        }

        if let Some(from_ref) = from_ref {
            std::env::set_var("PRE_COMMIT_ORIGIN", from_ref);
            std::env::set_var(EnvVars::PRE_COMMIT_FROM_REF, from_ref);
        } else if to_ref.is_some() {
            // Root pushes have no base, even if the parent process supplied one.
            std::env::remove_var("PRE_COMMIT_ORIGIN");
            std::env::remove_var(EnvVars::PRE_COMMIT_FROM_REF);
        }
        if let Some(to_ref) = to_ref {
            std::env::set_var("PRE_COMMIT_SOURCE", to_ref);
            std::env::set_var(EnvVars::PRE_COMMIT_TO_REF, to_ref);
        }

        if let Some(upstream) = &args.pre_rebase_upstream {
            std::env::set_var("PRE_COMMIT_PRE_REBASE_UPSTREAM", upstream);
        }
        if let Some(branch) = &args.pre_rebase_branch {
            std::env::set_var("PRE_COMMIT_PRE_REBASE_BRANCH", branch);
        }

        if let Some(branch) = &args.local_branch {
            std::env::set_var("PRE_COMMIT_LOCAL_BRANCH", branch);
        }
        if let Some(branch) = &args.remote_branch {
            std::env::set_var("PRE_COMMIT_REMOTE_BRANCH", branch);
        }
        if let Some(name) = &args.remote_name {
            std::env::set_var("PRE_COMMIT_REMOTE_NAME", name);
        }
        if let Some(url) = &args.remote_url {
            std::env::set_var("PRE_COMMIT_REMOTE_URL", url);
        }

        if let Some(checkout) = &args.checkout_type {
            std::env::set_var("PRE_COMMIT_CHECKOUT_TYPE", checkout);
        }

        if let Some(is_squash_merge) = &args.is_squash_merge {
            std::env::set_var("PRE_COMMIT_IS_SQUASH_MERGE", is_squash_merge);
        }

        if let Some(command) = &args.rewrite_command {
            std::env::set_var("PRE_COMMIT_REWRITE_COMMAND", command);
        }
    }
}

/// Ensure installable hooks have environments and return the form expected by the runner.
///
/// Hooks that do not need an environment are returned as-is. Hooks that will be skipped,
/// either explicitly or because they have no matching input, are returned without resolving
/// an environment; `run_hook` reports them before trying to execute them.
async fn ensure_hooks_installed<'paths>(
    store: &Store,
    printer: Printer,
    workspace: &Workspace,
    input: &'paths RunInput,
    file_index: &RunFileIndex<'paths>,
    hooks: Vec<SelectedHook>,
) -> Result<Vec<ScheduledHook>> {
    let runnable_env_hooks = select_runnable_env_hooks(workspace, input, file_index, &hooks)?;
    let mut installed_by_hook = FxHashMap::default();

    if !runnable_env_hooks.is_empty() {
        let installed_hooks =
            install_hooks(runnable_env_hooks, &store.write_lock().await?, printer).await?;

        for installed_hook in installed_hooks {
            installed_by_hook.insert(installed_hook.key(), installed_hook);
        }
    }

    Ok(hooks
        .into_iter()
        .map(|hook| match hook {
            HookPlan::Run(hook) => HookPlan::Run(
                installed_by_hook
                    .remove(&hook.key())
                    .unwrap_or_else(|| InstalledHook::NoNeedInstall(hook)),
            ),
            HookPlan::Skip(hook) => HookPlan::Skip(hook),
        })
        .collect())
}

/// Return installable hooks that should run for this input.
///
/// Filtering happens before consulting the install cache so skipped hooks do not
/// scan or health-check environments that they cannot use in this run.
fn select_runnable_env_hooks<'paths>(
    workspace: &Workspace,
    input: &'paths RunInput,
    file_index: &RunFileIndex<'paths>,
    hooks: &[SelectedHook],
) -> Result<Vec<Arc<Hook>>> {
    #[allow(clippy::mutable_key_type)]
    let mut project_to_hooks: FxHashMap<&Project, Vec<Arc<Hook>>> =
        FxHashMap::with_capacity_and_hasher(workspace.all_projects().len(), FxBuildHasher);
    for hook in hooks.iter().filter_map(HookPlan::as_run) {
        if !hook.needs_install_env() {
            continue;
        }

        project_to_hooks
            .entry(hook.project())
            .or_default()
            .push(hook.clone());
    }

    let mut runnable_env_hooks = Vec::with_capacity(hooks.len());
    let tag_cache = file_index.tag_cache();

    for project in workspace.all_projects() {
        match input {
            RunInput::Files(_) => {
                let Some(mut hooks) = project_to_hooks.remove(project.as_ref()) else {
                    continue;
                };

                let project_files = file_index.project_files(project);
                hooks.retain(|hook| {
                    hook.always_run || project_files.has_matching_file(hook, tag_cache)
                });
                runnable_env_hooks.extend(hooks);
            }
            RunInput::MessageFile(_) => {
                let Some(hooks) = project_to_hooks.remove(project.as_ref()) else {
                    continue;
                };

                let project_input = ProjectHookInput::new(input, project, file_index)?;
                for hook in hooks {
                    if hook.always_run || project_input.matches_hook(&hook, tag_cache) {
                        runnable_env_hooks.push(hook);
                    }
                }
            }
        }
    }

    Ok(runnable_env_hooks)
}

#[allow(clippy::fn_params_excessive_bools)]
async fn run_hooks<'paths>(
    workspace: &Workspace,
    input: &'paths RunInput,
    file_index: &RunFileIndex<'paths>,
    hooks: &[ScheduledHook],
    store: &Store,
    show_diff_on_failure: bool,
    output_format: RunOutputFormat,
    fail_fast: Option<bool>,
    dry_run: bool,
    hide_status: Option<&[HideStatus]>,
    filesystem: Option<&FilesystemOptions>,
    worktree_cleaned: bool,
    stage_fixes: bool,
    verbose: bool,
    printer: Printer,
) -> Result<RunOutcome> {
    debug_assert!(!hooks.is_empty(), "No hooks to run");

    // Group hooks by project to run them in order of their depth in the workspace.
    #[allow(clippy::mutable_key_type)]
    let mut project_to_hooks: FxHashMap<&Project, Vec<ScheduledHook>> =
        FxHashMap::with_capacity_and_hasher(hooks.len(), FxBuildHasher);
    for hook in hooks {
        project_to_hooks
            .entry(hook.project())
            .or_default()
            .push(hook.clone());
    }

    let show_project_headers =
        project_to_hooks.len() > 1 || project_to_hooks.keys().any(|project| !project.is_root());
    // JSON mode renders nothing through the text report, so stdout only carries the document.
    let mut json_report = match output_format {
        RunOutputFormat::Text | RunOutputFormat::Concise => None,
        RunOutputFormat::Json => Some(JsonReport::default()),
    };
    let report_printer = if json_report.is_some() {
        Printer::Silent
    } else {
        printer
    };
    let report = RunReport::new(
        hooks,
        verbose,
        show_project_headers,
        output_format,
        report_printer,
    );
    let runner = HookRunner {
        store,
        report: &report,
        stage_fixes,
        dry_run,
    };

    let mut summary = RunSummary::default();

    for level_projects in workspace
        .all_projects()
        .chunk_by(|a, b| a.depth() == b.depth())
    {
        let clean_baseline = worktree_cleaned && !summary.modified_files;
        let mut project_runs = Vec::new();

        for project in level_projects {
            let Some(hooks) = project_to_hooks.remove(project.as_ref()) else {
                continue;
            };

            let project_fail_fast = fail_fast
                .or_else(|| project.config().fail_fast)
                .unwrap_or(false);

            project_runs.push(ProjectRun {
                project,
                report_filter: ReportFilter::new(
                    hide_status
                        .or(project.config().hide_status.as_deref())
                        .or_else(|| filesystem.and_then(|fs| fs.hide_status.as_deref()))
                        .unwrap_or_default(),
                ),
                project_fail_fast,
                groups: group_hooks(hooks, stage_fixes),
            });
        }

        if project_runs.is_empty() {
            continue;
        }

        let project_results = runner
            .run_project_level(project_runs, input, file_index, clean_baseline)
            .await?;

        let mut stop_after_level = false;
        for project_result in project_results {
            stop_after_level |= project_result.stop_after_level;
            summary.include(&project_result);
            if let Some(json_report) = &mut json_report {
                json_report.add(&project_result);
            }
            report.write_project(project_result)?;
        }

        if stop_after_level {
            break;
        }
    }

    let failed = summary.failed;
    let status = report
        .finish(summary, workspace, show_diff_on_failure)
        .await?;
    let json_report = json_report.map(|json_report| json_report.finalize(failed, hooks));

    Ok(RunOutcome {
        status,
        json_report,
    })
}

/// Result of running hooks. The JSON report is not written yet, because the worktree
/// restoration that follows can still turn a passing run into a failure.
struct RunOutcome {
    status: ExitStatus,
    json_report: Option<JsonReport>,
}

struct ProjectRun<'project> {
    project: &'project Project,
    report_filter: ReportFilter<'project>,
    project_fail_fast: bool,
    groups: Vec<Vec<ScheduledHook>>,
}

pub(super) struct ProjectRunResult<'project> {
    pub(super) project: &'project Project,
    pub(super) report_filter: ReportFilter<'project>,
    pub(super) groups: Vec<HookGroupResult>,
    stop_after_level: bool,
}

impl ProjectRunResult<'_> {
    pub(super) fn failed(&self) -> bool {
        self.groups.iter().any(HookGroupResult::failed)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum ModificationScope {
    SingleHook,
    HookGroup,
}

pub(super) struct HookGroupResult {
    pub(super) results: Vec<HookRunResult>,
    pub(super) modification: Option<ModificationScope>,
}

impl HookGroupResult {
    fn new(mut results: Vec<HookRunResult>, modified_files: bool) -> Self {
        let modification = if modified_files {
            let mut executed = results
                .iter_mut()
                .filter(|result| result.status.was_executed());
            match (executed.next(), executed.next()) {
                (Some(only), None) => {
                    only.status = RunStatus::Failed;
                    Some(ModificationScope::SingleHook)
                }
                _ => Some(ModificationScope::HookGroup),
            }
        } else {
            None
        };

        // Completion order is nondeterministic; reports and logs use config order.
        results.sort_unstable_by_key(|result| result.hook.idx);

        Self {
            results,
            modification,
        }
    }

    fn hook_fail_fast(&self) -> bool {
        self.results.iter().any(|result| {
            result.status.was_executed()
                && result.hook.fail_fast
                && (self.modification.is_some() || result.status.is_failure())
        })
    }

    fn failed(&self) -> bool {
        self.modification.is_some() || self.results.iter().any(|result| result.status.is_failure())
    }

    fn should_stop_project(&self, project_fail_fast: bool) -> bool {
        self.failed() && (project_fail_fast || self.hook_fail_fast())
    }
}

#[derive(Default)]
pub(super) struct RunSummary {
    pub(super) failed: bool,
    pub(super) modified_files: bool,
}

impl RunSummary {
    fn include(&mut self, result: &ProjectRunResult<'_>) {
        self.failed |= result.failed();
        self.modified_files |= result
            .groups
            .iter()
            .any(|group| group.modification.is_some());
    }
}

struct HookRunner<'a> {
    store: &'a Store,
    report: &'a RunReport,
    stage_fixes: bool,
    dry_run: bool,
}

impl HookRunner<'_> {
    async fn run_project_level<'project, 'paths>(
        &self,
        project_runs: Vec<ProjectRun<'project>>,
        input: &'paths RunInput,
        file_index: &RunFileIndex<'paths>,
        clean_baseline: bool,
    ) -> Result<Vec<ProjectRunResult<'project>>> {
        let semaphore = Rc::new(Semaphore::new(*HOOK_CONCURRENCY));
        let runs = project_runs.into_iter().map(|project_run| {
            let semaphore = Rc::clone(&semaphore);
            async move {
                let result = self
                    .run_project(project_run, input, file_index, clean_baseline, semaphore)
                    .await?;
                self.report.on_project_complete(&result);
                Ok(result)
            }
        });

        // Keep reports in project order. Even on error, let siblings finish
        // staging before the caller restores unstaged edits.
        join_all(runs).await.into_iter().collect()
    }

    async fn run_project<'project, 'paths>(
        &self,
        project_run: ProjectRun<'project>,
        input: &'paths RunInput,
        file_index: &RunFileIndex<'paths>,
        clean_baseline: bool,
        semaphore: Rc<Semaphore>,
    ) -> Result<ProjectRunResult<'project>> {
        let project_input = ProjectHookInput::new(input, project_run.project, file_index)?;
        trace!(
            "Files for project `{}` after filtered: {}",
            project_run.project,
            project_input.len()
        );

        let mut diff_tracker = DiffTracker::new(project_run.project.path(), clean_baseline);

        let mut groups = Vec::new();
        let mut stop_after_level = false;

        for group_hooks in project_run.groups {
            let group = self
                .observe_group(
                    group_hooks,
                    &project_input,
                    file_index.tag_cache(),
                    Rc::clone(&semaphore),
                    &mut diff_tracker,
                )
                .await?;

            self.report
                .on_group_complete(&group, project_run.report_filter)?;
            stop_after_level = group.should_stop_project(project_run.project_fail_fast);
            groups.push(group);

            if stop_after_level {
                break;
            }
        }

        Ok(ProjectRunResult {
            project: project_run.project,
            report_filter: project_run.report_filter,
            groups,
            stop_after_level,
        })
    }

    async fn observe_group(
        &self,
        group_hooks: Vec<ScheduledHook>,
        project_input: &ProjectHookInput<'_, '_>,
        tag_cache: &FileTagCache,
        semaphore: Rc<Semaphore>,
        diff_tracker: &mut DiffTracker<'_>,
    ) -> Result<HookGroupResult> {
        let group_requires_diff_tracking = !self.dry_run
            && group_hooks.iter().filter_map(HookPlan::as_run).any(|hook| {
                hook.requires_diff_tracking() && !(self.stage_fixes && hook.stage_fixed)
            });
        diff_tracker
            .prepare_for_group(group_requires_diff_tracking)
            .await?;

        let group_results = self
            .run_hook_group(group_hooks, project_input, tag_cache, semaphore)
            .await?;

        let modified = diff_tracker
            .finish_group(group_results.iter().map(|result| result.changes))
            .await?;
        Ok(HookGroupResult::new(group_results, modified))
    }

    async fn run_hook_group(
        &self,
        group_hooks: Vec<ScheduledHook>,
        project_input: &ProjectHookInput<'_, '_>,
        tag_cache: &FileTagCache,
        semaphore: Rc<Semaphore>,
    ) -> Result<Vec<HookRunResult>> {
        debug!(
            "Running hook group: {:?}",
            group_hooks.iter().map(|hook| &hook.id).collect::<Vec<_>>()
        );

        let workspace_read_only = group_hooks
            .iter()
            .filter_map(HookPlan::as_run)
            .all(|hook| hook.is_workspace_read_only());
        let builtin_count = group_hooks
            .iter()
            .filter_map(HookPlan::as_run)
            .filter(|hook| hook.builtin().is_some())
            .take(2)
            .count();
        let cache = if workspace_read_only && builtin_count > 1 {
            hooks::FileReadCache::new()
        } else {
            hooks::FileReadCache::default()
        };

        let runs = FuturesUnordered::new();
        for hook in group_hooks {
            runs.push(self.run_hook(
                hook,
                project_input,
                tag_cache,
                Rc::clone(&semaphore),
                &cache,
            ));
        }

        runs.try_collect().await
    }

    async fn run_hook(
        &self,
        hook: ScheduledHook,
        project_input: &ProjectHookInput<'_, '_>,
        tag_cache: &FileTagCache,
        semaphore: Rc<Semaphore>,
        cache: &hooks::FileReadCache,
    ) -> Result<HookRunResult> {
        let installed_hook = match &hook {
            HookPlan::Run(hook) => hook,
            HookPlan::Skip(_) => return Ok(HookRunResult::skipped(hook)),
        };

        let _permit = if self.dry_run {
            None
        } else {
            Some(semaphore.acquire(1).await)
        };

        let stage_fixes = self.stage_fixes && installed_hook.stage_fixed;
        let mut input = project_input.run_input_for_hook(installed_hook, tag_cache, stage_fixes);
        let matched = input.matched();
        trace!(
            matched,
            filenames = input.filenames().len(),
            "Files for hook `{}` after filtering",
            hook.id,
        );

        if !matched && !installed_hook.always_run {
            return Ok(HookRunResult::no_files(hook));
        }

        let start = std::time::Instant::now();
        let (hook_output, changes) = if self.dry_run {
            (
                hooks::HookOutput::unchanged(0, dry_run_hook(installed_hook, input.filenames())),
                RunChanges::Unchanged,
            )
        } else {
            input.shuffle();

            let matching = input.filenames();
            let filenames = if installed_hook.pass_filenames == PassFilenames::None {
                &[]
            } else {
                matching
            };
            let execute =
                || installed_hook.run(self.store, filenames, &self.report.progress, cache);
            if stage_fixes {
                stage_fixed::run(installed_hook, matching, &self.report.progress, execute)
                    .await
                    .with_context(|| format!("Failed to stage fixes for `{installed_hook}`"))?
            } else {
                let output = execute()
                    .await
                    .with_context(|| format!("Failed to run hook `{installed_hook}`"))?;
                let changes = match output.report.written_files() {
                    Some([]) => RunChanges::Unchanged,
                    Some(_) => RunChanges::Modified,
                    None if installed_hook.is_workspace_read_only() => RunChanges::Unchanged,
                    None => RunChanges::Unknown,
                };
                (output, changes)
            }
        };

        let hooks::HookOutput {
            exit_status,
            output,
            ..
        } = hook_output;

        let duration = start.elapsed();

        let run_status = if self.dry_run {
            RunStatus::DryRun
        } else if changes == RunChanges::Staged {
            RunStatus::Fixed
        } else if exit_status == 0 {
            RunStatus::Passed
        } else {
            RunStatus::Failed
        };

        Ok(HookRunResult {
            hook,
            status: run_status,
            duration,
            exit_status,
            output,
            changes,
        })
    }
}

/// Start with equal-priority groups. Merge adjacent implicit read-only groups and give hooks
/// that stage fixes a group of their own.
fn group_hooks(mut hooks: Vec<ScheduledHook>, stage_fixes: bool) -> Vec<Vec<ScheduledHook>> {
    hooks.sort_by_key(|hook| (hook.priority(), hook.idx));

    let mut groups: Vec<Vec<ScheduledHook>> = Vec::new();
    let mut hooks = hooks.into_iter().peekable();
    let mut merge_next = false;
    let stages =
        |hook: &ScheduledHook| stage_fixes && hook.as_run().is_some_and(|hook| hook.stage_fixed);

    while let Some(hook) = hooks.next() {
        if stages(&hook) {
            groups.push(vec![hook]);
            merge_next = false;
            continue;
        }

        let priority = hook.priority();
        let mut group = vec![hook];

        while let Some(hook) = hooks.next_if(|hook| hook.priority() == priority && !stages(hook)) {
            group.push(hook);
        }

        // Check the entire priority group before merging: an explicit priority
        // can coincide with an implicit one, including a hook that writes files.
        let can_merge = group.iter().all(|hook| {
            hook.priority.is_none() && hook.as_run().is_none_or(|hook| hook.is_read_only())
        });

        if can_merge
            && merge_next
            && let Some(previous) = groups.last_mut()
        {
            previous.extend(group);
        } else {
            groups.push(group);
        }

        merge_next = can_merge;
    }

    groups
}

enum ProjectHookInput<'index, 'paths> {
    Files(&'index ProjectFiles<'paths>),
    MessageFile {
        hook_arg: PathBuf,
        tags: Option<TagSet>,
    },
}

impl<'index, 'paths> ProjectHookInput<'index, 'paths> {
    fn new(
        input: &'paths RunInput,
        project: &Project,
        file_index: &'index RunFileIndex<'paths>,
    ) -> Result<Self> {
        match input {
            RunInput::Files(_) => Ok(Self::Files(file_index.project_files(project))),
            RunInput::MessageFile(path) => {
                let tags = match tags_from_path(path) {
                    Ok(tags) => Some(tags),
                    Err(err) => {
                        error!(filename = ?path.display(), error = %err, "Failed to get tags");
                        None
                    }
                };

                Ok(Self::MessageFile {
                    hook_arg: fs::normalize_path(fs::relative_to(path, project.path())?),
                    tags,
                })
            }
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Files(project_files) => project_files.len(),
            Self::MessageFile { .. } => 1,
        }
    }

    fn run_input_for_hook(
        &self,
        hook: &Hook,
        tag_cache: &FileTagCache,
        stage_fixes: bool,
    ) -> HookRunInput<'_> {
        match self {
            Self::Files(project_files) => {
                // Auto-staging needs the exact matches even when the command takes no arguments.
                if hook.pass_filenames == PassFilenames::None && !stage_fixes {
                    HookRunInput::WithoutFilenames {
                        matched: hook.always_run
                            || project_files.has_matching_file(hook, tag_cache),
                    }
                } else {
                    HookRunInput::Filenames(project_files.matching_filenames(hook, tag_cache))
                }
            }
            Self::MessageFile { hook_arg, .. } => {
                let matched = self.matches_hook(hook, tag_cache);
                if matched && hook.pass_filenames != PassFilenames::None {
                    HookRunInput::Filename(hook_arg)
                } else {
                    HookRunInput::WithoutFilenames { matched }
                }
            }
        }
    }

    fn matches_hook(&self, hook: &Hook, tag_cache: &FileTagCache) -> bool {
        match self {
            Self::Files(project_files) => project_files.has_matching_file(hook, tag_cache),
            Self::MessageFile { hook_arg, tags } => {
                // `commit-msg` and `prepare-commit-msg` receive Git's special message file,
                // which can live outside a project root, so it bypasses project ownership
                // filtering. Hook-level `files`/`exclude`/`types` filters still apply.
                let hook_filter = HookFileFilter::new(hook);
                hook_filter.matches_filename(hook_arg) && hook_filter.matches_tags(tags.as_ref())
            }
        }
    }
}

enum HookRunInput<'a> {
    Filenames(Vec<&'a Path>),
    Filename(&'a Path),
    WithoutFilenames { matched: bool },
}

impl<'a> HookRunInput<'a> {
    /// Collected matches, including those used only to scope auto-staging.
    fn filenames(&self) -> &[&'a Path] {
        match self {
            Self::Filenames(filenames) => filenames,
            Self::Filename(filename) => slice::from_ref(filename),
            Self::WithoutFilenames { .. } => &[],
        }
    }

    fn matched(&self) -> bool {
        match self {
            Self::WithoutFilenames { matched } => *matched,
            _ => !self.filenames().is_empty(),
        }
    }

    fn shuffle(&mut self) {
        // Shuffle the files so that they more evenly fill out the xargs
        // partitions, but do it deterministically in case a hook cares about ordering.
        const SEED: u64 = 1_542_676_187;
        if let Self::Filenames(filenames) = self {
            let mut rng = fastrand::Rng::with_seed(SEED);
            rng.shuffle(filenames);
        }
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(super) enum RunStatus {
    Passed,
    Fixed,
    Failed,
    DryRun,
    Skipped(SkipReason),
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub(super) enum SkipReason {
    Explicit,
    NoFiles,
}

impl RunStatus {
    pub(super) fn is_failure(self) -> bool {
        self == Self::Failed
    }

    pub(super) fn was_executed(self) -> bool {
        matches!(self, Self::Passed | Self::Fixed | Self::Failed)
    }

    pub(super) fn is_skipped(self) -> bool {
        matches!(self, Self::Skipped(_))
    }
}

pub(super) struct HookRunResult {
    pub(super) hook: ScheduledHook,
    pub(super) status: RunStatus,
    pub(super) duration: std::time::Duration,
    pub(super) exit_status: i32,
    pub(super) output: Vec<u8>,
    changes: RunChanges,
}

impl HookRunResult {
    fn skipped(hook: ScheduledHook) -> Self {
        Self::not_run(hook, SkipReason::Explicit)
    }

    fn no_files(hook: ScheduledHook) -> Self {
        Self::not_run(hook, SkipReason::NoFiles)
    }

    fn not_run(hook: ScheduledHook, reason: SkipReason) -> Self {
        Self {
            hook,
            status: RunStatus::Skipped(reason),
            duration: std::time::Duration::ZERO,
            exit_status: 0,
            output: Vec::new(),
            changes: RunChanges::Unchanged,
        }
    }
}

fn dry_run_hook(hook: &InstalledHook, filenames: &[&Path]) -> Vec<u8> {
    if filenames.is_empty() {
        return Vec::new();
    }

    let mut output = format!("`{hook}` would be run on {} files:\n", filenames.len()).into_bytes();
    for filename in filenames {
        writeln!(output, "- {}", filename.display()).expect("writing to a Vec cannot fail");
    }

    output
}
