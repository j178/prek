use std::ffi::OsString;
use std::fmt::Write;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anstream::eprintln;
use anyhow::{Context, Result};
use itertools::Itertools;
use owo_colors::{OwoColorize, Style};
use prek_consts::env_vars::EnvVars;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::cli::{self, ExitStatus, RunArgs, RunOptions};
use crate::config::{HookType, has_project_config};
use crate::fs::CWD;
use crate::languages::resolve_command;
use crate::printer::Printer;
use crate::process::Cmd;
use crate::store::Store;
use crate::workspace;
use crate::workspace::Project;
use crate::{git, warn_user};

pub(crate) async fn hook_impl(
    store: &Store,
    config: Option<PathBuf>,
    includes: Vec<String>,
    skips: Vec<String>,
    hook_type: HookType,
    hook_dir: Option<PathBuf>,
    from_global: bool,
    skip_on_missing_config: bool,
    script_version: Option<usize>,
    args: Vec<OsString>,
    printer: Printer,
) -> Result<ExitStatus> {
    // Global hooks also fire in bare repositories, where there are no files to
    // check. In a checkout, Git runs any existing shim after configured hooks.
    if from_global && (!git::has_worktree().await? || cli::install::has_active_shim(hook_type)?) {
        return Ok(ExitStatus::Success);
    }
    let stdin = read_hook_stdin(hook_type).await?;
    let legacy_code = run_legacy(hook_type, hook_dir.as_deref(), &args, &stdin).await?;

    if let Some(script_version) = script_version
        && script_version != cli::install::CUR_SCRIPT_VERSION
    {
        warn_user!(
            "The installed Git shim `{hook_type}` is outdated (version: {script_version}, expected: {}). Reinstall it with `prek install --scope repo --hook-type {hook_type}`.",
            cli::install::CUR_SCRIPT_VERSION
        );
    }

    let allow_missing_config = skip_on_missing_config
        || (from_global && config.is_none())
        || EnvVars::PREK_ALLOW_NO_CONFIG.is_set();
    let show_missing_config_hints = || {
        let hint = Style::new().yellow().bold().style("hint:");
        eprintln!(
            "{hint} To retry without a configuration, run `{}`.",
            format!("{}=1 git ...", EnvVars::PREK_ALLOW_NO_CONFIG).cyan()
        );
        eprintln!(
            "{hint} Reinstall the hook with `{}` to skip prek whenever the configuration is missing.",
            "--allow-missing-config".cyan()
        );
        if from_global || hook_dir.is_some() {
            let scope = if from_global { "global" } else { "repo" };
            eprintln!(
                "{hint} Uninstall this hook with `{}`.",
                format!("prek uninstall --scope {scope} --hook-type {hook_type}").cyan()
            );
        } else {
            eprintln!(
                "{hint} Uninstall a repository hook with `{}` or a worktree hook with `{}`.",
                format!("prek uninstall --scope repo --hook-type {hook_type}").cyan(),
                format!("prek uninstall --scope worktree --hook-type {hook_type}").cyan()
            );
        }
    };

    // Check if there is config file
    if let Some(ref config) = config {
        if !config.try_exists()? {
            return if allow_missing_config {
                Ok(legacy_code.into())
            } else {
                eprintln!(
                    "{}: config file not found: `{}`\n",
                    "error".red().bold(),
                    config.display().cyan()
                );
                show_missing_config_hints();

                Ok(ExitStatus::Failure)
            };
        }
        if allow_missing_config && !has_project_config(config)? {
            return Ok(legacy_code.into());
        }
        writeln!(printer.stdout(), "Using config file: {}", config.display())?;
    } else {
        // Try to discover a project from current directory (after `--cd`)
        match Project::discover(config.as_deref(), &CWD) {
            Err(e @ workspace::Error::MissingConfigFile) => {
                return if allow_missing_config {
                    Ok(legacy_code.into())
                } else {
                    eprintln!("{}: {e}", "error".red().bold());
                    show_missing_config_hints();

                    Ok(ExitStatus::Failure)
                };
            }
            Ok(project) => {
                if project.path() != git::root()? {
                    writeln!(
                        printer.stdout(),
                        "Running in workspace: `{}`",
                        project.path().display().cyan()
                    )?;
                }
            }
            Err(e) => return Err(e.into()),
        }
    }

    let expected_args = hook_num_args(hook_type);
    if !expected_args.contains(&args.len()) {
        anyhow::bail!(
            "hook `{}` expects {} but received {}{}",
            hook_type.to_string().cyan(),
            format_expected_args(expected_args),
            format_received_args(args.len()),
            format_argument_dump(&args)
        );
    }

    let Some(mut run_args) = hook_run_options(hook_type, &args, &stdin).await? else {
        return Ok(legacy_code.into());
    };
    run_args.includes = includes;
    run_args.skips = skips;

    if hook_type == HookType::PrePush {
        let status = run_pre_push_in_worktree(store, config, run_args).await?;
        return Ok(if !matches!(status, ExitStatus::Success) {
            status
        } else {
            legacy_code.into()
        });
    }

    let status = cli::run(
        store,
        config,
        RunArgs {
            options: run_args,
            stage: Some(hook_type.into()),
            ..RunArgs::default()
        },
        cli::RunOrigin::GitHook,
        false,
        false,
        printer,
    )
    .await?;

    Ok(if !matches!(status, ExitStatus::Success) {
        status
    } else {
        legacy_code.into()
    })
}

