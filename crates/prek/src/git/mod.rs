pub(crate) mod config;
mod files;
mod remote;
pub(crate) mod worktree;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::Utf8Error;
use std::sync::{LazyLock, OnceLock};

use anyhow::Result;
use itertools::Itertools;
use prek_consts::env_vars::EnvVars;
use same_file::is_same_file;
use semver::Version;
use tracing::{debug, instrument};

use crate::fs::{PathClean, path_from_bytes};
use crate::process::{self, Cmd};

pub(crate) use files::{
    FileEntry, FileMode, WorktreeStatus, changed_files, checkout_files, conflicted_files,
    diff_worktree, has_staged_file_named, is_in_merge_conflict, lfs_files, list_submodules,
    ls_files, raw_diff_records, stage_patch, staged_added_files, staged_diff, staged_files,
    worktree_patch, worktree_status, worktree_status_sync, write_tree,
};
pub(crate) use remote::{TempRepo, TerminalPrompt, clone_repo, is_auth_error};

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error(transparent)]
    Command(#[from] process::Error),

    #[error("Failed to find git: {0}")]
    GitNotFound(#[from] which::Error),

    #[error(
        "Not in a Git repository. Change to a Git repository, or run `git init` to create one."
    )]
    NotRepository,

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    UTF8(#[from] Utf8Error),

    #[error("Invalid file record in Git diff output")]
    InvalidDiffFile,

    #[error(
        "Git resolved hooks directory to the current directory (`{0}`). Unset `core.hooksPath` or set it to a real directory path."
    )]
    InvalidHooksPath(PathBuf),
}

pub(crate) static GIT: LazyLock<Result<PathBuf, which::Error>> = LazyLock::new(|| {
    let git = which::which("git")?;
    // Resolve Apple's developer-tool shim once instead of looking up the toolchain
    // on every Git invocation. Leave custom Git executables and wrappers alone.
    #[cfg(target_os = "macos")]
    if git == Path::new("/usr/bin/git")
        && let Ok(output) = Command::new("/usr/bin/xcrun")
            .args(["--find", "git"])
            .output()
        && output.status.success()
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;

        let stdout = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
        return Ok(PathBuf::from(OsStr::from_bytes(stdout)));
    }
    Ok(git)
});

/// The upstream major, minor, and patch version of the selected Git executable.
pub(crate) static GIT_VERSION: LazyLock<Option<Version>> = LazyLock::new(|| {
    let output = git_cmd().ok()?.arg("--version").output_sync().ok()?;
    parse_git_version(&output.stdout)
});

fn parse_git_version(output: &[u8]) -> Option<Version> {
    let version = str::from_utf8(output.strip_prefix(b"git version ")?).ok()?;
    let (major, rest) = version.split_once('.')?;
    let (minor, rest) = rest.split_once('.')?;
    let patch = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    Some(Version::new(
        major.parse().ok()?,
        minor.parse().ok()?,
        patch.parse().ok()?,
    ))
}

// Git can expose `GIT_DIR` without `GIT_WORK_TREE` to hooks. Keep the derived
// work tree in process-local state and add it only when preserving the current
// repository requires it.
static GIT_WORK_TREE: OnceLock<Option<PathBuf>> = OnceLock::new();

pub(crate) fn init_git_work_tree() -> Result<()> {
    if !EnvVars::GIT_DIR.is_set() || EnvVars::GIT_WORK_TREE.is_set() {
        let _ = GIT_WORK_TREE.set(None);
        return Ok(());
    }

    let cwd = std::env::current_dir()?;
    debug!(
        "Using {} `{}` for git commands",
        EnvVars::GIT_WORK_TREE,
        cwd.display()
    );
    let _ = GIT_WORK_TREE.set(Some(cwd));
    Ok(())
}

/// Return the absolute worktree path saved for hook subprocesses, if one was needed.
fn git_work_tree() -> Option<&'static Path> {
    GIT_WORK_TREE.get().and_then(Option::as_deref)
}

#[derive(Debug)]
struct Repo {
    root: Result<PathBuf, Error>,
    git_dir: PathBuf,
    common_dir: PathBuf,
    hooks_dir: PathBuf,
}

static REPO: LazyLock<Result<Repo, Error>> =
    LazyLock::new(|| Repo::discover(&std::env::current_dir()?));

