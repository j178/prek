use std::env::VarError;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::str::FromStr;

use tracing::info;

/// The process environment and its known variable names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvVars;

/// A named environment variable. Reads use the process environment by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvVar<'a, E = EnvVars> {
    name: &'a str,
    env: E,
}

impl<'a> EnvVar<'a> {
    pub const fn new(name: &'a str) -> Self {
        Self { name, env: EnvVars }
    }
}

impl<'a, E> EnvVar<'a, E> {
    pub const fn name(&self) -> &'a str {
        self.name
    }

    /// Select the environment consulted on each read, including lookups of pre-commit aliases.
    pub fn in_env<R: EnvVarsRead + ?Sized>(self, env: &R) -> EnvVar<'a, &R> {
        EnvVar {
            name: self.name,
            env,
        }
    }
}

impl<E: EnvVarsRead> EnvVar<'_, E> {
    /// Read a Unicode value, distinguishing a missing variable from a non-Unicode value.
    pub fn str(&self) -> Result<String, VarError> {
        self.os_str()
            .ok_or(VarError::NotPresent)?
            .into_string()
            .map_err(VarError::NotUnicode)
    }

    /// Read the value in its native encoding, checking supported pre-commit aliases if unset.
    pub fn os_str(&self) -> Option<OsString> {
        self.env.lookup(self.name).or_else(|| {
            let (_, fallback) = EnvVars::PRE_COMMIT_ALIASES
                .iter()
                .find(|(var, _)| var.name == self.name)?;
            let value = self.env.lookup(fallback.name)?;
            info!("Falling back to pre-commit environment variable for {fallback}");
            Some(value)
        })
    }

    /// An empty value still counts as set.
    pub fn is_set(&self) -> bool {
        self.os_str().is_some()
    }

    /// Read a case-insensitive boolean such as `true`, `no`, `on`, or `0`.
    /// A missing variable yields `Ok(None)`. An invalid value is returned as lossy Unicode text.
    pub fn bool(&self) -> Result<Option<bool>, String> {
        let Some(value) = self.os_str() else {
            return Ok(None);
        };
        let value = value.to_string_lossy();
        parse_boolish(&value)
            .map(Some)
            .ok_or_else(|| value.into_owned())
    }

    /// Parse a present value using `T`'s [`FromStr`] implementation. A missing variable yields
    /// `Ok(None)`. For prek's more permissive boolean syntax, use [`Self::bool`].
    pub fn parse<T: FromStr>(&self) -> Result<Option<T>, EnvParseError<T::Err>> {
        match self.str() {
            Ok(value) => value
                .parse()
                .map(Some)
                .map_err(|source| EnvParseError::Invalid { value, source }),
            Err(VarError::NotPresent) => Ok(None),
            Err(VarError::NotUnicode(value)) => Err(EnvParseError::NotUnicode(value)),
        }
    }
}

impl<E> AsRef<OsStr> for EnvVar<'_, E> {
    fn as_ref(&self) -> &OsStr {
        OsStr::new(self.name)
    }
}

impl<E> fmt::Display for EnvVar<'_, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

/// An environment variable was present but its value could not be parsed.
#[derive(Debug, thiserror::Error)]
pub enum EnvParseError<E> {
    #[error("environment variable is not valid Unicode: {0:?}")]
    NotUnicode(OsString),
    #[error("invalid environment variable value {value:?}: {source}")]
    Invalid { value: String, source: E },
}

pub trait EnvVarsRead {
    /// Look up this exact name in the environment.
    fn lookup(&self, name: &str) -> Option<OsString>;
}

impl<E: EnvVarsRead + ?Sized> EnvVarsRead for &E {
    fn lookup(&self, name: &str) -> Option<OsString> {
        (**self).lookup(name)
    }
}

impl EnvVarsRead for EnvVars {
    fn lookup(&self, name: &str) -> Option<OsString> {
        #[expect(
            clippy::disallowed_methods,
            reason = "Process environment lookup is centralized here"
        )]
        std::env::var_os(name)
    }
}

#[cfg(any(test, feature = "test-utils"))]
#[derive(Debug, Clone, Copy)]
pub struct EnvVarsMap<'a> {
    values: &'a [(EnvVar<'a>, &'a str)],
}

