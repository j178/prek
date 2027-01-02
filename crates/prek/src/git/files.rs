//! Path selection, worktree diffs, and index updates for hooks.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::str::Utf8Error;

use anyhow::Result;
use rustc_hash::FxHashSet;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::RwLock;
use tracing::{debug, instrument};

use super::{Error, GIT, GIT_VERSION, apply_git_work_tree, git_cmd, git_dir, root};
use crate::fs::path_from_bytes;
use crate::process::{self, Cmd, StatusError};

/// Decode NUL-separated paths without changing their spelling or base directory.
fn zsplit(s: &[u8]) -> Result<Vec<PathBuf>, Utf8Error> {
    s.split(|&b| b == b'\0')
        .filter(|slice| !slice.is_empty())
        .map(path_from_bytes)
        .collect()
}

/// Encode a path for Git without changing its spelling or base directory.
#[cfg(unix)]
#[expect(clippy::unnecessary_wraps)]
fn path_to_git_bytes(path: &Path) -> std::io::Result<&[u8]> {
    use std::os::unix::ffi::OsStrExt as _;

    Ok(path.as_os_str().as_bytes())
}

/// Encode a path for Git without changing its spelling or base directory.
#[cfg(not(unix))]
fn path_to_git_bytes(path: &Path) -> std::io::Result<&[u8]> {
    path.to_str().map(str::as_bytes).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("Path is not valid UTF-8: `{}`", path.display()),
        )
    })
}

/// Return whether the index changes any file with one of these names, in any directory.
pub(crate) async fn has_staged_file_named(cwd: &Path, names: &[&str]) -> Result<bool, Error> {
    let mut cmd = git_cmd()?;
    cmd.current_dir(cwd)
        .arg("diff")
        .hidden_args(["--no-ext-diff"])
        // Rename detection reads blobs, which a partial clone may have to fetch.
        .args(["--cached", "--name-only", "--no-renames"])
        .args(["--no-relative", "-z", "--"]);
    for name in names {
        cmd.arg(format!(":(top,glob)**/{name}"));
    }
    let output = cmd.check(true).output().await?;
    Ok(!output.stdout.is_empty())
}

/// Return newly staged paths under `root`, relative to `root` (the hook's working directory).
///
/// For example, with `root = <repo>/project`, `<repo>/project/file.rs` is returned as `file.rs`.
pub(crate) async fn staged_added_files(root: &Path) -> Result<Vec<PathBuf>, Error> {
    let output = git_cmd()?
        .current_dir(root)
        .arg("diff")
        .hidden_args(["--no-ext-diff"])
        .arg("--cached")
        .arg("--relative")
        .arg("--name-only")
        .arg("--diff-filter=A")
        .arg("-z")
        .check(true)
        .output()
        .await?;
    Ok(zsplit(&output.stdout)?)
}

/// Return changed paths relative to the repository root.
///
/// `root` selects the repository. Results cover the whole repository, even when
/// `root` is a subdirectory; each `FileEntry.path` retains its repository-relative prefix.
pub(crate) async fn changed_files(
    old: &str,
    new: &str,
    root: &Path,
    include_deleted: bool,
) -> Result<Vec<FileEntry>, Error> {
    // Try three-dot syntax first (merge-base diff), which works for commits
    let output = diff_files_cmd(include_deleted)?
        .current_dir(root)
        .arg(format!("{old}...{new}"))
        .check(false)
        .output()
        .await?;

    if output.status.success() {
        return parse_diff_files(&output.stdout);
    }

    // Fall back to two-dot syntax, which works with both commits and trees
    let output = diff_files_cmd(include_deleted)?
        .current_dir(root)
        .arg(format!("{old}..{new}"))
        .check(true)
        .output()
        .await?;
    parse_diff_files(&output.stdout)
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum FileMode {
    Regular,
    Executable,
    Symlink,
    Submodule,
}

pub(crate) struct FileEntry {
    pub(crate) path: PathBuf,
    pub(crate) deleted_mode: Option<FileMode>,
}

impl From<PathBuf> for FileEntry {
    fn from(path: PathBuf) -> Self {
        Self {
            path,
            deleted_mode: None,
        }
    }
}

fn diff_files_cmd(include_deleted: bool) -> Result<Cmd, Error> {
    let mut cmd = raw_diff_cmd()?;
    if !include_deleted {
        cmd.arg("--diff-filter=d");
    }
    Ok(cmd)
}

fn raw_diff_cmd() -> Result<Cmd, Error> {
    let mut cmd = git_cmd()?;
    // Each record has one repository-relative path. Renames become independent
    // additions and deletions, regardless of Git's similarity heuristics.
    // Full IDs spare Git the object lookups needed to find unique abbreviations.
    cmd.args(["diff", "--raw", "--no-renames", "--no-relative", "-z"])
        .hidden_args(["--no-ext-diff", "--no-abbrev"]);
    Ok(cmd)
}

/// One header/path pair from `git diff --raw -z --no-renames`.
pub(crate) struct RawDiffRecord<'a> {
    header: &'a [u8],
    pub(crate) path: PathBuf,
}