async fn run_pre_push_in_worktree(
    store: &Store,
    config: Option<PathBuf>,
    run_args: RunOptions,
) -> Result<ExitStatus> {
    let RunOptions {
        includes,
        skips,
        file_selection,
        extra,
        ..
    } = run_args;
    let local_sha = file_selection
        .to_ref
        .as_deref()
        .context("pre-push hook did not provide a local target ref")?;
    let from_ref = file_selection.from_ref;

    let temp_dir = tempfile::TempDir::with_prefix_in("pre-push-", store.scratch_path())?;
    let worktree = temp_dir.path().join("worktree");

    let mut add_worktree = git::git_cmd()?;
    let add_status = add_worktree
        .check(false)
        .args(["worktree", "add", "--detach", "--quiet"])
        .arg(&worktree)
        .arg(local_sha)
        .status()
        .await?;
    if !add_status.success() {
        anyhow::bail!("Failed to create a temporary worktree for pre-push");
    }

    let result = async {
        let executable = std::env::current_exe()?;
        let mut command = crate::process::Cmd::new(executable);
        command
            .current_dir(&worktree)
            .arg("--stage")
            .arg("pre-push");

        if let Some(config) = config {
            command.arg("--config").arg(config);
        }
        if let Some(from_ref) = from_ref.as_deref() {
            command
                .arg("--from-ref")
                .arg(from_ref)
                .arg("--to-ref")
                .arg(local_sha);
        } else {
            command.arg("--all-files");
        }
        for include in includes {
            command.arg(include);
        }
        for skip in skips {
            command.arg("--skip").arg(skip);
        }

        if let Some(branch) = extra.remote_branch {
            command.env("PRE_COMMIT_REMOTE_BRANCH", branch);
        }
        if let Some(branch) = extra.local_branch {
            command.env("PRE_COMMIT_LOCAL_BRANCH", branch);
        }
        if let Some(name) = extra.remote_name {
            command.env("PRE_COMMIT_REMOTE_NAME", name);
        }
        if let Some(url) = extra.remote_url {
            command.env("PRE_COMMIT_REMOTE_URL", url);
        }
        command
            .env("PRE_COMMIT_SOURCE", local_sha)
            .env("PRE_COMMIT_TO_REF", local_sha);
        if let Some(from_ref) = from_ref.as_deref() {
            command
                .env("PRE_COMMIT_ORIGIN", from_ref)
                .env("PRE_COMMIT_FROM_REF", from_ref);
        }

        let status = command.check(false).status().await?;
        let code = status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .unwrap_or(1);
        Ok(ExitStatus::from(code))
    }
    .await;

    let mut remove_worktree = git::git_cmd()?;
    let remove_status = remove_worktree
        .check(false)
        .args(["worktree", "remove", "--force"])
        .arg(&worktree)
        .status()
        .await?;
    if !remove_status.success() {
        anyhow::bail!("Failed to remove the temporary pre-push worktree");
    }

    result
}