/// Return the absolute path of the current repository's working tree.
pub(crate) fn root() -> Result<&'static Path, &'static Error> {
    REPO.as_ref()?.root.as_deref()
}

/// Whether the invoking Git hook has a working tree to check.
pub(crate) async fn has_worktree() -> Result<bool, Error> {
    let mut cmd = git_cmd()?;
    if git_work_tree().is_some() {
        // A bare push can export GIT_DIR=. too. Ask Git with its original
        // environment before trusting the working tree prek inferred from it.
        cmd.env_remove(EnvVars::GIT_WORK_TREE);
    } else if root().is_ok() {
        return Ok(true);
    }
    let output = cmd
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .await?;
    Ok(output.stdout.trim_ascii() == b"true")
}

/// Return the absolute Git directory of the current worktree, even after changing directory.
pub(crate) fn git_dir() -> Result<&'static Path, &'static Error> {
    Ok(&REPO.as_ref()?.git_dir)
}

/// Return the absolute Git directory shared by the current repository's worktrees.
pub(crate) fn common_dir() -> Result<&'static Path, &'static Error> {
    Ok(&REPO.as_ref()?.common_dir)
}

/// Repository-local environment variables cleared before operating on another repository.
///
/// `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_*`, and `GIT_CONFIG_VALUE_*`
/// are deliberately excluded so nested Git commands retain caller-supplied command-scoped settings.
static GIT_REPO_LOCAL_ENVS: &[&str] = &[
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_OBJECT_DIRECTORY",
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_IMPLICIT_WORK_TREE",
    "GIT_GRAFT_FILE",
    "GIT_INDEX_FILE",
    "GIT_NO_REPLACE_OBJECTS",
    "GIT_REPLACE_REF_BASE",
    "GIT_PREFIX",
    "GIT_INTERNAL_SUPER_PREFIX",
    "GIT_SHALLOW_FILE",
    "GIT_COMMON_DIR",
];

pub(crate) trait GitCommandExt {
    /// Keep nested Git commands operating on the repository that invoked the hook.
    ///
    /// Git treats the current directory as the work tree when `GIT_DIR` is set but
    /// `GIT_WORK_TREE` is not. If prek starts the hook in a subdirectory, this method passes
    /// the original work tree explicitly so Git commands in the hook still use the repository
    /// that invoked prek.
    ///
    /// A hook that intentionally operates on another repository must clear Git's
    /// repository-local environment before starting Git.
    fn preserve_current_worktree(&mut self, hook_cwd: &Path) -> &mut Self;

    fn sanitize_git_repo_env(&mut self) -> &mut Self;
}

pub(crate) fn apply_git_work_tree(cmd: &mut Command) -> &mut Command {
    if let Some(work_tree) = git_work_tree() {
        cmd.env(EnvVars::GIT_WORK_TREE, work_tree);
    }
    cmd
}

impl GitCommandExt for Cmd {
    fn preserve_current_worktree(&mut self, hook_cwd: &Path) -> &mut Self {
        let Some(work_tree) = git_work_tree() else {
            return self;
        };
        let is_work_tree_root =
            hook_cwd == work_tree || is_same_file(hook_cwd, work_tree).unwrap_or(false);
        if !is_work_tree_root {
            self.env(EnvVars::GIT_WORK_TREE, work_tree);
        }
        self
    }

    fn sanitize_git_repo_env(&mut self) -> &mut Self {
        for key in GIT_REPO_LOCAL_ENVS {
            self.env_remove(key);
        }
        self
    }
}

pub(crate) fn git_cmd() -> Result<Cmd, Error> {
    let mut cmd = Cmd::new(GIT.as_ref().map_err(|&e| Error::GitNotFound(e))?);
    cmd.hidden_args(["-c", "core.useBuiltinFSMonitor=false"]);
    if let Some(work_tree) = git_work_tree() {
        cmd.env(EnvVars::GIT_WORK_TREE, work_tree);
    }

    Ok(cmd)
}

/// Discover the repository from `dir` even when a hook exported its own Git directory.
pub(crate) fn git_cmd_at(dir: &Path) -> Result<Cmd, Error> {
    let mut cmd = git_cmd()?;
    cmd.sanitize_git_repo_env().current_dir(dir);
    Ok(cmd)
}

