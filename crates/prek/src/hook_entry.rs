use std::ffi::{OsStr, OsString};
use std::ops::Deref;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use crate::config::Shell;
use crate::hook::Error;
use crate::languages::resolve_command;
use crate::store::Store;

pub(crate) fn expand_arg(arg: String, hook_repo: &Path, config_dir: &Path) -> OsString {
    let paths = [("{hook_repo}", hook_repo), ("{config_dir}", config_dir)];
    let mut expanded = OsString::new();
    let mut end = 0;

    // Scan only the original argument. An inserted directory name may contain a placeholder.
    for (start, _) in arg.match_indices('{') {
        let rest = &arg[start..];
        if let Some((token, path)) = paths.iter().find(|(token, _)| rest.starts_with(token)) {
            expanded.push(&arg[end..start]);
            expanded.push(path);
            end = start + token.len();
        }
    }

    if end == 0 {
        return arg.into();
    }
    expanded.push(&arg[end..]);
    expanded
}

#[derive(Debug)]
pub(crate) struct PreparedHookEntry {
    argv: Vec<OsString>,
    _temp_dir: Option<TempDir>,
}

impl PreparedHookEntry {
    pub(crate) fn argv(argv: Vec<OsString>) -> Self {
        Self {
            argv,
            _temp_dir: None,
        }
    }

    fn shell(argv: Vec<OsString>, temp_dir: TempDir) -> Self {
        Self {
            argv,
            _temp_dir: Some(temp_dir),
        }
    }

    pub(crate) fn argv_mut(&mut self) -> &mut Vec<OsString> {
        &mut self.argv
    }
}

impl Deref for PreparedHookEntry {
    type Target = [OsString];

    fn deref(&self) -> &Self::Target {
        &self.argv
    }
}

#[derive(Debug, Clone)]
pub(crate) enum HookEntry {
    Argv(ArgvHookEntry),
    Shell(ShellHookEntry),
}

impl HookEntry {
    pub(crate) fn new(
        hook: String,
        entry: String,
        shell: Option<Shell>,
        config_dir: &Path,
    ) -> Self {
        match shell {
            Some(shell) => Self::Shell(ShellHookEntry { hook, entry, shell }),
            None => Self::Argv(ArgvHookEntry {
                hook,
                entry,
                config_dir: config_dir.to_path_buf(),
            }),
        }
    }

    /// Split the entry and resolve the command by parsing its shebang.
    pub(crate) fn resolve(
        &self,
        repo_path: &Path,
        env_path: Option<&OsStr>,
        cwd: &Path,
        store: &Store,
    ) -> Result<PreparedHookEntry, Error> {
        match self {
            Self::Argv(entry) => entry.resolve(repo_path, env_path, cwd),
            Self::Shell(entry) => entry.resolve(env_path, cwd, store),
        }
    }

    /// Resolve a `language: script` entry.
    ///
    /// Without `shell`, the first token is a repository-relative script path. With `shell`,
    /// the entry is shell source and is not rewritten as a script path.
    pub(crate) fn resolve_script(
        &self,
        repo_path: &Path,
        env_path: Option<&OsStr>,
        cwd: &Path,
        store: &Store,
    ) -> Result<PreparedHookEntry, Error> {
        match self {
            Self::Argv(entry) => entry.resolve_script(repo_path, env_path, cwd),
            Self::Shell(entry) => entry.resolve(env_path, cwd, store),
        }
    }

    /// Return the argv-style entry, or `None` when `entry` is shell source.
    pub(crate) fn as_argv_entry(&self) -> Option<&ArgvHookEntry> {
        match self {
            Self::Argv(entry) => Some(entry),
            Self::Shell(_) => None,
        }
    }

    /// Return the argv-style entry after its execution path has rejected `shell`.
    ///
    /// # Panics
    ///
    /// Panics if this entry is shell source.
    pub(crate) fn expect_argv_entry(&self) -> &ArgvHookEntry {
        match self {
            Self::Argv(entry) => entry,
            Self::Shell(entry) => panic!(
                "hook `{}` uses `shell` in an argv-only execution path",
                entry.hook
            ),
        }
    }
}

/// An entry that can be interpreted as an argument vector without shell evaluation.
#[derive(Debug, Clone)]
pub(crate) struct ArgvHookEntry {
    hook: String,
    entry: String,
    config_dir: PathBuf,
}

impl ArgvHookEntry {
    /// Split the entry and resolve the command by parsing its shebang.
    pub(crate) fn resolve(
        &self,
        repo_path: &Path,
        env_path: Option<&OsStr>,
        cwd: &Path,
    ) -> Result<PreparedHookEntry, Error> {
        let argv = self.split_expanded(repo_path)?;
        let argv = resolve_command(argv, env_path, cwd);

        Ok(PreparedHookEntry::argv(argv))
    }

    /// Resolve an argv-style `language: script` entry.
    fn resolve_script(
        &self,
        repo_path: &Path,
        env_path: Option<&OsStr>,
        cwd: &Path,
    ) -> Result<PreparedHookEntry, Error> {
        let mut argv = self.split_expanded(repo_path)?;
        argv[0] = repo_path.join(&argv[0]).into_os_string();
        let argv = resolve_command(argv, env_path, cwd);

        Ok(PreparedHookEntry::argv(argv))
    }