impl<'a> RawDiffRecord<'a> {
    fn parse(header: &'a [u8], path: Option<&[u8]>) -> Result<Self, Error> {
        let header = header.strip_prefix(b":").ok_or(Error::InvalidDiffFile)?;
        let path = path
            .filter(|path| !path.is_empty())
            .ok_or(Error::InvalidDiffFile)?;
        Ok(Self {
            header,
            path: path_from_bytes(path)?,
        })
    }

    pub(crate) fn is_gitlink(&self) -> bool {
        self.header
            .split(|&b| b == b' ')
            .take(2)
            .any(|mode| mode == b"160000")
    }

    fn deleted_mode(&self) -> Result<Option<FileMode>, Error> {
        if !self.header.ends_with(b" D") {
            return Ok(None);
        }

        match self.header.split(|&b| b == b' ').next() {
            Some(b"100644") => Ok(Some(FileMode::Regular)),
            Some(b"100755") => Ok(Some(FileMode::Executable)),
            Some(b"120000") => Ok(Some(FileMode::Symlink)),
            Some(b"160000") => Ok(Some(FileMode::Submodule)),
            _ => Err(Error::InvalidDiffFile),
        }
    }
}

pub(crate) fn raw_diff_records(
    output: &[u8],
) -> impl Iterator<Item = Result<RawDiffRecord<'_>, Error>> {
    let mut fields = output.split(|&byte| byte == b'\0');
    std::iter::from_fn(move || {
        let header = fields.next().filter(|header| !header.is_empty())?;
        Some(RawDiffRecord::parse(header, fields.next()))
    })
}

/// Output from `diff_files_cmd` contains repository-relative paths.
fn parse_diff_files(output: &[u8]) -> Result<Vec<FileEntry>, Error> {
    let mut files = Vec::new();
    for record in raw_diff_records(output) {
        let record = record?;
        files.push(FileEntry {
            deleted_mode: record.deleted_mode()?,
            path: record.path,
        });
    }
    Ok(files)
}

/// Return indexed paths matching `paths`, relative to `cwd`.
///
/// Relative input paths are also interpreted relative to `cwd`. Absolute input
/// paths still produce paths relative to `cwd`.
#[instrument(level = "trace", skip(paths))]
pub(crate) async fn ls_files<P>(
    cwd: &Path,
    paths: impl IntoIterator<Item = P>,
) -> Result<Vec<PathBuf>, Error>
where
    P: AsRef<Path>,
{
    let mut cmd = git_cmd()?;
    cmd.current_dir(cwd)
        .args(["--literal-pathspecs", "ls-files"]);
    // A conflicted path can have up to three index entries.
    if GIT_VERSION
        .as_ref()
        .is_some_and(|version| (version.major, version.minor) >= (2, 31))
    {
        cmd.arg("--deduplicate");
    }
    cmd.args(["-z", "--"]);
    for path in paths {
        cmd.arg(path.as_ref());
    }
    let output = cmd.check(true).output().await?;

    Ok(zsplit(&output.stdout)?)
}

/// Return staged paths relative to the repository root.
///
/// `root` selects the repository. Results cover the whole repository, even when
/// `root` is a subdirectory; each `FileEntry.path` retains its repository-relative prefix.
pub(crate) async fn staged_files(
    root: &Path,
    include_deleted: bool,
) -> Result<Vec<FileEntry>, Error> {
    let output = diff_files_cmd(include_deleted)?
        .current_dir(root)
        .arg("--cached")
        .check(true)
        .output()
        .await?;
    parse_diff_files(&output.stdout)
}

