use std::ffi::{OsStr, OsString};
use std::ops::Deref;
use std::path::Path;

use anyhow::Context;
use tempfile::TempDir;

use crate::config::Shell;
use crate::hook::Error;
use crate::languages::resolve_command;
use crate::store::Store;

pub(crate) struct ExpandContext<'a> {
    pub(crate) hook_repo: &'a Path,
    pub(crate) config_dir: &'a Path,
}

impl ExpandContext<'_> {
    pub(crate) fn parse_command(&self, entry: &str) -> anyhow::Result<Vec<OsString>> {
        let words = shlex::split(entry)
            .with_context(|| format!("Failed to parse entry `{entry}` as commands"))?;
        if words.is_empty() {
            anyhow::bail!("Failed to parse entry: entry is empty");
        }
        Ok(self.expand_args(words))
    }

    pub(crate) fn expand_args(&self, args: Vec<String>) -> Vec<OsString> {
        args.into_iter().map(|arg| self.expand_arg(arg)).collect()
    }

    fn expand_arg(&self, arg: String) -> OsString {
        let paths = [
            ("{hook_repo}", self.hook_repo),
            ("{config_dir}", self.config_dir),
        ];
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
    Argv(Vec<OsString>),
    Literal(String),
    Shell(ShellHookEntry),
}

impl HookEntry {
    pub(crate) fn shell(hook: String, entry: String, shell: Shell) -> Self {
        Self::Shell(ShellHookEntry { hook, entry, shell })
    }

    pub(crate) fn argv(&self) -> anyhow::Result<&[OsString]> {
        match self {
            Self::Argv(argv) => Ok(argv),
            _ => anyhow::bail!("Expected a command entry"),
        }
    }

    pub(crate) fn literal(&self) -> anyhow::Result<&str> {
        match self {
            Self::Literal(text) => Ok(text),
            _ => anyhow::bail!("Expected a literal entry"),
        }
    }

    /// Resolve the executable in the hook environment.
    pub(crate) fn resolve(
        &self,
        env_path: Option<&OsStr>,
        cwd: &Path,
        store: &Store,
    ) -> anyhow::Result<PreparedHookEntry> {
        if let Self::Shell(entry) = self {
            return Ok(entry.resolve(env_path, cwd, store)?);
        }
        let argv = resolve_command(self.argv()?.to_vec(), env_path, cwd);
        Ok(PreparedHookEntry::argv(argv))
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

    use super::ExpandContext;

    /// Paths inserted for one placeholder must stay literal when another placeholder follows it.
    #[test]
    fn expansion_preserves_placeholders_in_directory_names() {
        let ctx = ExpandContext {
            hook_repo: Path::new("my {config_dir}"),
            config_dir: Path::new("{hook_repo}"),
        };
        let arg = ctx.expand_arg("--paths={hook_repo}:{config_dir}:{unknown}".to_owned());
        assert_eq!(arg, "--paths=my {config_dir}:{hook_repo}:{unknown}");
    }
}