    /// Split the entry into an argument vector.
    pub(crate) fn split(&self) -> Result<Vec<OsString>, Error> {
        self.split_with(OsString::from)
    }

    /// Expand path placeholders after splitting so directories with spaces stay in one argument.
    pub(crate) fn split_expanded(&self, repo_path: &Path) -> Result<Vec<OsString>, Error> {
        self.split_with(|arg| expand_arg(arg, repo_path, &self.config_dir))
    }

    fn split_with(&self, convert: impl FnMut(String) -> OsString) -> Result<Vec<OsString>, Error> {
        let mut words = shlex::Shlex::new(&self.entry);
        let argv: Vec<_> = words.by_ref().map(convert).collect();
        if words.had_error {
            return Err(Error::Hook {
                hook: self.hook.clone(),
                error: anyhow::anyhow!("Failed to parse entry `{}` as commands", self.entry),
            });
        }
        if argv.is_empty() {
            return Err(Error::Hook {
                hook: self.hook.clone(),
                error: anyhow::anyhow!("Failed to parse entry: entry is empty"),
            });
        }
        Ok(argv)
    }

    /// Get the original entry string.
    pub(crate) fn raw(&self) -> &str {
        &self.entry
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ShellHookEntry {
    hook: String,
    entry: String,
    shell: Shell,
}

impl ShellHookEntry {
    fn resolve(
        &self,
        env_path: Option<&OsStr>,
        cwd: &Path,
        store: &Store,
    ) -> Result<PreparedHookEntry, Error> {
        let temp_dir = tempfile::tempdir_in(store.scratch_path())?;
        let script_path = temp_dir
            .path()
            .join("entry")
            .with_extension(self.shell.extension());
        fs_err::write(&script_path, &self.entry).map_err(|err| Error::Hook {
            hook: self.hook.clone(),
            error: anyhow::anyhow!(err).context("Failed to write shell entry script"),
        })?;

        let argv = resolve_command(self.shell.argv_for_script(&script_path), env_path, cwd);
        Ok(PreparedHookEntry::shell(argv, temp_dir))
    }
}

impl Shell {
    fn extension(self) -> &'static str {
        match self {
            Self::Sh | Self::Bash => "sh",
            Self::Pwsh | Self::Powershell => "ps1",
            Self::Cmd => "cmd",
        }
    }

    fn argv_for_script(self, script_path: &Path) -> Vec<OsString> {
        let script = script_path.as_os_str().to_owned();
        match self {
            Self::Sh => vec![OsString::from("sh"), OsString::from("-e"), script],
            Self::Bash => bash_argv(script),
            Self::Pwsh => powershell_argv("pwsh", script),
            Self::Powershell => powershell_argv("powershell", script),
            Self::Cmd => cmd_argv(script),
        }
    }
}

fn bash_argv(script: OsString) -> Vec<OsString> {
    // Avoid user startup files for deterministic hook behavior. `-e` fails on the first
    // failing command, and `-o pipefail` makes failing pipeline segments fail the script.
    const BASH_ARGV_PREFIX: &[&str] = &["bash", "--noprofile", "--norc", "-eo", "pipefail"];

    let mut argv = BASH_ARGV_PREFIX
        .iter()
        .map(OsString::from)
        .collect::<Vec<_>>();
    argv.push(script);
    argv
}

fn powershell_argv(command: &str, script: OsString) -> Vec<OsString> {
    let mut argv = vec![
        OsString::from(command),
        // Avoid user profile scripts and prompts in hook execution.
        OsString::from("-NoProfile"),
        OsString::from("-NonInteractive"),
    ];
    #[cfg(windows)]
    // Allow running prek's temporary script without changing the user's execution policy.
    argv.extend([OsString::from("-ExecutionPolicy"), OsString::from("Bypass")]);
    argv.extend([OsString::from("-File"), script]);
    argv
}

fn cmd_argv(script: OsString) -> Vec<OsString> {
    // `/D` disables AutoRun, `/E:ON` enables command extensions, `/V:OFF` disables
    // delayed expansion, `/S` normalizes quote handling, `/C` runs and exits, and
    // `CALL` executes the temporary script while preserving `%*` argument access.
    const CMD_ARGV_PREFIX: &[&str] = &["cmd", "/D", "/E:ON", "/V:OFF", "/S", "/C", "CALL"];

    let mut argv = CMD_ARGV_PREFIX
        .iter()
        .map(OsString::from)
        .collect::<Vec<_>>();
    argv.push(script);
    argv
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::expand_arg;

    /// Paths inserted for one placeholder must stay literal when another placeholder follows it.
    #[test]
    fn expansion_preserves_placeholders_in_directory_names() {
        let arg = expand_arg(
            "--paths={hook_repo}:{config_dir}:{unknown}".to_owned(),
            Path::new("my {config_dir}"),
            Path::new("{hook_repo}"),
        );
        assert_eq!(arg, "--paths=my {config_dir}:{hook_repo}:{unknown}");
    }
}
