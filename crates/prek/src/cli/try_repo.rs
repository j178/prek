use std::fmt::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use owo_colors::OwoColorize;
use prek_consts::PREK_TOML;
use prek_consts::env_vars::EnvVars;
use strum::IntoEnumIterator;
use tempfile::{NamedTempFile, TempDir};
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Value};

use crate::cli::run::Selectors;
use crate::cli::{ExitStatus, RunArgs, RunOptions, RunOutputFormat};
use crate::config::{self, Stage};
use crate::git::{self, GitCommandExt, TerminalPrompt};
use crate::hooks::{BuiltinHooks, MetaHooks};
use crate::printer::Printer;
use crate::store::{Store, StoreWriteGuard};
use crate::warn_user;

async fn remote_head(source: &str) -> Result<String> {
    let output = git::git_cmd()?
        .args(["ls-remote", "--exit-code", "--"])
        .hidden_args([source])
        .arg("HEAD")
        .output()
        .await?;
    // ls-remote also matches refs ending in /HEAD, such as refs/tags/HEAD.
    let sha = output
        .stdout
        .split(|&b| b == b'\n')
        .find_map(|line| line.strip_suffix(b"\tHEAD"))
        .context("Git did not report a remote HEAD")?;
    Ok(str::from_utf8(sha)?.to_owned())
}

/// Capture the staged and unstaged edits together, relative to the commit the clone starts at.
async fn local_patch(repo: &Path, scratch: &Path) -> Result<Option<NamedTempFile>> {
    let patch = NamedTempFile::new_in(scratch)?;
    let mut diff = git::git_cmd()?;
    let output = diff
        .current_dir(repo)
        .sanitize_git_repo_env()
        .args([
            "diff",
            "--binary",
            "--unified=3",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--no-prefix",
            "--submodule=short",
            "--ignore-submodules=dirty",
            "--output",
        ])
        .arg(patch.path())
        .args(["HEAD", "--"])
        .check(false)
        .output()
        .await?;
    if !output.status.success() {
        // A bare local repository can be tried at HEAD but has no working tree to diff.
        let bare = git::git_cmd()?
            .current_dir(repo)
            .sanitize_git_repo_env()
            .args(["rev-parse", "--is-bare-repository"])
            .output()
            .await?;
        if bare.stdout.trim_ascii() == b"true" {
            return Ok(None);
        }
    }
    diff.check_output(output)?;
    if patch.as_file().metadata()?.len() == 0 {
        return Ok(None);
    }
    Ok(Some(patch))
}

struct PreparedRepo {
    source: String,
    commit: String,
    path: PathBuf,
}

async fn snapshot_local(
    store: &StoreWriteGuard<'_>,
    repo_path: &Path,
    patch: NamedTempFile,
    prompt: TerminalPrompt,
) -> Result<PreparedRepo> {
    let temp = tempfile::tempdir_in(store.scratch_path())?;
    let shadow = temp.path();
    git::git_cmd()?
        .sanitize_git_repo_env()
        .args(["clone", "--no-checkout", "--"])
        .arg(repo_path)
        .arg(shadow)
        .output()
        .await?;

    // The patch is relative to HEAD. Seed the empty index left by --no-checkout
    // so Git can apply it before we populate the worktree.
    git::git_cmd()?
        .current_dir(shadow)
        .sanitize_git_repo_env()
        .args(["read-tree", "HEAD"])
        .output()
        .await?;

    git::git_cmd()?
        .current_dir(shadow)
        .sanitize_git_repo_env()
        .args(["apply", "--cached", "--whitespace=nowarn", "-p0"])
        .arg(patch.path())
        .output()
        .await?;

    // A fixed identity and timestamp give identical working trees the same snapshot.
    git::git_cmd()?
        .sanitize_git_repo_env()
        .arg("commit")
        .arg("-m")
        .arg("Temporary commit by prek try-repo")
        .arg("--no-gpg-sign")
        .arg("--no-edit")
        .arg("--no-verify")
        .current_dir(shadow)
        .env(EnvVars::GIT_AUTHOR_NAME, "prek test")
        .env(EnvVars::GIT_AUTHOR_EMAIL, "test@example.com")
        .env(EnvVars::GIT_COMMITTER_NAME, "prek test")
        .env(EnvVars::GIT_COMMITTER_EMAIL, "test@example.com")
        .env(EnvVars::GIT_AUTHOR_DATE, "2000-01-01T00:00:00Z")
        .env(EnvVars::GIT_COMMITTER_DATE, "2000-01-01T00:00:00Z")
        .output()
        .await?;

    let source = repo_path.to_string_lossy().into_owned();
    let commit = git::resolve_commit(shadow, "HEAD").await?;
    let path = if let Some(path) = store.cached_repo(&source, &commit)? {
        path
    } else {
        // Only populate the worktree and its submodules on a cache miss.
        git::git_cmd()?
            .current_dir(shadow)
            .sanitize_git_repo_env()
            .args(["checkout", "--force", "--detach", "HEAD"])
            .env(EnvVars::PREK_INTERNAL__SKIP_POST_CHECKOUT, "1")
            .output()
            .await?;
        git::update_submodules(shadow, prompt, true).await?;
        store.persist_cloned_repo(&source, &commit, temp).await?
    };
    Ok(PreparedRepo {
        source,
        commit,
        path,
    })
}