pub(crate) struct WorktreeStatus {
    pub(crate) unmerged: bool,
    pub(crate) unstaged: Vec<PathBuf>,
    pub(crate) intent_to_add: Vec<PathBuf>,
}

/// Check conflicts and unstaged changes together. Paths are relative to the repository root.
pub(crate) async fn worktree_status(cwd: &Path) -> Result<WorktreeStatus, Error> {
    let output = worktree_status_cmd(cwd)?.output().await?;
    parse_worktree_status(&output.stdout)
}

pub(crate) fn worktree_status_sync(cwd: &Path) -> Result<WorktreeStatus, Error> {
    let output = worktree_status_cmd(cwd)?.output_sync()?;
    parse_worktree_status(&output.stdout)
}

fn worktree_status_cmd(cwd: &Path) -> Result<Cmd, Error> {
    let mut cmd = git_cmd()?;
    cmd.current_dir(cwd).args([
        "diff",
        "--name-status",
        "-z",
        "--no-renames",
        "--no-relative",
        "--no-ext-diff",
        "--ignore-submodules",
    ]);

    Ok(cmd)
}

fn parse_worktree_status(output: &[u8]) -> Result<WorktreeStatus, Error> {
    let mut status = WorktreeStatus {
        unmerged: false,
        unstaged: Vec::new(),
        intent_to_add: Vec::new(),
    };
    // Disabling renames gives each status exactly one NUL-terminated, unquoted path.
    let mut fields = output.split(|&byte| byte == b'\0');
    while let Some(change) = fields.next().filter(|field| !field.is_empty()) {
        let path = fields
            .next()
            .filter(|path| !path.is_empty())
            .ok_or(Error::InvalidDiffFile)?;
        let path = path_from_bytes(path)?;
        match change {
            b"U" => status.unmerged = true,
            // Unstaged additions are intent-to-add entries; untracked files are omitted.
            b"A" => status.intent_to_add.push(path.clone()),
            _ => {}
        }
        status.unstaged.push(path);
    }
    Ok(status)
}

/// Restore exactly these indexed files. Relative paths are interpreted from `cwd`.
pub(crate) fn checkout_files(cwd: &Path, paths: &[PathBuf]) -> Result<(), Error> {
    use std::io::{BufWriter, Seek, Write};

    if paths.is_empty() {
        return Ok(());
    }

    // NUL-delimited stdin avoids pathspec expansion and command-line limits.
    // A file avoids needing a writer thread during synchronous cleanup.
    let mut input = tempfile::tempfile()?;
    {
        let mut writer = BufWriter::new(&mut input);
        for path in paths {
            writer.write_all(path_to_git_bytes(path)?)?;
            writer.write_all(b"\0")?;
        }

        writer.flush()?;
    }

    input.rewind()?;

    git_cmd()?
        .current_dir(cwd)
        .args([
            "-c",
            "submodule.recurse=0",
            "checkout-index",
            "--force",
            "--index",
            "-z",
            "--stdin",
        ])
        .stdin(input)
        .output_sync()?;

    Ok(())
}

pub(crate) fn is_in_merge_conflict() -> Result<bool> {
    let git_dir = git_dir()?;
    Ok(git_dir.join("MERGE_HEAD").try_exists()? && git_dir.join("MERGE_MSG").try_exists()?)
}

/// Return paths involved in the merge relative to the repository root.
///
/// `root` selects the repository. Both the diff and `MERGE_MSG` paths use the
/// repository root as their base, including when `root` is a subdirectory.
pub(crate) async fn conflicted_files(root: &Path) -> Result<Vec<PathBuf>> {
    let tree = git_cmd()?
        .current_dir(root)
        .arg("write-tree")
        .check(true)
        .output()
        .await?;

    let output = git_cmd()?
        .current_dir(root)
        .arg("diff")
        .arg("--name-only")
        .arg("--no-relative")
        .hidden_args(["--no-ext-diff"])
        .arg("-z")
        .arg("-m") // Show diffs for merge commits in the default format.
        .arg(str::from_utf8(&tree.stdout)?.trim_ascii())
        .arg("HEAD")
        .arg("MERGE_HEAD")
        .arg("--")
        .check(true)
        .output()
        .await?;

    Ok(zsplit(&output.stdout)?
        .into_iter()
        .chain(parse_merge_msg_for_conflicts().await?)
        .collect::<HashSet<PathBuf>>()
        .into_iter()
        .collect())
}