/// Return the directory Git searches for executable hook files.
pub(crate) fn effective_hooks_dir() -> Result<&'static Path, &'static Error> {
    Ok(&REPO.as_ref()?.hooks_dir)
}

/// Return the absolute hooks directory, including any `core.hooksPath` override.
pub(crate) async fn hooks_dir() -> Result<&'static Path> {
    let hooks_dir = effective_hooks_dir()?;
    // `core.hooksPath=` is a particularly dangerous case: Git treats it as
    // configured, but resolves `--git-path hooks` to the current directory. If
    // we accepted that value, install/uninstall would write or remove hook
    // shims from the worktree root. Keep the explicit `core.hooksPath=.` case
    // working, but reject the empty-string variant.
    if hooks_dir.clean() == *crate::fs::CWD
        && let Some(path) = config::scoped_value(None, "core.hooksPath").await?
        && path.is_empty()
    {
        Err(Error::InvalidHooksPath(PathBuf::from(".")).into())
    } else {
        Ok(hooks_dir)
    }
}

/// Whether `core.hooksPath` is configured exclusively outside this repository.
/// An explicitly empty value still changes where Git looks for hooks.
pub(crate) async fn has_external_hooks_path() -> Result<bool, Error> {
    let key = "core.hooksPath";
    Ok(config::scoped_value(None, key).await?.is_some()
        && config::scoped_value(Some("--local"), key).await?.is_none()
        && config::scoped_value(Some("--worktree"), key)
            .await?
            .is_none())
}

impl Repo {
    /// Discover repository directories from an absolute `cwd`, storing absolute paths.
    #[instrument(level = "trace")]
    fn discover(cwd: &Path) -> Result<Self, Error> {
        let rev_parse = |args: &[&str]| -> Result<_, Error> {
            let mut cmd = git_cmd()?;
            cmd.current_dir(cwd)
                .arg("rev-parse")
                .args(args)
                // Keep diagnostics stable so discovery errors can be identified.
                .env(EnvVars::LC_ALL, "C");
            let output = cmd.inner.as_std_mut().output()?;
            // Preserve errors from an invalid GIT_DIR or .git file.
            if !output.status.success()
                && output
                    .stderr
                    .split(|&b| b == b'\n')
                    .any(|line| line.starts_with(b"fatal: not a git repository (or any"))
            {
                return Err(Error::NotRepository);
            }
            Ok((cmd, output))
        };

        // Keep --show-toplevel last: bare repositories can resolve the Git paths
        // even though querying their working tree fails.
        // Keep Git's default path format for hooks. With core.hooksPath=,
        // --path-format=absolute fails instead of returning the current directory.
        let (cmd, output) = rev_parse(&[
            "--absolute-git-dir",
            "--git-common-dir",
            "--git-path",
            "hooks",
            "--show-toplevel",
        ])?;
        let output = if output.stdout.is_empty() {
            cmd.check_output(output)?
        } else {
            output
        };
        let stdout = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);

        let (git_dir, common_dir, hooks_dir, root) = if output.status.success()
            && let Some((git_dir, common_dir, hooks_dir, root)) =
                stdout.split(|&b| b == b'\n').collect_tuple()
        {
            (
                path_from_bytes(git_dir)?,
                path_from_bytes(common_dir)?,
                path_from_bytes(hooks_dir)?,
                Ok(path_from_bytes(root)?),
            )
        } else {
            // rev-parse cannot NUL-delimit these paths. Query them separately
            // for paths containing newlines or a repository without a worktree.
            let path = |args: &[&str]| -> Result<PathBuf, Error> {
                let (cmd, output) = rev_parse(args)?;
                let output = cmd.check_output(output)?;
                let stdout = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
                path_from_bytes(stdout).map_err(Error::from)
            };
            (
                path(&["--absolute-git-dir"])?,
                path(&["--git-common-dir"])?,
                path(&["--git-path", "hooks"])?,
                path(&["--show-toplevel"]),
            )
        };
        let state = Self {
            root: root.map(|root| dunce::canonicalize(&root).unwrap_or(root)),
            git_dir,
            common_dir: cwd.join(common_dir),
            hooks_dir: cwd.join(hooks_dir),
        };
        debug!(?state, "Git repository state");
        Ok(state)
    }
}