fn hook_num_args(hook_type: HookType) -> RangeInclusive<usize> {
    match hook_type {
        HookType::CommitMsg => 1..=1,
        HookType::PostCheckout => 3..=3,
        HookType::PreCommit => 0..=0,
        HookType::PostCommit => 0..=0,
        HookType::PreMergeCommit => 0..=0,
        HookType::PostMerge => 1..=1,
        HookType::PostRewrite => 1..=1,
        HookType::PrePush => 2..=2,
        HookType::PreRebase => 1..=2,
        HookType::PrepareCommitMsg => 1..=3,
    }
}

async fn read_hook_stdin(hook_type: HookType) -> Result<Vec<u8>> {
    if !matches!(hook_type, HookType::PrePush) {
        return Ok(vec![]);
    }

    let mut stdin = tokio::io::stdin();
    let mut buffer = vec![];
    stdin.read_to_end(&mut buffer).await?;
    Ok(buffer)
}

async fn run_legacy(
    hook_type: HookType,
    hook_dir: Option<&Path>,
    args: &[OsString],
    stdin: &[u8],
) -> Result<u8> {
    if EnvVars::PREK_RUNNING_LEGACY.is_set() {
        anyhow::bail!(
            "prek's Git shim is installed in migration mode\n\
            run `prek install --scope repo --force --hook-type {hook_type}` to reinstall the shim"
        );
    }

    // `prek hook-impl` without `--hook-dir` is likely invoked from Git 2.54+
    // config-based hooks, where there is no hook script directory to inspect.
    // Skip legacy hooks in that case.
    let Some(hook_dir) = hook_dir else {
        return Ok(0);
    };
    let legacy_hook = hook_dir.join(format!("{hook_type}.legacy"));
    let metadata = match fs_err::tokio::metadata(&legacy_hook).await {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // No legacy hook, so skip running it.
            return Ok(0);
        }
        Err(e) => return Err(e.into()),
    };
    let executable;
    #[cfg(unix)]
    {
        executable = crate::fs::has_executable_bit(&metadata);
    }
    #[cfg(not(unix))]
    {
        executable = true;
        _ = metadata;
    }
    if !executable {
        return Ok(0);
    }

    let entry = resolve_command(vec![legacy_hook.into_os_string()], None, &CWD);
    let mut cmd = Cmd::new(&entry[0]);
    cmd.check(false).args(&entry[1..]).args(args);
    cmd.env(EnvVars::PREK_RUNNING_LEGACY, "1");

    let status = if stdin.is_empty() {
        cmd.status().await?
    } else {
        cmd.stdin(Stdio::piped());
        let mut child = cmd.spawn()?;
        child
            .stdin
            .take()
            .expect("stdin was configured as piped")
            .write_all(stdin)
            .await?;
        child.wait().await?
    };

    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(1))
}

async fn hook_run_options(
    hook_type: HookType,
    args: &[OsString],
    stdin: &[u8],
) -> Result<Option<RunOptions>> {
    let mut run_args = RunOptions::default();

    match hook_type {
        HookType::PrePush => {
            let remote_name = args[0].to_string_lossy();
            let remote_url = args[1].to_string_lossy();
            let buffer = String::from_utf8_lossy(stdin);

            // Deliberately use only the first ref with commits to check, matching pre-commit.
            // Hooks read the current working tree, so running them for each ref would
            // reuse the same files rather than check each ref's contents.
            // https://github.com/pre-commit/pre-commit/issues/1908#issuecomment-860720922
            for push in parse_pre_push_info(&buffer) {
                if let Some(run_args) =
                    pre_push_run_options(&remote_name, &remote_url, push).await?
                {
                    return Ok(Some(run_args));
                }
            }
            return Ok(None);
        }
        HookType::CommitMsg => {
            run_args.extra.commit_msg_filename = Some(args[0].to_string_lossy().into_owned());
        }
        HookType::PrepareCommitMsg => {
            run_args.extra.commit_msg_filename = Some(args[0].to_string_lossy().into_owned());
            if args.len() > 1 {
                run_args.extra.prepare_commit_message_source =
                    Some(args[1].to_string_lossy().into_owned());
            }
            if args.len() > 2 {
                run_args.extra.commit_object_name = Some(args[2].to_string_lossy().into_owned());
            }
        }
        HookType::PostCheckout => {
            run_args.file_selection.from_ref = Some(args[0].to_string_lossy().into_owned());
            run_args.file_selection.to_ref = Some(args[1].to_string_lossy().into_owned());
            run_args.extra.checkout_type = Some(args[2].to_string_lossy().into_owned());
        }
        HookType::PostMerge => {
            run_args.extra.is_squash_merge = Some(args[0].to_string_lossy().into_owned());
        }
        HookType::PostRewrite => {
            run_args.extra.rewrite_command = Some(args[0].to_string_lossy().into_owned());
        }
        HookType::PreRebase => {
            run_args.extra.pre_rebase_upstream = Some(args[0].to_string_lossy().into_owned());
            if args.len() > 1 {
                run_args.extra.pre_rebase_branch = Some(args[1].to_string_lossy().into_owned());
            }
        }
        HookType::PostCommit | HookType::PreMergeCommit | HookType::PreCommit => {}
    }

    Ok(Some(run_args))
}