/// Return conflict paths recorded in `MERGE_MSG`, relative to the repository root.
async fn parse_merge_msg_for_conflicts() -> Result<Vec<PathBuf>> {
    let git_dir = git_dir()?;
    let merge_msg = git_dir.join("MERGE_MSG");
    let content = fs_err::tokio::read_to_string(&merge_msg).await?;
    let conflicts = content
        .lines()
        // Conflicted files start with tabs
        .filter(|line| line.starts_with('\t') || line.starts_with("#\t"))
        .map(|line| line.trim_start_matches('#').trim().to_string())
        .map(PathBuf::from)
        .collect();

    Ok(conflicts)
}

// Projects share the repository's index. Worktree diffs may refresh its stat
// cache, so they may run together, but not while prek applies a staged fix.
static HOOK_INDEX: RwLock<()> = RwLock::const_new(());

/// Return a patch for unstaged changes under the absolute directory `path`.
///
/// File names are repository-relative by default, or relative to `path` when
/// `diff.relative=true`. Git's patch prefixes are retained.
#[instrument(level = "trace")]
pub(crate) async fn diff_worktree(path: &Path) -> Result<Vec<u8>, Error> {
    let _guard = HOOK_INDEX.read().await;
    let output = git_cmd()?
        .current_dir(path)
        .arg("diff")
        .hidden_args([
            "--full-index",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules",
        ])
        .arg("--")
        .arg(path)
        // This diff is only used as a best-effort before/after snapshot of
        // hook changes. Some CI environments keep enough of `.git` for
        // `git ls-files` but omit blob objects needed by `git diff`; Git then
        // exits 128 on stderr with empty stdout. Keep comparing stdout in that
        // case so `run --all-files` can still run against the files Git can
        // enumerate.
        .check(false)
        .output()
        .await?;
    if !output.status.success() {
        debug!(
            status = %output.status,
            stderr = %String::from_utf8_lossy(&output.stderr),
            "Continuing with git diff stdout despite non-zero exit status"
        );
    }
    Ok(output.stdout)
}

/// Capture staged changes under `project` by mode, path and full object ID.
pub(crate) async fn staged_diff(project: &Path) -> Result<Vec<u8>, Error> {
    let output = raw_diff_cmd()?
        .current_dir(project)
        .args(["--cached", "--ignore-submodules=none"])
        .args(["--", "."])
        .output()
        .await?;
    Ok(output.stdout)
}

/// Return repository-relative raw records and an applicable patch for one project.
pub(crate) async fn worktree_patch(project: &Path) -> Result<Vec<u8>, Error> {
    let _guard = HOOK_INDEX.read().await;
    // A user's diff.context may be zero. git apply needs context for interior hunks.
    let output = raw_diff_cmd()?
        .current_dir(project)
        .args(["--unified=3", "--binary"])
        .args(["--no-textconv", "--no-color"])
        .args(["--src-prefix=a/", "--dst-prefix=b/"])
        .args(["--submodule=short", "--ignore-submodules=none", "--", "."])
        .output()
        .await?;
    Ok(output.stdout)
}

/// Stage the inspected patch, not a fresh read of the working files.
pub(crate) async fn stage_patch(bytes: &[u8]) -> Result<()> {
    let _guard = HOOK_INDEX.write().await;
    git_cmd()?
        .current_dir(root()?)
        .args(["apply", "--cached", "--whitespace=nowarn", "-p1", "-"])
        .output_with_input(bytes)
        .await?;
    Ok(())
}

/// Create a tree object from the current index.
///
/// The name of the new tree object is printed to standard output.
/// The index must be in a fully merged state.
pub(crate) fn write_tree() -> Result<String, Error> {
    let output = git_cmd()?.arg("write-tree").check(true).output_sync()?;
    Ok(str::from_utf8(output.stdout.trim_ascii())?.to_string())
}