#[cfg(any(test, feature = "test-utils"))]
impl EnvVarsRead for EnvVarsMap<'_> {
    fn lookup(&self, name: &str) -> Option<OsString> {
        self.values
            .iter()
            .find(|(key, _)| key.name == name)
            .map(|(_, value)| OsString::from(value))
    }
}

impl EnvVars {
    pub const PATH: EnvVar<'static> = EnvVar::new("PATH");
    pub const HOME: EnvVar<'static> = EnvVar::new("HOME");
    pub const CI: EnvVar<'static> = EnvVar::new("CI");
    pub const LC_ALL: EnvVar<'static> = EnvVar::new("LC_ALL");
    pub const XDG_CONFIG_HOME: EnvVar<'static> = EnvVar::new("XDG_CONFIG_HOME");
    pub const LOCALAPPDATA: EnvVar<'static> = EnvVar::new("LOCALAPPDATA");
    pub const MAKEFLAGS: EnvVar<'static> = EnvVar::new("MAKEFLAGS");

    // Git related
    pub const GIT_AUTHOR_DATE: EnvVar<'static> = EnvVar::new("GIT_AUTHOR_DATE");
    pub const GIT_AUTHOR_EMAIL: EnvVar<'static> = EnvVar::new("GIT_AUTHOR_EMAIL");
    pub const GIT_AUTHOR_NAME: EnvVar<'static> = EnvVar::new("GIT_AUTHOR_NAME");
    pub const GIT_COMMITTER_DATE: EnvVar<'static> = EnvVar::new("GIT_COMMITTER_DATE");
    pub const GIT_COMMITTER_EMAIL: EnvVar<'static> = EnvVar::new("GIT_COMMITTER_EMAIL");
    pub const GIT_COMMITTER_NAME: EnvVar<'static> = EnvVar::new("GIT_COMMITTER_NAME");
    pub const GIT_DIR: EnvVar<'static> = EnvVar::new("GIT_DIR");
    pub const GIT_INDEX_FILE: EnvVar<'static> = EnvVar::new("GIT_INDEX_FILE");
    pub const GIT_WORK_TREE: EnvVar<'static> = EnvVar::new("GIT_WORK_TREE");
    pub const GIT_TERMINAL_PROMPT: EnvVar<'static> = EnvVar::new("GIT_TERMINAL_PROMPT");

    pub const SKIP: EnvVar<'static> = EnvVar::new("SKIP");

    // Revision range passed to hooks
    pub const PRE_COMMIT_FROM_REF: EnvVar<'static> = EnvVar::new("PRE_COMMIT_FROM_REF");
    pub const PRE_COMMIT_TO_REF: EnvVar<'static> = EnvVar::new("PRE_COMMIT_TO_REF");

    // PREK specific environment variables, public for users
    pub const PREK_HOOK_STAGE: EnvVar<'static> = EnvVar::new("PREK_HOOK_STAGE");
    pub const PREK_HOME: EnvVar<'static> = EnvVar::new("PREK_HOME");
    pub const PREK_COLOR: EnvVar<'static> = EnvVar::new("PREK_COLOR");
    pub const PREK_SKIP: EnvVar<'static> = EnvVar::new("PREK_SKIP");
    pub const PREK_ALLOW_NO_CONFIG: EnvVar<'static> = EnvVar::new("PREK_ALLOW_NO_CONFIG");
    pub const PREK_NO_CONCURRENCY: EnvVar<'static> = EnvVar::new("PREK_NO_CONCURRENCY");
    pub const PREK_CONCURRENT_HOOKS: EnvVar<'static> = EnvVar::new("PREK_CONCURRENT_HOOKS");
    pub const PREK_CONCURRENT_BATCHES: EnvVar<'static> = EnvVar::new("PREK_CONCURRENT_BATCHES");
    pub const PREK_NO_FAST_PATH: EnvVar<'static> = EnvVar::new("PREK_NO_FAST_PATH");
    pub const PREK_UV_SOURCE: EnvVar<'static> = EnvVar::new("PREK_UV_SOURCE");
    pub const PREK_UV_VERSION: EnvVar<'static> = EnvVar::new("PREK_UV_VERSION");
    pub const PREK_SYSTEM_CERTS: EnvVar<'static> = EnvVar::new("PREK_SYSTEM_CERTS");
    pub const PREK_NATIVE_TLS: EnvVar<'static> = EnvVar::new("PREK_NATIVE_TLS");
    pub const PREK_DOWNLOAD_CHECKSUM_POLICY: EnvVar<'static> =
        EnvVar::new("PREK_DOWNLOAD_CHECKSUM_POLICY");
    pub const SSL_CERT_FILE: EnvVar<'static> = EnvVar::new("SSL_CERT_FILE");
    pub const SSL_CERT_DIR: EnvVar<'static> = EnvVar::new("SSL_CERT_DIR");
    pub const PREK_CONTAINER_RUNTIME: EnvVar<'static> = EnvVar::new("PREK_CONTAINER_RUNTIME");
    pub const PREK_DOCKER_NO_INIT: EnvVar<'static> = EnvVar::new("PREK_DOCKER_NO_INIT");
    pub const PREK_QUIET: EnvVar<'static> = EnvVar::new("PREK_QUIET");