/// Compute the file mode for a newly created file based on `core.sharedRepository`.
///
/// This mirrors the relevant parts of Git's `git_config_perm` in `setup.c`
/// and `calc_shared_perm` in `path.c`.
fn apply_shared_repository_file_mode(value: &str, mode: u32) -> Option<u32> {
    const PERM_GROUP: u32 = 0o660;
    const PERM_EVERYBODY: u32 = 0o664;

    fn apply(mode: u32, mut tweak: u32, replace: bool) -> u32 {
        // From Git's `calc_shared_perm`: if the original file is not
        // user-writable, do not introduce any write bits via the shared
        // repository permission tweak.
        if mode & 0o200 == 0 {
            tweak &= !0o222;
        }
        // Also from `calc_shared_perm`: for executable files, mirror read bits
        // into execute bits so an explicit mode like 0640 becomes 0750 when
        // applied to a 0755 file.
        if mode & 0o100 != 0 {
            tweak |= (tweak & 0o444) >> 2;
        }
        // Named values like `group` and `all` add permissions on top of the
        // existing mode, while octal values replace the low permission bits.
        if replace {
            (mode & !0o777) | tweak
        } else {
            mode | tweak
        }
    }

    let value = value.trim().to_ascii_lowercase();
    let (tweak, replace) = match value.as_str() {
        "" | "umask" | "false" | "no" | "off" | "0" => return None,
        "group" | "true" | "yes" | "on" | "1" => (PERM_GROUP, false),
        "all" | "world" | "everybody" | "2" => (PERM_EVERYBODY, false),
        // Parsed like Git's `git_config_perm`, which also accepts explicit
        // octal modes such as `0640`.
        _ => (u32::from_str_radix(&value, 8).ok()?, true),
    };

    // `git_config_perm` rejects explicit modes that do not grant user read/write.
    if replace && tweak & 0o600 != 0o600 {
        return None;
    }

    Some(apply(mode, tweak, replace))
}

/// Resolve the file mode implied by `core.sharedRepository` for a newly created file.
pub(crate) async fn shared_repository_file_mode(mode: u32) -> Result<u32> {
    let output = git_cmd()?
        .arg("config")
        .arg("--get")
        .arg("core.sharedRepository")
        .check(false)
        .output()
        .await?;
    if output.status.success() {
        let value = str::from_utf8(&output.stdout)?;
        Ok(apply_shared_repository_file_mode(value, mode).unwrap_or(mode))
    } else {
        Ok(mode)
    }
}

/// A full hexadecimal Git object ID in SHA-1 or SHA-256 format.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GitOid<'a>(&'a str);

impl<'a> GitOid<'a> {
    pub(crate) fn parse(rev: &'a str) -> Option<Self> {
        if matches!(rev.len(), 40 | 64) && is_hex_revision(rev.as_bytes()) {
            Some(Self(rev))
        } else {
            None
        }
    }

    pub(crate) fn as_str(self) -> &'a str {
        self.0
    }
}

/// Whether a revision is a nonempty hexadecimal string, including abbreviations.
pub(crate) fn is_hex_revision(rev: &[u8]) -> bool {
    !rev.is_empty() && rev.iter().all(u8::is_ascii_hexdigit)
}

/// Check if a git revision exists
pub(crate) async fn rev_exists(rev: &str) -> Result<bool, Error> {
    let output = git_cmd()?
        .arg("cat-file")
        // Exit with zero status if <object> exists and is a valid object.
        .arg("-e")
        .arg(rev)
        .check(false)
        .output()
        .await?;
    Ok(output.status.success())
}

/// Resolve a revision to its full commit ID, peeling annotated tags.
pub(crate) async fn resolve_commit(repo: &Path, rev: &str) -> Result<String, Error> {
    resolve_commit_with(git_cmd_at(repo)?, rev).await
}

async fn resolve_commit_with(mut cmd: Cmd, rev: &str) -> Result<String, Error> {
    let output = cmd
        .args(["rev-parse", "--verify", "--end-of-options"])
        .arg(format!("{rev}^{{commit}}"))
        .output()
        .await?;
    Ok(str::from_utf8(output.stdout.trim_ascii())?.to_owned())
}