struct PushInfo<'a> {
    local_ref: &'a str,
    local_sha: &'a str,
    remote_ref: &'a str,
    remote_sha: &'a str,
}

/// Parse all well-formed ref updates in Git's pre-push input order.
// https://git-scm.com/docs/githooks#_pre_push
fn parse_pre_push_info(stdin: &str) -> impl Iterator<Item = PushInfo<'_>> {
    stdin.lines().filter_map(|line| {
        let (remote_sha, remote_ref, local_sha, local_ref) =
            line.rsplitn(4, ' ').collect_tuple()?;
        Some(PushInfo {
            local_ref,
            local_sha,
            remote_ref,
            remote_sha,
        })
    })
}

async fn pre_push_run_options(
    remote_name: &str,
    remote_url: &str,
    push: PushInfo<'_>,
) -> Result<Option<RunOptions>> {
    let PushInfo {
        local_ref,
        local_sha,
        remote_ref,
        remote_sha,
    } = push;

    // A zero local SHA means this push deletes the remote ref. There is no local
    // target commit to diff, so it contributes no files to check.
    if local_sha.bytes().all(|b| b == b'0') {
        return Ok(None);
    }

    let from_ref = if !remote_sha.bytes().all(|b| b == b'0')
        && git::rev_exists(remote_sha).await?
        && git::is_ancestor(remote_sha, local_sha).await?
    {
        Some(remote_sha.to_string())
    } else {
        // Exclude commits already on the remote, including upstream changes in a rebased branch.
        let output = git::git_cmd()?
            .args(["rev-list", "--topo-order", "--parents", local_sha, "--not"])
            .arg(format!("--remotes={remote_name}"))
            .output()
            .await?;

        // Git lists children before parents. The last outgoing commit's first parent
        // is the diff base. A root has no parent, so the hook checks the full tree.
        let commits = str::from_utf8(&output.stdout)?;
        let Some(oldest_outgoing) = commits.lines().next_back() else {
            return Ok(None);
        };
        let first_parent = oldest_outgoing.split_ascii_whitespace().nth(1);
        first_parent.map(str::to_owned)
    };

    let mut run_args = RunOptions::default();
    run_args.file_selection.all_files = from_ref.is_none();
    run_args.file_selection.from_ref = from_ref;
    run_args.file_selection.to_ref = Some(local_sha.to_string());
    run_args.extra.remote_branch = Some(remote_ref.to_string());
    run_args.extra.local_branch = Some(local_ref.to_string());
    run_args.extra.remote_name = Some(remote_name.to_string());
    run_args.extra.remote_url = Some(remote_url.to_string());
    Ok(Some(run_args))
}

fn format_expected_args(range: RangeInclusive<usize>) -> String {
    let (start, end) = (*range.start(), *range.end());
    match (start, end) {
        (0, 0) => "no arguments".to_string(),
        (1, 1) => "exactly 1 argument".to_string(),
        (s, e) if s == e => format!("exactly {s} arguments"),
        (0, e) => format!("up to {e} arguments"),
        (s, usize::MAX) => format!("at least {s} arguments"),
        (s, e) => format!("between {s} and {e} arguments"),
    }
}

fn format_received_args(received: usize) -> String {
    match received {
        0 => "no arguments".to_string(),
        1 => "1 argument".to_string(),
        n => format!("{n} arguments"),
    }
}

fn format_argument_dump(args: &[OsString]) -> String {
    if args.is_empty() {
        String::new()
    } else {
        format!(": `{}`", args.iter().map(|s| s.to_string_lossy()).join(" "))
    }
}