    // PREK internal environment variables
    pub const PREK_INTERNAL__TEST_DIR: EnvVar<'static> = EnvVar::new("PREK_INTERNAL__TEST_DIR");
    pub const PREK_INTERNAL__USER_CONFIG_PATH: EnvVar<'static> =
        EnvVar::new("PREK_INTERNAL__USER_CONFIG_PATH");
    pub const PREK_INTERNAL__SORT_FILENAMES: EnvVar<'static> =
        EnvVar::new("PREK_INTERNAL__SORT_FILENAMES");
    pub const PREK_INTERNAL__SKIP_POST_CHECKOUT: EnvVar<'static> =
        EnvVar::new("PREK_INTERNAL__SKIP_POST_CHECKOUT");
    pub const PREK_INTERNAL__BUN_BINARY_NAME: EnvVar<'static> =
        EnvVar::new("PREK_INTERNAL__BUN_BINARY_NAME");
    pub const PREK_INTERNAL__DENO_BINARY_NAME: EnvVar<'static> =
        EnvVar::new("PREK_INTERNAL__DENO_BINARY_NAME");
    pub const PREK_INTERNAL__DOTNET_BINARY_NAME: EnvVar<'static> =
        EnvVar::new("PREK_INTERNAL_DOTNET_BINARY_NAME");
    pub const PREK_INTERNAL__GO_BINARY_NAME: EnvVar<'static> =
        EnvVar::new("PREK_INTERNAL__GO_BINARY_NAME");
    pub const PREK_INTERNAL__MISE_BINARY_NAME: EnvVar<'static> =
        EnvVar::new("PREK_INTERNAL__MISE_BINARY_NAME");
    pub const PREK_INTERNAL__NODE_BINARY_NAME: EnvVar<'static> =
        EnvVar::new("PREK_INTERNAL__NODE_BINARY_NAME");
    pub const PREK_INTERNAL__RUSTUP_BINARY_NAME: EnvVar<'static> =
        EnvVar::new("PREK_INTERNAL__RUSTUP_BINARY_NAME");
    pub const PREK_INTERNAL__SKIP_CABAL_UPDATE: EnvVar<'static> =
        EnvVar::new("PREK_INTERNAL__SKIP_CABAL_UPDATE");
    pub const PREK_RUNNING_LEGACY: EnvVar<'static> = EnvVar::new("PREK_RUNNING_LEGACY");
    pub const PREK_GENERATE: EnvVar<'static> = EnvVar::new("PREK_GENERATE");

    // Python & uv related
    pub const VIRTUAL_ENV: EnvVar<'static> = EnvVar::new("VIRTUAL_ENV");
    pub const PYTHONHOME: EnvVar<'static> = EnvVar::new("PYTHONHOME");
    pub const UV_PYTHON: EnvVar<'static> = EnvVar::new("UV_PYTHON");
    pub const UV_PYTHON_PREFERENCE: EnvVar<'static> = EnvVar::new("UV_PYTHON_PREFERENCE");
    pub const UV_SYSTEM_PYTHON: EnvVar<'static> = EnvVar::new("UV_SYSTEM_PYTHON");
    pub const UV_CACHE_DIR: EnvVar<'static> = EnvVar::new("UV_CACHE_DIR");
    pub const UV_PYTHON_INSTALL_DIR: EnvVar<'static> = EnvVar::new("UV_PYTHON_INSTALL_DIR");
    pub const UV_MANAGED_PYTHON: EnvVar<'static> = EnvVar::new("UV_MANAGED_PYTHON");
    pub const UV_NO_MANAGED_PYTHON: EnvVar<'static> = EnvVar::new("UV_NO_MANAGED_PYTHON");

