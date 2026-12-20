//! Temporary Git worktrees and remote repository cloning.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use anyhow::Result;
use prek_consts::env_vars::EnvVars;
use tempfile::TempDir;
use tracing::{debug, warn};

use super::{Error, git_cmd_at, resolve_commit_with};
use crate::fs::normalize_path;
use crate::process::{self, Cmd, StatusError};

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

/// A worktree created and owned by prek. Users cannot allowlist its random
/// path in advance, so only commands on this worktree get a Git ownership exception.
pub(crate) struct TempRepo {
    dir: TempDir,
    safe_directory: OsString,
}

impl TempRepo {
    pub(crate) fn new_in(parent: &Path) -> Result<Self, Error> {
        let dir = tempfile::tempdir_in(parent)?;
        // Git before 2.47 compares the configured path literally, even through symlinks.
        let mut safe_directory = OsString::from("safe.directory=");
        safe_directory.push(normalize_path(dunce::canonicalize(dir.path())?));
        Ok(Self {
            dir,
            safe_directory,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }

    pub(crate) fn command(&self) -> Result<Cmd, Error> {
        let mut cmd = git_cmd_at(self.path())?;
        cmd.hidden_args([OsStr::new("-c"), &self.safe_directory]);
        Ok(cmd)
    }

    pub(crate) async fn resolve_commit(&self, rev: &str) -> Result<String, Error> {
        resolve_commit_with(self.command()?, rev).await
    }

    pub(crate) async fn init(&self, separate_git_dir: Option<&Path>) -> Result<(), Error> {
        let mut cmd = self.command()?;
        // Let the first fetch determine the object format from the remote.
        cmd.hidden_args(["-c", "init.defaultObjectFormat="]).args([
            "init",
            "--quiet",
            "--template=",
        ]);
        if let Some(git_dir) = separate_git_dir {
            cmd.arg("--separate-git-dir").arg(git_dir);
        }
        cmd.output().await?;
        Ok(())
    }

    async fn init_remote(parent: &Path, url: &str) -> Result<Self, Error> {
        let repo = Self::new_in(parent)?;
        repo.init(None).await?;
        repo.command()?
            .args(["remote", "add", "origin"])
            .arg(url)
            .output()
            .await?;

        Ok(repo)
    }

    /// Import only the cached commit and its tree, leaving the two object stores independent.
    async fn fetch_cached_tip(&self, cached: &Path) -> Result<String, Error> {
        self.command()?
            .args(["fetch", "--depth=1", "--no-tags", "--no-recurse-submodules"])
            .arg(cached)
            .arg("HEAD")
            .env(EnvVars::GIT_TERMINAL_PROMPT, "0")
            .output()
            .await?;

        self.resolve_commit("FETCH_HEAD").await
    }

    async fn fetch_shallow(
        &self,
        rev: &str,
        terminal_prompt: TerminalPrompt,
        cached_repo: Option<&Path>,
    ) -> Result<(), Error> {
        let mut fetch = self.command()?;
        fetch.hidden_args(["-c", "protocol.version=2"]).arg("fetch");

        if let Some(cached_repo) = cached_repo {
            match self.fetch_cached_tip(cached_repo).await {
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
            .env(EnvVars::LC_ALL, "C")
            .env(EnvVars::GIT_TERMINAL_PROMPT, terminal_prompt.env_value())
            .output()
            .await?;

        Ok(())
    }

    async fn shallow_clone(
        &self,
        rev: &str,
        terminal_prompt: TerminalPrompt,
        cached_repo: Option<&Path>,
    ) -> Result<(), Error> {
        self.fetch_shallow(rev, terminal_prompt, cached_repo)
            .await?;
        self.checkout("FETCH_HEAD", terminal_prompt).await?;
        self.update_submodules(terminal_prompt, true).await
    }

    async fn full_clone(&self, rev: &str, terminal_prompt: TerminalPrompt) -> Result<(), Error> {
        self.command()?
            .args(["fetch", "origin", "--tags"])
            .env(EnvVars::LC_ALL, "C")
            .env(EnvVars::GIT_TERMINAL_PROMPT, terminal_prompt.env_value())
            .output()
            .await?;

        self.checkout(rev, terminal_prompt).await?;
        self.update_submodules(terminal_prompt, false).await
    }

    async fn checkout(&self, rev: &str, terminal_prompt: TerminalPrompt) -> Result<(), Error> {
        self.command()?
            .args(["checkout", rev])
            .env(EnvVars::PREK_INTERNAL__SKIP_POST_CHECKOUT, "1")
            .env(EnvVars::LC_ALL, "C")
            .env(EnvVars::GIT_TERMINAL_PROMPT, terminal_prompt.env_value())
            .output()
            .await?;

        Ok(())
    }

    pub(crate) async fn update_submodules(
        &self,
        terminal_prompt: TerminalPrompt,
        shallow: bool,
    ) -> Result<(), Error> {
        if !self.should_update_submodules().await? {
            return Ok(());
        }

        let mut cmd = self.command()?;
        cmd.hidden_args(["-c", "protocol.version=2"]).args([
            "submodule",
            "update",
            "--init",
            "--recursive",
        ]);
        if shallow {
            cmd.arg("--depth=1");
        }
        cmd.env(EnvVars::LC_ALL, "C")
            .env(EnvVars::GIT_TERMINAL_PROMPT, terminal_prompt.env_value())
            .output()
            .await?;

        Ok(())
    }

    async fn should_update_submodules(&self) -> Result<bool, Error> {
        if self.path().join(".gitmodules").try_exists()? {
            return Ok(true);
        }

        let output = self
            .command()?
            .args(["ls-files", "-z", "-s"])
            .env(EnvVars::LC_ALL, "C")
            .output()
            .await?;

        Ok(output
            .stdout
            .split(|&byte| byte == b'\0')
            .any(|entry| entry.starts_with(b"160000 ")))
    }
}

/// Clone a repository, optionally using a previous checkout of the same source.
pub(crate) async fn clone_repo(
    url: &str,
    rev: &str,
    scratch: &Path,
    terminal_prompt: TerminalPrompt,
    cached_repo: Option<&Path>,
) -> Result<TempRepo, Error> {
    debug!(source = url, rev, ?terminal_prompt, cached = ?cached_repo, "Cloning repo");
    let repo = TempRepo::init_remote(scratch, url).await?;
    let Err(err) = repo.shallow_clone(rev, terminal_prompt, cached_repo).await else {
        return Ok(repo);
    };
    if is_auth_error(&err) {
        warn!(?err, "Failed to shallow clone due to authentication error");
        return Err(err);
    }

    warn!(?err, "Failed to shallow clone, falling back to full clone");
    // An imported shallow commit can cut off the ancestry needed by a rev
    // such as origin/main~2. Fetch the full history into a fresh repository.
    drop(repo);
    let repo = TempRepo::init_remote(scratch, url).await?;
    repo.full_clone(rev, terminal_prompt).await?;
    Ok(repo)
}

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use super::{TempRepo, TerminalPrompt};
    use crate::git::tests::run_git;
    use crate::git::{Error, resolve_commit};

    #[tokio::test]
    async fn should_update_submodules_when_gitmodules_exists() -> anyhow::Result<()> {
        let repo = TempRepo::new_in(&std::env::temp_dir())?;
        repo.init(None).await?;
        fs_err::write(repo.path().join(".gitmodules"), "")?;

        assert!(repo.should_update_submodules().await?);
        Ok(())
    }

    #[tokio::test]
    async fn full_clone_skips_submodule_update_when_repo_has_no_submodules() -> anyhow::Result<()> {
        let remote = tempfile::tempdir()?;
        run_git(remote.path(), &["init"]);
        fs_err::write(remote.path().join("file.txt"), "content\n")?;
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
        let rev = resolve_commit(remote.path(), "HEAD").await?;
        let repo =
            TempRepo::init_remote(&std::env::temp_dir(), &remote.path().to_string_lossy()).await?;
        repo.full_clone(&rev, TerminalPrompt::Disabled).await?;
        Ok(())
    }

    #[tokio::test]
    async fn update_submodules_runs_when_gitlinks_exist_without_gitmodules() -> anyhow::Result<()> {
        let repo = TempRepo::new_in(&std::env::temp_dir())?;
        repo.init(None).await?;
        run_git(
            repo.path(),
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                "160000,1111111111111111111111111111111111111111,sub",
            ],
        );

        assert!(repo.should_update_submodules().await?);

        let err = repo
            .update_submodules(TerminalPrompt::Disabled, true)
            .await
            .unwrap_err();

        assert_matches!(err, Error::Command(_));
        let message = err.to_string();
        assert!(message.contains("submodule update --init --recursive"));
        assert!(message.contains("--depth=1"));

        let err = repo
            .update_submodules(TerminalPrompt::Disabled, false)
            .await
            .unwrap_err();

        assert_matches!(err, Error::Command(_));
        let message = err.to_string();
        assert!(message.contains("submodule update --init --recursive"));
        assert!(!message.contains("--depth=1"));
        Ok(())
    }
}
