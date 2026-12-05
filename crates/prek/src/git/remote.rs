//! Cloning remote repositories and updating their submodules.

use std::path::Path;

use anyhow::Result;
use prek_consts::env_vars::EnvVars;
use tracing::{debug, warn};

use super::{Error, GitCommandExt, git_cmd, resolve_commit};
use crate::process::{self, StatusError};

async fn init_repo(url: &str, path: &Path) -> Result<(), Error> {
    git_cmd()?
        // Unset `extensions.objectFormat` if set, just follow what hash the remote uses.
        .arg("-c")
        .arg("init.defaultObjectFormat=")
        .arg("init")
        .arg("--template=")
        .arg(path)
        .sanitize_git_repo_env()
        .check(true)
        .output()
        .await?;

    git_cmd()?
        .current_dir(path)
        .arg("remote")
        .arg("add")
        .arg("origin")
        .arg(url)
        .sanitize_git_repo_env()
        .check(true)
        .output()
        .await?;

    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TerminalPrompt {
    Disabled,
    Enabled,
}

impl TerminalPrompt {
    fn env_value(self) -> &'static str {
        match self {
            Self::Disabled => "0",
            Self::Enabled => "1",
        }
    }
}

/// Return whether a git clone failure looks like an authentication error.
pub(crate) fn is_auth_error(err: &Error) -> bool {
    let Error::Command(process::Error::Status {
        error: StatusError {
            output: Some(output),
            ..
        },
        ..
    }) = err
    else {
        return false;
    };

    let error = String::from_utf8_lossy(&output.stderr).to_lowercase();

    [
        "terminal prompts disabled",
        "could not read username",
        "could not read password",
        "authentication failed",
        "http basic: access denied",
        "missing or invalid credentials",
        "could not authenticate to server",
    ]
    .iter()
    .any(|needle| error.contains(needle))
}

/// Import only the cached commit and its tree, leaving the two object stores independent.
async fn fetch_cached_tip(path: &Path, cached: &Path) -> Result<String, Error> {
    git_cmd()?
        .current_dir(path)
        .args(["fetch", "--depth=1", "--no-tags", "--no-recurse-submodules"])
        .arg(cached)
        .arg("HEAD")
        .sanitize_git_repo_env()
        .env(EnvVars::GIT_TERMINAL_PROMPT, "0")
        .output()
        .await?;

    resolve_commit(path, "FETCH_HEAD").await
}

async fn fetch_shallow(
    rev: &str,
    path: &Path,
    terminal_prompt: TerminalPrompt,
    cached_repo: Option<&Path>,
) -> Result<(), Error> {
    let mut fetch = git_cmd()?;
    fetch
        .current_dir(path)
        .hidden_args(["-c", "protocol.version=2"])
        .arg("fetch");

    if let Some(cached_repo) = cached_repo {
        match fetch_cached_tip(path, cached_repo).await {
            // The local fetch already set FETCH_HEAD to the requested commit.
            Ok(tip) if tip.eq_ignore_ascii_case(rev) => return Ok(()),
            Ok(tip) => {
                // The imported commit has no local ref. Advertise it during negotiation.
                fetch.arg(format!("--negotiation-tip={tip}"));
            }
            Err(err) => debug!(?err, "Could not import the cached checkout"),
        }
    }

    fetch
        .arg("--depth=1")
        // Only resolve the requested rev. For a full SHA, Git can skip ls-refs entirely.
        .arg("--no-tags")
        // Avoid inflating and rewriting each object in a small pack.
        .arg("--keep")
        .arg("origin")
        .arg(rev)
        .sanitize_git_repo_env()
        .env(EnvVars::LC_ALL, "C")
        .env(EnvVars::GIT_TERMINAL_PROMPT, terminal_prompt.env_value())
        .output()
        .await?;

    Ok(())
}

async fn shallow_clone(
    rev: &str,
    path: &Path,
    terminal_prompt: TerminalPrompt,
    cached_repo: Option<&Path>,
) -> Result<(), Error> {
    fetch_shallow(rev, path, terminal_prompt, cached_repo).await?;

    git_cmd()?
        .current_dir(path)
        .arg("checkout")
        .arg("FETCH_HEAD")
        .sanitize_git_repo_env()
        .env(EnvVars::PREK_INTERNAL__SKIP_POST_CHECKOUT, "1")
        .env(EnvVars::LC_ALL, "C")
        .env(EnvVars::GIT_TERMINAL_PROMPT, terminal_prompt.env_value())
        .check(true)
        .output()
        .await?;

    update_submodules(path, terminal_prompt, true).await?;

    Ok(())
}

async fn full_clone(rev: &str, path: &Path, terminal_prompt: TerminalPrompt) -> Result<(), Error> {
    git_cmd()?
        .current_dir(path)
        .arg("fetch")
        .arg("origin")
        .arg("--tags")
        .sanitize_git_repo_env()
        .env(EnvVars::LC_ALL, "C")
        .env(EnvVars::GIT_TERMINAL_PROMPT, terminal_prompt.env_value())
        .check(true)
        .output()
        .await?;

    git_cmd()?
        .current_dir(path)
        .arg("checkout")
        .arg(rev)
        .sanitize_git_repo_env()
        .env(EnvVars::PREK_INTERNAL__SKIP_POST_CHECKOUT, "1")
        .env(EnvVars::LC_ALL, "C")
        .env(EnvVars::GIT_TERMINAL_PROMPT, terminal_prompt.env_value())
        .check(true)
        .output()
        .await?;

    update_submodules(path, terminal_prompt, false).await?;

    Ok(())
}