    // Node/Npm related
    pub const NODE_PATH: EnvVar<'static> = EnvVar::new("NODE_PATH");

    // Bun related
    pub const BUN_INSTALL: EnvVar<'static> = EnvVar::new("BUN_INSTALL");

    // Deno related
    pub const DENO_DIR: EnvVar<'static> = EnvVar::new("DENO_DIR");
    pub const DENO_NO_UPDATE_CHECK: EnvVar<'static> = EnvVar::new("DENO_NO_UPDATE_CHECK");

    // mise related
    pub const MISE_DATA_DIR: EnvVar<'static> = EnvVar::new("MISE_DATA_DIR");
    pub const MISE_CACHE_DIR: EnvVar<'static> = EnvVar::new("MISE_CACHE_DIR");
    pub const MISE_CONFIG_DIR: EnvVar<'static> = EnvVar::new("MISE_CONFIG_DIR");
    pub const MISE_STATE_DIR: EnvVar<'static> = EnvVar::new("MISE_STATE_DIR");
    pub const MISE_SYSTEM_CONFIG_DIR: EnvVar<'static> = EnvVar::new("MISE_SYSTEM_CONFIG_DIR");
    pub const MISE_SYSTEM_DATA_DIR: EnvVar<'static> = EnvVar::new("MISE_SYSTEM_DATA_DIR");
    pub const MISE_TMP_DIR: EnvVar<'static> = EnvVar::new("MISE_TMP_DIR");
    pub const MISE_CEILING_PATHS: EnvVar<'static> = EnvVar::new("MISE_CEILING_PATHS");
    pub const MISE_NO_CONFIG: EnvVar<'static> = EnvVar::new("MISE_NO_CONFIG");
    pub const MISE_SYSTEM_DEPS: EnvVar<'static> = EnvVar::new("MISE_SYSTEM_DEPS");

    // GitHub API authentication (to avoid rate limits)
    pub const GITHUB_TOKEN: EnvVar<'static> = EnvVar::new("GITHUB_TOKEN");

    // Standalone installer receipt lookup
    pub const AXOUPDATER_CONFIG_PATH: EnvVar<'static> = EnvVar::new("AXOUPDATER_CONFIG_PATH");
    pub const AXOUPDATER_CONFIG_WORKING_DIR: EnvVar<'static> =
        EnvVar::new("AXOUPDATER_CONFIG_WORKING_DIR");

    // Go related
    pub const GOTOOLCHAIN: EnvVar<'static> = EnvVar::new("GOTOOLCHAIN");
    pub const GOROOT: EnvVar<'static> = EnvVar::new("GOROOT");
    pub const GOPATH: EnvVar<'static> = EnvVar::new("GOPATH");
    pub const GOBIN: EnvVar<'static> = EnvVar::new("GOBIN");
    pub const GOFLAGS: EnvVar<'static> = EnvVar::new("GOFLAGS");

    // Lua related
    pub const LUA_PATH: EnvVar<'static> = EnvVar::new("LUA_PATH");
    pub const LUA_CPATH: EnvVar<'static> = EnvVar::new("LUA_CPATH");

    // Perl related
    pub const PERL5LIB: EnvVar<'static> = EnvVar::new("PERL5LIB");
    pub const PERL_MB_OPT: EnvVar<'static> = EnvVar::new("PERL_MB_OPT");
    pub const PERL_MM_OPT: EnvVar<'static> = EnvVar::new("PERL_MM_OPT");

    // R related
    pub const R_HOME: EnvVar<'static> = EnvVar::new("R_HOME");
    pub const R_PROFILE_USER: EnvVar<'static> = EnvVar::new("R_PROFILE_USER");
    pub const RENV_PROJECT: EnvVar<'static> = EnvVar::new("RENV_PROJECT");

    // Conda related
    pub const CONDA_PREFIX: EnvVar<'static> = EnvVar::new("CONDA_PREFIX");
    pub const PREK_CONDA_INSTALLER: EnvVar<'static> = EnvVar::new("PREK_CONDA_INSTALLER");
    pub const PRE_COMMIT_USE_MAMBA: EnvVar<'static> = EnvVar::new("PRE_COMMIT_USE_MAMBA");
    pub const PRE_COMMIT_USE_MICROMAMBA: EnvVar<'static> = EnvVar::new("PRE_COMMIT_USE_MICROMAMBA");