async fn prepare_repo(
    store: &StoreWriteGuard<'_>,
    repo: &str,
    rev: Option<&str>,
) -> Result<PreparedRepo> {
    let path = Path::new(repo);
    let name = rev.unwrap_or("HEAD");
    let prompt = if EnvVars::is_under_ci() {
        TerminalPrompt::Disabled
    } else {
        TerminalPrompt::Enabled
    };
    let (source, commit) = if path.is_dir() {
        let path = dunce::canonicalize(path)?;
        if rev.is_none()
            && let Some(patch) = local_patch(&path, &store.scratch_path()).await?
        {
            warn_user!("Local repository has uncommitted changes. Creating a temporary copy...");
            return snapshot_local(store, &path, patch, prompt).await;
        }
        let source = path.to_string_lossy().into_owned();
        (source, git::resolve_commit(&path, name).await?)
    } else if name == "HEAD" {
        (repo.to_owned(), remote_head(repo).await?)
    } else if matches!(name.len(), 40 | 64) && config::looks_like_sha(name) {
        (repo.to_owned(), name.to_ascii_lowercase())
    } else {
        // Cache a moving ref under the commit Git actually checked out.
        let checkout = store.fetch_revision(repo, name, prompt).await?;
        let commit = git::resolve_commit(checkout.path(), "HEAD").await?;
        let path = store.persist_cloned_repo(repo, &commit, checkout).await?;
        return Ok(PreparedRepo {
            source: repo.to_owned(),
            commit,
            path,
        });
    };

    let path = store.clone_repo(&source, &commit).await?;
    Ok(PreparedRepo {
        source,
        commit,
        path,
    })
}

fn render_repo_config_toml(repo_path: &str, rev: Option<&str>, hooks: &[String]) -> String {
    let mut doc = DocumentMut::new();
    let mut repo_table = toml_edit::Table::new();
    repo_table["repo"] = toml_edit::value(repo_path);
    if let Some(rev) = rev {
        repo_table["rev"] = toml_edit::value(rev);
    }

    let mut hooks_array = Array::new();
    hooks_array.set_trailing_comma(true);
    hooks_array.set_trailing("\n");
    for hook_id in hooks {
        let mut hook_table = InlineTable::new();
        hook_table.insert("id", hook_id.into());
        let mut value = Value::InlineTable(hook_table);
        value.decor_mut().set_prefix("\n  ");
        hooks_array.push(value);
    }
    repo_table.insert("hooks", Item::Value(Value::Array(hooks_array)));

    let mut repos = ArrayOfTables::new();
    repos.push(repo_table);
    doc["repos"] = Item::ArrayOfTables(repos);

    doc.to_string()
}

fn select_predefined_hooks<H>(selectors: &Selectors) -> Vec<String>
where
    H: AsRef<str> + IntoEnumIterator,
{
    H::iter()
        .filter(|hook| selectors.matches_hook_id(hook.as_ref()))
        .map(|hook| hook.as_ref().to_string())
        .collect()
}

pub(crate) async fn try_repo(
    store: &Store,
    config: Option<PathBuf>,
    repo: String,
    rev: Option<String>,
    run_args: RunOptions,
    stage: Option<Stage>,
    refresh: bool,
    verbose: bool,
    printer: Printer,
) -> Result<ExitStatus> {
    // Fail before cloning the repository or prompting for credentials.
    run_args.validate()?;

    if config.is_some() {
        warn_user!("`--config` option is ignored when using `try-repo`");
    }

    let tmp_dir = TempDir::with_prefix_in("try-repo-", store.scratch_path())?;

    let selectors = Selectors::load(&run_args.includes, &run_args.skips, git::root()?)?;

    let predefined_hooks = match repo.as_str() {
        "builtin" => Some(select_predefined_hooks::<BuiltinHooks>(&selectors)),
        "meta" => Some(select_predefined_hooks::<MetaHooks>(&selectors)),
        _ => None,
    };

    let (config_str, display_config_str) = if let Some(hooks) = predefined_hooks {
        if rev.is_some() {
            warn_user!("`--rev` option is ignored for the `{repo}` repo");
        }
        (render_repo_config_toml(&repo, None, &hooks), None)
    } else {
        let prepared = {
            let guard = store.write_lock().await?;
            prepare_repo(&guard, &repo, rev.as_deref()).await?
        };
        let manifest =
            config::read_manifest(&prepared.path.join(prek_consts::PRE_COMMIT_HOOKS_YAML))?;
        let hooks = manifest
            .hooks
            .into_iter()
            .filter(|hook| selectors.matches_hook_id(&hook.id))
            .map(|hook| hook.id)
            .collect::<Vec<_>>();

        let config_str = render_repo_config_toml(&prepared.source, Some(&prepared.commit), &hooks);
        let display_rev = rev.as_deref().unwrap_or(&prepared.commit);
        let display_config_str = if prepared.source != repo || display_rev != prepared.commit {
            Some(render_repo_config_toml(&repo, Some(display_rev), &hooks))
        } else {
            None
        };
        (config_str, display_config_str)
    };
    let config_file = tmp_dir.path().join(PREK_TOML);
    fs_err::tokio::write(&config_file, &config_str).await?;

    let display_config_str = display_config_str.as_deref().unwrap_or(&config_str);

    // JSON mode keeps stdout to a single document, so the preamble is omitted.
    if run_args.output_format != RunOutputFormat::Json {
        writeln!(
            printer.stdout(),
            "{}",
            format!("Using generated `{PREK_TOML}`:").cyan().bold()
        )?;
        writeln!(printer.stdout(), "{}", display_config_str.dimmed())?;
    }

    let mut run_args = run_args;
    // The generated config already contains only the hooks selected above.
    run_args.includes.clear();
    run_args.skips.clear();

    crate::cli::run(
        store,
        Some(config_file),
        RunArgs {
            options: run_args,
            stage,
            ..RunArgs::default()
        },
        crate::cli::RunOrigin::Command,
        refresh,
        verbose,
        printer,
    )
    .await
}