pub(crate) async fn update_submodules(
    path: &Path,
    terminal_prompt: TerminalPrompt,
    shallow: bool,
) -> Result<(), Error> {
    if !should_update_submodules(path).await? {
        return Ok(());
    }

    let mut cmd = git_cmd()?;
    cmd.current_dir(path)
        .hidden_args(["-c", "protocol.version=2"]);
    cmd.arg("submodule")
        .arg("update")
        .arg("--init")
        .arg("--recursive");
    if shallow {
        cmd.arg("--depth=1");
    }
    cmd.sanitize_git_repo_env()
        .env(EnvVars::LC_ALL, "C")
        .env(EnvVars::GIT_TERMINAL_PROMPT, terminal_prompt.env_value())
        .check(true)
        .output()
        .await?;

    Ok(())
}

async fn should_update_submodules(path: &Path) -> Result<bool, Error> {
    if path.join(".gitmodules").try_exists()? {
        return Ok(true);
    }

    let output = git_cmd()?
        .current_dir(path)
        .arg("ls-files")
        .arg("-z")
        .arg("-s")
        .sanitize_git_repo_env()
        .env(EnvVars::LC_ALL, "C")
        .check(true)
        .output()
        .await?;

    Ok(output
        .stdout
        .split(|&byte| byte == b'\0')
        .any(|entry| entry.starts_with(b"160000 ")))
}

/// Clone a repository, optionally using a previous checkout of the same source.
pub(crate) async fn clone_repo(
    url: &str,
    rev: &str,
    scratch: &Path,
    terminal_prompt: TerminalPrompt,
    cached_repo: Option<&Path>,
) -> Result<tempfile::TempDir, Error> {
    debug!(source = url, rev, ?terminal_prompt, cached = ?cached_repo, "Cloning repo");
    let init = async || {
        let temp = tempfile::tempdir_in(scratch)?;
        init_repo(url, temp.path()).await?;
        Ok::<_, Error>(temp)
    };

    let temp = init().await?;
    let Err(err) = shallow_clone(rev, temp.path(), terminal_prompt, cached_repo).await else {
        return Ok(temp);
    };
    if is_auth_error(&err) {
        warn!(?err, "Failed to shallow clone due to authentication error");
        return Err(err);
    }

    warn!(?err, "Failed to shallow clone, falling back to full clone");
    // An imported shallow commit can cut off the ancestry needed by a rev
    // such as origin/main~2. Fetch the full history into a fresh repository.
    drop(temp);
    let temp = init().await?;
    full_clone(rev, temp.path(), terminal_prompt).await?;
    Ok(temp)
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::process::Command;

    use super::{
        TerminalPrompt, full_clone, init_repo, should_update_submodules, update_submodules,
    };
    use crate::git::tests::run_git;
    use crate::git::{Error, GIT};

    #[tokio::test]
    async fn should_update_submodules_when_gitmodules_exists() {
        let tmp = tempfile::tempdir().unwrap();
        run_git(tmp.path(), &["init"]);
        fs_err::write(tmp.path().join(".gitmodules"), "").unwrap();

        assert!(should_update_submodules(tmp.path()).await.unwrap());
    }

    #[tokio::test]
    async fn full_clone_skips_submodule_update_when_repo_has_no_submodules() {
        let remote = tempfile::tempdir().unwrap();
        run_git(remote.path(), &["init"]);
        fs_err::write(remote.path().join("file.txt"), "content\n").unwrap();
        run_git(remote.path(), &["add", "."]);
        run_git(
            remote.path(),
            &[
                "-c",
                "user.name=prek",
                "-c",
                "user.email=prek@example.com",
                "commit",
                "-m",
                "initial commit",
            ],
        );
        let output = Command::new(GIT.as_ref().unwrap())
            .current_dir(remote.path())
            .arg("rev-parse")
            .arg("HEAD")
            .output()
            .unwrap();
        assert!(output.status.success());
        let rev = String::from_utf8_lossy(&output.stdout);

        let clone = tempfile::tempdir().unwrap();
        init_repo(remote.path().to_str().unwrap(), clone.path())
            .await
            .unwrap();

        full_clone(rev.trim(), clone.path(), TerminalPrompt::Disabled)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn update_submodules_runs_when_gitlinks_exist_without_gitmodules() {
        let tmp = tempfile::tempdir().unwrap();
        run_git(tmp.path(), &["init"]);
        run_git(
            tmp.path(),
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                "160000,1111111111111111111111111111111111111111,sub",
            ],
        );

        assert!(should_update_submodules(tmp.path()).await.unwrap());

        let err = update_submodules(tmp.path(), TerminalPrompt::Disabled, true)
            .await
            .unwrap_err();

        assert_matches!(err, Error::Command(_));
        let message = err.to_string();
        assert!(message.contains("submodule update --init --recursive"));
        assert!(message.contains("--depth=1"));

        let err = update_submodules(tmp.path(), TerminalPrompt::Disabled, false)
            .await
            .unwrap_err();

        assert_matches!(err, Error::Command(_));
        let message = err.to_string();
        assert!(message.contains("submodule update --init --recursive"));
        assert!(!message.contains("--depth=1"));
    }
}