    // Dart related
    pub const PUB_CACHE: EnvVar<'static> = EnvVar::new("PUB_CACHE");

    // Coursier related
    pub const COURSIER_CACHE: EnvVar<'static> = EnvVar::new("COURSIER_CACHE");

    // Ruby related
    pub const PREK_RUBY_MIRROR: EnvVar<'static> = EnvVar::new("PREK_RUBY_MIRROR");
    pub const GEM_HOME: EnvVar<'static> = EnvVar::new("GEM_HOME");
    pub const GEM_PATH: EnvVar<'static> = EnvVar::new("GEM_PATH");
    pub const BUNDLE_IGNORE_CONFIG: EnvVar<'static> = EnvVar::new("BUNDLE_IGNORE_CONFIG");
    pub const BUNDLE_GEMFILE: EnvVar<'static> = EnvVar::new("BUNDLE_GEMFILE");

    // Rust related
    pub const RUSTC: EnvVar<'static> = EnvVar::new("RUSTC");
    pub const PREK_RUST_PROFILE: EnvVar<'static> = EnvVar::new("PREK_RUST_PROFILE");
    pub const PREK_USE_CARGO_BINSTALL: EnvVar<'static> = EnvVar::new("PREK_USE_CARGO_BINSTALL");
    pub const RUSTUP_TOOLCHAIN: EnvVar<'static> = EnvVar::new("RUSTUP_TOOLCHAIN");
    pub const RUSTUP_AUTO_INSTALL: EnvVar<'static> = EnvVar::new("RUSTUP_AUTO_INSTALL");
    pub const CARGO_HOME: EnvVar<'static> = EnvVar::new("CARGO_HOME");
    pub const RUSTUP_HOME: EnvVar<'static> = EnvVar::new("RUSTUP_HOME");

    // .NET related
    pub const DOTNET_ROOT: EnvVar<'static> = EnvVar::new("DOTNET_ROOT");
}

#[cfg(any(test, feature = "test-utils"))]
impl EnvVars {
    pub const fn from_map<'a>(values: &'a [(EnvVar<'a>, &'a str)]) -> EnvVarsMap<'a> {
        EnvVarsMap { values }
    }
}

impl EnvVars {
    // Pre-commit environment variables that we support for compatibility
    const PRE_COMMIT_ALLOW_NO_CONFIG: EnvVar<'static> = EnvVar::new("PRE_COMMIT_ALLOW_NO_CONFIG");
    const PRE_COMMIT_NO_CONCURRENCY: EnvVar<'static> = EnvVar::new("PRE_COMMIT_NO_CONCURRENCY");
    const PRE_COMMIT_ALIASES: [(EnvVar<'static>, EnvVar<'static>); 2] = [
        (Self::PREK_ALLOW_NO_CONFIG, Self::PRE_COMMIT_ALLOW_NO_CONFIG),
        (Self::PREK_NO_CONCURRENCY, Self::PRE_COMMIT_NO_CONCURRENCY),
    ];
}

impl EnvVars {
    /// Return whether the current process is running under CI.
    pub fn is_under_ci() -> bool {
        Self::CI.is_set()
    }
}