/// Return the input paths whose Git `filter` attribute is `lfs`.
///
/// Returned paths preserve their input spelling: relative paths are relative to
/// `current_dir`, and absolute paths stay absolute.
pub(crate) async fn lfs_files(
    current_dir: &Path,
    paths: &[&Path],
) -> Result<FxHashSet<PathBuf>, Error> {
    if paths.is_empty() {
        return Ok(FxHashSet::default());
    }

    let mut child = git_cmd()?
        .current_dir(current_dir)
        .arg("check-attr")
        .arg("filter")
        .arg("-z")
        .arg("--stdin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .check(true)
        .spawn()?;

    let mut stdout = child.stdout.take().expect("failed to open stdout");
    let mut stdin = child.stdin.take().expect("failed to open stdin");

    let writer = async move {
        for path in paths {
            stdin.write_all(path_to_git_bytes(path)?).await?;
            stdin.write_all(b"\0").await?;
        }
        stdin.shutdown().await?;
        Ok::<(), std::io::Error>(())
    };
    let reader = async move {
        let mut out = Vec::new();
        stdout.read_to_end(&mut out).await?;
        Ok::<_, std::io::Error>(out)
    };

    let (read_result, _write_result) = tokio::try_join!(biased; reader, writer)?;

    let status = child.wait().await?;
    if !status.success() {
        return Err(Error::Command(process::Error::Status {
            command: "git check-attr -z filter --stdin".to_string(),
            error: StatusError {
                status,
                output: None,
            },
        }));
    }

    let mut lfs_files = FxHashSet::default();
    let mut it = read_result.split(|&byte| byte == b'\0');
    while let (Some(file), Some(_attr), Some(value)) = (it.next(), it.next(), it.next()) {
        if value == b"lfs" {
            lfs_files.insert(path_from_bytes(file)?);
        }
    }

    Ok(lfs_files)
}

/// Return absolute submodule paths by joining their configured paths to `git_root`.
/// `git_root` must be the absolute repository root.
#[instrument(level = "trace")]
pub(crate) fn list_submodules(git_root: &Path) -> Result<Vec<PathBuf>, Error> {
    if !git_root.join(".gitmodules").exists() {
        return Ok(vec![]);
    }

    let git = GIT.as_ref().map_err(|&e| Error::GitNotFound(e))?;
    let mut cmd = Command::new(git);
    let output = apply_git_work_tree(&mut cmd)
        .current_dir(git_root)
        .arg("config")
        .arg("--null")
        .arg("--file")
        .arg(".gitmodules")
        .arg("--get-regexp")
        .arg(r"^submodule\..*\.path$")
        .output()?;

    let mut submodules = Vec::new();
    // With `--null`, Git separates each key from its value with `\n` and records with NUL.
    for entry in output.stdout.split(|&byte| byte == b'\0') {
        let Some(separator) = entry.iter().position(|&byte| byte == b'\n') else {
            continue;
        };
        let path = &entry[separator + 1..];
        if path.is_empty() {
            continue;
        }
        submodules.push(git_root.join(path_from_bytes(path)?));
    }
    Ok(submodules)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::path::Path;
    use std::path::PathBuf;

    #[cfg(unix)]
    use super::lfs_files;
    use super::{list_submodules, zsplit};
    use crate::git::tests::run_git;

    #[tokio::test]
    async fn worktree_status_with_staged_and_unstaged_changes() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        run_git(root, &["init"]);
        for name in ["staged.txt", "modified.txt", "deleted.txt"] {
            fs_err::write(root.join(name), "staged\n")?;
        }
        run_git(root, &["add", "."]);

        // A new repository has no HEAD but can still have a clean worktree.
        let status = super::worktree_status(root).await?;
        assert!(!status.unmerged);
        assert_eq!(status.unstaged, Vec::<PathBuf>::new());

        fs_err::write(root.join("modified.txt"), "unstaged\n")?;
        fs_err::remove_file(root.join("deleted.txt"))?;
        fs_err::write(root.join("intent.txt"), "")?;
        fs_err::write(root.join("untracked.txt"), "untracked\n")?;
        run_git(root, &["add", "--intent-to-add", "intent.txt"]);

        let status = super::worktree_status(root).await?;
        assert!(!status.unmerged);
        assert_eq!(
            status.unstaged,
            ["deleted.txt", "intent.txt", "modified.txt"].map(PathBuf::from)
        );
        assert_eq!(status.intent_to_add, [PathBuf::from("intent.txt")]);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn worktree_status_preserves_unquoted_path_bytes() -> anyhow::Result<()> {
        use std::os::unix::ffi::OsStrExt as _;

        let status =
            super::parse_worktree_status(b"M\0 leading\nname-\xff.txt \0D\0deleted.txt\0")?;
        assert!(!status.unmerged);
        let paths = status
            .unstaged
            .iter()
            .map(|path| path.as_os_str().as_bytes())
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [b" leading\nname-\xff.txt ".as_slice(), b"deleted.txt"]
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn zsplit_preserves_non_utf8_paths() {
        use std::os::unix::ffi::OsStrExt as _;

        let paths = zsplit(b"normal.py\0bad-\xff.py\0").unwrap();

        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0].as_os_str().as_bytes(), b"normal.py");
        assert_eq!(paths[1].as_os_str().as_bytes(), b"bad-\xff.py");
    }

    #[test]
    fn zsplit_preserves_leading_and_trailing_spaces() {
        let paths = zsplit(b" leading.py\0trailing.py \0").unwrap();

        assert_eq!(
            paths,
            vec![PathBuf::from(" leading.py"), PathBuf::from("trailing.py ")]
        );
    }

    #[cfg(unix)]
    #[test]
    fn diff_files_preserve_unusual_paths() -> anyhow::Result<()> {
        use std::os::unix::ffi::OsStrExt as _;

        let files = super::parse_diff_files(
            b":000000 100644 000000 abc123 A\0added.rs\0\
              :100644 000000 abc123 000000 D\0 leading\t\n\xff.rs\0\
              :100644 100644 abc123 def456 M\0modified.rs\0\
              :120000 000000 def456 000000 D\0link with spaces.rs\0",
        )?;

        assert_eq!(files.len(), 4);
        assert_eq!(files[0].path, Path::new("added.rs"));
        assert!(files[0].deleted_mode.is_none());
        assert_eq!(files[1].path.as_os_str().as_bytes(), b" leading\t\n\xff.rs");
        assert!(matches!(
            files[1].deleted_mode,
            Some(super::FileMode::Regular)
        ));
        assert_eq!(files[2].path, Path::new("modified.rs"));
        assert!(files[2].deleted_mode.is_none());
        assert_eq!(files[3].path, Path::new("link with spaces.rs"));
        assert!(matches!(
            files[3].deleted_mode,
            Some(super::FileMode::Symlink)
        ));
        Ok(())
    }

    #[test]
    fn list_submodules_preserves_spaces_in_paths() {
        let tmp = tempfile::tempdir().unwrap();
        run_git(tmp.path(), &["init"]);
        fs_err::write(
            tmp.path().join(".gitmodules"),
            "[submodule \"space\"]\n\tpath = modules/with space\n",
        )
        .unwrap();

        assert_eq!(
            list_submodules(tmp.path()).unwrap(),
            vec![tmp.path().join("modules/with space")]
        );
    }

    #[cfg(unix)]
    #[test]
    fn list_submodules_preserves_non_utf8_paths() {
        use std::os::unix::ffi::OsStrExt as _;

        let tmp = tempfile::tempdir().unwrap();
        run_git(tmp.path(), &["init"]);
        fs_err::write(
            tmp.path().join(".gitmodules"),
            b"[submodule \"raw\"]\n\tpath = modules/bad-\xff\n",
        )
        .unwrap();

        let submodules = list_submodules(tmp.path()).unwrap();

        assert_eq!(
            submodules[0]
                .strip_prefix(tmp.path())
                .unwrap()
                .as_os_str()
                .as_bytes(),
            b"modules/bad-\xff"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn lfs_files_preserves_non_utf8_paths() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;

        let tmp = tempfile::tempdir().unwrap();
        run_git(tmp.path(), &["init"]);
        fs_err::write(tmp.path().join(".gitattributes"), "* filter=lfs\n").unwrap();
        let path = Path::new(OsStr::from_bytes(b"bad-\xff.bin"));

        let files = lfs_files(tmp.path(), &[path]).await.unwrap();

        assert!(files.contains(path));
    }
}