/// Return false if the proposed ancestor does not resolve to a local commit
/// or is not an ancestor of `commit`.
pub(crate) async fn is_known_ancestor(ancestor: &str, commit: &str) -> Result<bool, Error> {
    let mut cmd = git_cmd()?;
    let output = cmd
        .arg("merge-base")
        .arg("--is-ancestor")
        .arg(ancestor)
        .arg(commit)
        .check(false)
        .output()
        .await?;

    if output.status.code() == Some(1) {
        return Ok(false);
    }
    // An unfetched tip or a tag pointing to a blob can't serve as a diff base.
    // Only probe the tip when merge-base couldn't answer the ancestry question.
    if !output.status.success() && !rev_exists(&format!("{ancestor}^{{commit}}")).await? {
        return Ok(false);
    }

    cmd.check_output(output)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use assert_cmd::assert::OutputAssertExt;
    use semver::Version;

    #[cfg(unix)]
    use super::Repo;
    use super::{GIT, apply_shared_repository_file_mode};
    #[cfg(unix)]
    use crate::fs::PathClean;

    /// Feature checks use the upstream patch number even when Git includes a vendor build number.
    #[test]
    fn parse_git_version() {
        assert_eq!(
            super::parse_git_version(b"git version 2.44.1.windows.1\r\n"),
            Some(Version::new(2, 44, 1))
        );
        assert_eq!(
            super::parse_git_version(b"git version 2.54.0 (Apple Git-157)\n"),
            Some(Version::new(2, 54, 0))
        );
        assert_eq!(super::parse_git_version(b"git version unknown\n"), None);
    }

    pub(super) fn run_git(path: &Path, args: &[&str]) {
        let mut command = Command::new(GIT.as_ref().unwrap());
        command.current_dir(path).args(args);

        command.assert().success();
    }

    #[cfg(unix)]
    #[test]
    fn repository_paths_preserve_special_characters() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;

        let tmp = tempfile::tempdir().unwrap();
        let names: &[&[u8]] = &[
            b"repo\nwith newline\n",
            b"repo with spaces ",
            #[cfg(not(target_os = "macos"))]
            b"repo-\xff",
        ];
        for name in names {
            let repo = tmp.path().join(OsStr::from_bytes(name));
            let subdir = repo.join("subdir");
            fs_err::create_dir_all(&subdir).unwrap();
            run_git(&repo, &["init"]);

            let state = Repo::discover(&subdir).unwrap();
            assert_eq!(state.root.unwrap(), dunce::canonicalize(&repo).unwrap());
            assert_eq!(
                state.git_dir,
                dunce::canonicalize(repo.join(".git")).unwrap()
            );
            assert_eq!(state.common_dir.clean(), repo.join(".git"));
            assert_eq!(state.hooks_dir.clean(), repo.join(".git/hooks"));

            for hooks_dir in ["custom\nhooks ", " "] {
                run_git(&repo, &["config", "core.hooksPath", hooks_dir]);
                let state = Repo::discover(&subdir).unwrap();
                assert_eq!(state.hooks_dir.clean(), repo.join(hooks_dir));
            }

            let bare = repo.join("bare\n");
            run_git(&repo, &["init", "--bare", "bare\n"]);
            let state = Repo::discover(&bare).unwrap();
            assert!(state.root.is_err());
            assert_eq!(state.git_dir, dunce::canonicalize(&bare).unwrap());
            assert_eq!(state.common_dir.clean(), bare);
            assert_eq!(state.hooks_dir.clean(), bare.join("hooks"));
        }
    }

    #[test]
    fn shared_repository_group_mode_matches_git_behavior() {
        for value in ["group", "true", "yes", "on", "1"] {
            assert_eq!(apply_shared_repository_file_mode(value, 0o755), Some(0o775));
        }
    }

    #[test]
    fn shared_repository_everybody_mode_matches_git_behavior() {
        for value in ["all", "world", "everybody", "2"] {
            assert_eq!(apply_shared_repository_file_mode(value, 0o755), Some(0o775));
        }
    }

    #[test]
    fn shared_repository_octal_mode_matches_git_behavior() {
        assert_eq!(
            apply_shared_repository_file_mode("0640", 0o644),
            Some(0o640)
        );
        assert_eq!(
            apply_shared_repository_file_mode("0640", 0o755),
            Some(0o750)
        );
    }

    #[test]
    fn shared_repository_umask_or_invalid_values_do_not_override_mode() {
        for value in ["", "umask", "false", "no", "off", "0", "invalid", "0400"] {
            assert_eq!(apply_shared_repository_file_mode(value, 0o755), None);
        }
    }
}