/// Parse a boolean from a string.
///
/// Adapted from Clap's `BoolishValueParser` which is dual licensed under the MIT and Apache-2.0.
/// See `clap_builder/src/util/str_to_bool.rs`
fn parse_boolish(val: &str) -> Option<bool> {
    // True values are `y`, `yes`, `t`, `true`, `on`, and `1`.
    const TRUE_LITERALS: [&str; 6] = ["y", "yes", "t", "true", "on", "1"];

    // False values are `n`, `no`, `f`, `false`, `off`, and `0`.
    const FALSE_LITERALS: [&str; 6] = ["n", "no", "f", "false", "off", "0"];

    let val = val.to_lowercase();
    let pat = val.as_str();
    if TRUE_LITERALS.contains(&pat) {
        Some(true)
    } else if FALSE_LITERALS.contains(&pat) {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use super::{EnvParseError, EnvVars, parse_boolish};

    #[test]
    fn test_parse_boolish() {
        let true_values = ["y", "yes", "t", "true", "on", "1"];
        let false_values = ["n", "no", "f", "false", "off", "0"];
        for val in true_values {
            assert_eq!(parse_boolish(val), Some(true),);
            assert_eq!(parse_boolish(&val.to_uppercase()), Some(true),);
        }
        for val in false_values {
            assert_eq!(parse_boolish(val), Some(false),);
            assert_eq!(parse_boolish(&val.to_uppercase()), Some(false),);
        }
        assert_eq!(parse_boolish("maybe"), None);
        assert_eq!(parse_boolish(""), None);
        assert_eq!(parse_boolish("123"), None);
    }

    /// Presence, parsing, and compatibility lookups all use the selected environment.
    #[test]
    fn test_env_vars_read_helpers() {
        let env = EnvVars::from_map(&[(EnvVars::PREK_COLOR, "never")]);
        let color = EnvVars::PREK_COLOR.in_env(&env);
        assert_eq!(color.str().as_deref(), Ok("never"));
        assert!(color.is_set());

        let env = EnvVars::from_map(&[]);
        let color = EnvVars::PREK_COLOR.in_env(&env);
        assert_matches!(color.str(), Err(std::env::VarError::NotPresent));
        assert!(!color.is_set());

        let env = EnvVars::from_map(&[(EnvVars::PRE_COMMIT_NO_CONCURRENCY, "1")]);
        let no_concurrency = EnvVars::PREK_NO_CONCURRENCY.in_env(&env);
        assert_eq!(no_concurrency.str().as_deref(), Ok("1"));

        let env = EnvVars::from_map(&[
            (EnvVars::PREK_NO_CONCURRENCY, "prek"),
            (EnvVars::PRE_COMMIT_NO_CONCURRENCY, "pre-commit"),
        ]);
        let no_concurrency = EnvVars::PREK_NO_CONCURRENCY.in_env(&env);
        assert_eq!(no_concurrency.str().as_deref(), Ok("prek"));

        let env = EnvVars::from_map(&[
            (EnvVars::PREK_DOCKER_NO_INIT, "yes"),
            (EnvVars::PREK_SYSTEM_CERTS, "0"),
            (EnvVars::PREK_ALLOW_NO_CONFIG, "maybe"),
        ]);
        assert_eq!(
            EnvVars::PREK_DOCKER_NO_INIT.in_env(&env).bool(),
            Ok(Some(true))
        );
        assert_eq!(
            EnvVars::PREK_SYSTEM_CERTS.in_env(&env).bool(),
            Ok(Some(false))
        );
        assert_eq!(
            EnvVars::PREK_ALLOW_NO_CONFIG.in_env(&env).bool(),
            Err("maybe".to_string())
        );
    }

    /// Missing values are optional, while present values follow the requested type's parser.
    #[test]
    fn parse_optional_values() {
        use std::num::{IntErrorKind, NonZeroUsize};

        let key = EnvVars::PREK_CONCURRENT_HOOKS;
        let values = [(key, "0")];
        let env = EnvVars::from_map(&values);
        let key = key.in_env(&env);
        assert_matches!(
            EnvVars::PREK_CONCURRENT_BATCHES
                .in_env(&env)
                .parse::<usize>(),
            Ok(None)
        );
        assert_matches!(key.parse::<usize>(), Ok(Some(0)));
        assert_matches!(
            key.parse::<NonZeroUsize>(),
            Err(EnvParseError::Invalid { value, source })
                if value == "0" && *source.kind() == IntErrorKind::Zero
        );
    }

    /// Each parse reads the current value, preserving the original bytes of a non-Unicode update.
    #[cfg(unix)]
    #[test]
    fn bound_variable_rereads_the_os_value() {
        use std::cell::Cell;
        use std::ffi::{OsStr, OsString};
        use std::os::unix::ffi::OsStrExt;

        use super::EnvVarsRead;

        struct Value(Cell<&'static OsStr>);

        impl EnvVarsRead for Value {
            fn lookup(&self, _: &str) -> Option<OsString> {
                Some(self.0.get().to_owned())
            }
        }

        let env = Value(Cell::new(OsStr::new("4")));
        let hooks = EnvVars::PREK_CONCURRENT_HOOKS.in_env(&env);
        assert_matches!(hooks.parse::<usize>(), Ok(Some(4)));

        env.0.set(OsStr::from_bytes(b"\xff"));
        assert_matches!(
            hooks.parse::<usize>(),
            Err(EnvParseError::NotUnicode(value)) if value.as_bytes() == b"\xff"
        );
    }
}
