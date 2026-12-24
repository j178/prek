use std::env::consts::EXE_EXTENSION;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use anyhow::{Context, Result};
use itertools::Itertools;
use prek_consts::env_vars::EnvVars;
use prek_consts::prepend_paths;
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::cli::reporter::HookInstallReporter;
use crate::config::Language;
use crate::git::GitCommandExt;
use crate::hook::InstalledHook;
use crate::hook::{Hook, InstallInfo};
use crate::languages::interpreter::{InterpreterCache, Probe};
use crate::languages::python::PythonRequest;
use crate::languages::python::retry::retry_request;
use crate::languages::python::uv::Uv;
use crate::languages::version::{LanguageRequest, ToolchainSource};
use crate::languages::{ExecutionEnvironment, LanguageBackend};
use crate::process;
use crate::process::Cmd;
use crate::store::{Store, ToolBucket};

#[derive(Debug, Copy, Clone)]
pub(crate) struct Python;

#[derive(Serialize, Deserialize)]
pub(crate) struct PythonInfo {
    pub(crate) version: semver::Version,
    pub(crate) python_exec: PathBuf,
}

impl PythonInfo {
    fn parse(output: &[u8]) -> Result<Probe<Self>> {
        let output = std::str::from_utf8(output)?;
        // Both paths may contain newlines or trailing whitespace.
        let (version, base_exec_prefix, exec_path) = output
            .split('\0')
            .collect_tuple()
            .context("Expected Python version, base prefix and executable")?;
        Ok(Probe {
            exec_path: PathBuf::from(exec_path),
            info: Self {
                version: version.parse()?,
                python_exec: python_exec(Path::new(base_exec_prefix)),
            },
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum PythonInfoError {
    #[error("Failed to parse Python info: {0}")]
    Parse(String),
    #[error("Failed to query Python info: {0}")]
    Query(String),
}

async fn query_python_info(python: &Path) -> Result<Probe<PythonInfo>, PythonInfoError> {
    static QUERY_PYTHON_INFO: &str = indoc::indoc! {r#"
    import sys
    version = ".".join(map(str, sys.version_info[:3]))
    info = "\0".join((version, sys.base_exec_prefix, sys.executable))
    sys.stdout.buffer.write(info.encode("utf-8"))
    "#};

    let stdout = Cmd::new(python)
        .arg("-I")
        .arg("-S")
        .arg("-c")
        .arg(QUERY_PYTHON_INFO)
        .check(true)
        .output()
        .await
        .map_err(|err| PythonInfoError::Query(err.to_string()))?
        .stdout;

    PythonInfo::parse(&stdout).map_err(|err| PythonInfoError::Parse(err.to_string()))
}

pub(crate) async fn query_python_info_cached(
    store: &Store,
    python: &Path,
) -> Result<Arc<PythonInfo>, PythonInfoError> {
    static CACHE: LazyLock<InterpreterCache<PythonInfo>> =
        LazyLock::new(|| InterpreterCache::new(Language::Python));
    CACHE.query(store, python, query_python_info).await
}

#[async_trait::async_trait(?Send)]
impl LanguageBackend for Python {
    async fn install(
        &self,
        store: &Store,
        hook: Arc<Hook>,
        install_cwd: &Path,
        reporter: &HookInstallReporter,
    ) -> Result<InstalledHook> {
        let progress = reporter.on_install_start(&hook);

        let uv_dir = store.tools_path(ToolBucket::Uv);
        let uv = Uv::find_or_install(store, &uv_dir)
            .await
            .context("Failed to install uv")?;

        let request = &hook.language_request;
        let mut info = Self::create_environment(&uv, store, &hook, request).await?;
        if let Some(mut pip) = Self::pip_install_command(&uv, store, &info, hook.repo_path())
            && let Err(error) = pip.current_dir(install_cwd).output().await
        {
            let Some(retry) = retry_request(&error, request, &info.language_version) else {
                return Err(error.into());
            };

            debug!(%hook, python = %info.language_version, "Retrying with a newer Python");
            info = Self::create_environment(&uv, store, &hook, &retry)
                .await
                .map_err(|err| {
                    // The resolver explains which dependency needs a newer Python.
                    debug!(%hook, "No compatible Python environment available: {err:#}");
                    error
                })?;
            pip.env(EnvVars::VIRTUAL_ENV, &info.env_path)
                .output()
                .await?;
        }

        info.persist_env_path();

        reporter.on_install_complete(progress);

        Ok(InstalledHook::Installed {
            hook,
            info: Arc::new(info),
        })
    }

    async fn check_health(&self, store: &Store, info: &InstallInfo) -> Result<()> {
        let python = python_exec(&info.env_path);
        let python_info = query_python_info_cached(store, &python)
            .await
            .context("Failed to query Python info")?;

        if python_info.version != info.language_version {
            anyhow::bail!(
                "Python version mismatch: expected {}, found {}",
                info.language_version,
                python_info.version
            );
        }

        Ok(())
    }

    fn execution_environment(
        &self,
        _store: &Store,
        hook: &InstalledHook,
    ) -> Result<ExecutionEnvironment> {
        let env_dir = hook.env_path().expect("Python must have env path");
        let new_path = prepend_paths(&[&bin_dir(env_dir)]).context("Failed to join PATH")?;

        let mut environment = ExecutionEnvironment::new();
        environment
            .set_path(&new_path)
            .env(EnvVars::VIRTUAL_ENV, env_dir)
            .env_remove(EnvVars::PYTHONHOME);
        Ok(environment)
    }
}

fn to_uv_python_request(request: &LanguageRequest) -> Option<String> {
    let request: &PythonRequest = request.version();
    match request {
        PythonRequest::Any => None,
        PythonRequest::Major(major) => Some(format!("{major}")),
        PythonRequest::MajorMinor(major, minor) => Some(format!("{major}.{minor}")),
        PythonRequest::MajorMinorPatch(major, minor, patch) => {
            Some(format!("{major}.{minor}.{patch}"))
        }
        PythonRequest::Range(_, raw) => Some(raw.clone()),
    }
}

#[derive(Debug, Clone, Copy)]
enum VenvAttempt {
    PrekManaged,
    External,
    Download,
}

impl Python {
    async fn create_environment(
        uv: &Uv,
        store: &Store,
        hook: &Hook,
        request: &LanguageRequest,
    ) -> Result<InstallInfo> {
        let mut info = InstallInfo::new(hook, &store.hooks_dir())?;
        debug!(%hook, target = %info.env_path.display(), "Installing environment");
        Self::create_venv(uv, store, &info, request)
            .await
            .context("Failed to create Python virtual environment")?;

        let python = query_python_info_cached(store, &python_exec(&info.env_path))
            .await
            .context("Failed to query Python info")?;
        info.with_language_version(python.version.clone())
            .with_toolchain(python.python_exec.clone());
        Ok(info)
    }

    fn remove_uv_python_override_envs(cmd: &mut Cmd) -> &mut Cmd {
        cmd.env_remove(EnvVars::UV_PYTHON)
            .env_remove(EnvVars::UV_SYSTEM_PYTHON)
    }

    fn pip_install_command(
        uv: &Uv,
        store: &Store,
        info: &InstallInfo,
        repo: Option<&Path>,
    ) -> Option<Cmd> {
        if repo.is_none() && info.dependencies.is_empty() {
            return None;
        }

        let mut cmd = uv.cmd(store);
        cmd.arg("pip")
            .arg("install")
            // Explicitly set project to root to avoid uv searching for project-level configs.
            // `--project` has no other effect on `uv pip` subcommands.
            .args(["--project", "/"])
            .env(EnvVars::VIRTUAL_ENV, &info.env_path);
        if let Some(path) = repo {
            cmd.arg("--directory").arg(path).arg(".");
        }
        cmd.args(&info.dependencies);

        Self::remove_uv_python_override_envs(&mut cmd)
            // Remove GIT environment variables that may leak from git hooks (e.g., in worktrees).
            // These can break packages using setuptools_scm for file discovery.
            .sanitize_git_repo_env()
            .check(true);
        Some(cmd)
    }

    async fn create_venv(
        uv: &Uv,
        store: &Store,
        info: &InstallInfo,
        python_request: &LanguageRequest,
    ) -> Result<()> {
        let policy = python_request.toolchain_policy();
        let mut last_error = None;

        for &source in policy.search_order() {
            let attempt = match source {
                ToolchainSource::Managed => VenvAttempt::PrekManaged,
                ToolchainSource::System => VenvAttempt::External,
            };
            match Self::try_create_venv(uv, store, info, python_request, attempt).await {
                Ok(()) => return Ok(()),
                Err(error @ process::Error::Status { .. }) => {
                    last_error = Some((source, error));
                }
                Err(error) => {
                    debug!(
                        "Failed to create venv `{}`: {error}",
                        info.env_path.display()
                    );
                    return Err(error.into());
                }
            }
        }

        if let Some((ToolchainSource::System, error)) = last_error
            && !Self::can_retry_with_downloads(&error)
        {
            return Err(error.into());
        }

        if policy.allows_download() {
            debug!(
                "Downloading Python into prek's managed store: `{}`",
                info.env_path.display()
            );
            Self::try_create_venv(uv, store, info, python_request, VenvAttempt::Download).await?;
            return Ok(());
        }

        anyhow::bail!("No suitable Python version found for toolchain policy: {policy}")
    }

    async fn try_create_venv(
        uv: &Uv,
        store: &Store,
        info: &InstallInfo,
        python_request: &LanguageRequest,
        attempt: VenvAttempt,
    ) -> std::result::Result<(), process::Error> {
        Self::create_venv_command(uv, store, info, python_request, attempt)
            .check(true)
            .output()
            .await?;
        debug!(
            ?attempt,
            "Created Python virtual environment: `{}`",
            info.env_path.display()
        );
        Ok(())
    }

    fn create_venv_command(
        uv: &Uv,
        store: &Store,
        info: &InstallInfo,
        python_request: &LanguageRequest,
        attempt: VenvAttempt,
    ) -> Cmd {
        let mut cmd = uv.cmd(store);
        cmd.arg("venv").arg(&info.env_path);
        Self::remove_uv_python_override_envs(&mut cmd);

        let python = to_uv_python_request(python_request);
        let mut hidden_args = Vec::from([
            // Avoid discovering a project or workspace.
            "--no-project",
            // Explicitly set project to root to avoid uv searching for project-level configs.
            "--project",
            "/",
        ]);

        match attempt {
            VenvAttempt::PrekManaged | VenvAttempt::Download => {
                // uv maps these variables to `--managed-python` and `--no-managed-python`,
                // which conflict with `--python-preference`.
                cmd.env_remove(EnvVars::UV_MANAGED_PYTHON)
                    .env_remove(EnvVars::UV_NO_MANAGED_PYTHON)
                    .env(
                        EnvVars::UV_PYTHON_INSTALL_DIR,
                        store.tools_path(ToolBucket::Python),
                    );
                hidden_args.extend(["--python-preference", "only-managed"]);
            }
            VenvAttempt::External => {}
        }

        hidden_args.push(match attempt {
            VenvAttempt::Download => "--allow-python-downloads",
            VenvAttempt::PrekManaged | VenvAttempt::External => "--no-python-downloads",
        });

        if let Some(python) = &python {
            hidden_args.extend(["--python", python.as_str()]);
        }
        cmd.hidden_args(hidden_args);

        cmd
    }

    fn can_retry_with_downloads(error: &process::Error) -> bool {
        let process::Error::Status {
            error:
                process::StatusError {
                    output: Some(output),
                    ..
                },
            ..
        } = error
        else {
            return false;
        };

        let stderr = String::from_utf8_lossy(&output.stderr);
        stderr.contains("A managed Python download is available")
    }
}

fn bin_dir(venv: &Path) -> PathBuf {
    if cfg!(windows) {
        venv.join("Scripts")
    } else {
        venv.join("bin")
    }
}

pub(crate) fn python_exec(venv: &Path) -> PathBuf {
    bin_dir(venv).join("python").with_extension(EXE_EXTENSION)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    use super::{Python, PythonInfo, VenvAttempt, python_exec};
    use crate::config::Language;
    use crate::hook::InstallInfo;
    use crate::languages::python::uv::Uv;
    use crate::languages::version::LanguageRequest;
    use crate::store::{Store, ToolBucket};
    use prek_consts::env_vars::EnvVars;

    /// A prefix or executable containing whitespace must survive the probe unchanged.
    #[test]
    fn python_info_preserves_prefix() -> anyhow::Result<()> {
        for prefix in ["/tmp/Python 安装", "/tmp/Python\n ", r"C:\Users\Jo\Python"] {
            let output = format!("3.14.0\0{prefix}\0{prefix}/python");
            let probe = PythonInfo::parse(output.as_bytes())?;

            assert_eq!(probe.info.version, semver::Version::new(3, 14, 0));
            assert_eq!(probe.info.python_exec, python_exec(Path::new(prefix)));
            assert_eq!(probe.exec_path, PathBuf::from(format!("{prefix}/python")));
        }
        Ok(())
    }

    /// Incomplete output, invalid versions and invalid UTF-8 must all fail the probe.
    #[test]
    fn python_info_rejects_malformed_output() {
        for output in [
            b"3.14.0".as_slice(),
            b"3.14.0\0/tmp/python",
            b"invalid\0/tmp/python\0/tmp/python/bin/python",
            b"3.14.0\0\xff\0/tmp/python",
        ] {
            assert!(PythonInfo::parse(output).is_err());
        }
    }

    fn setup_test_install() -> (tempfile::TempDir, Uv, Store, InstallInfo) {
        let temp = tempfile::tempdir().expect("create tempdir");
        let hooks_dir = temp.path().join("hooks");
        fs_err::create_dir_all(&hooks_dir).expect("create hooks dir");

        let info = InstallInfo::create(Language::Python, None, Vec::new(), &hooks_dir)
            .expect("create install info");
        let store = Store::init_at(temp.path().join("store")).expect("create store");
        let uv = Uv::new(PathBuf::from("uv"));

        (temp, uv, store, info)
    }

    fn env_map(cmd: &crate::process::Cmd) -> HashMap<String, Option<String>> {
        cmd.inner
            .as_std()
            .get_envs()
            .map(|(key, val)| {
                (
                    key.to_string_lossy().into_owned(),
                    val.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect()
    }

    fn assert_venv_attempt(
        attempt: VenvAttempt,
        expected_args: &[&str],
        uses_prek_managed_store: bool,
    ) {
        let (_temp, uv, store, info) = setup_test_install();
        let request = LanguageRequest::parse(Language::Python, "").unwrap();
        let cmd = Python::create_venv_command(&uv, &store, &info, &request, attempt);
        let args = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        assert_eq!(&args[2..], expected_args);
        assert_eq!(
            env_map(&cmd)
                .get(EnvVars::UV_PYTHON_INSTALL_DIR.name())
                .cloned()
                .flatten(),
            uses_prek_managed_store.then(|| {
                store
                    .tools_path(ToolBucket::Python)
                    .to_string_lossy()
                    .into_owned()
            })
        );
    }

    #[test]
    fn create_venv_command_removes_uv_system_python_override() {
        let (_temp, uv, store, info) = setup_test_install();
        let request = LanguageRequest::parse(Language::Python, "").unwrap();
        let cmd = Python::create_venv_command(&uv, &store, &info, &request, VenvAttempt::External);
        let envs = env_map(&cmd);

        assert_eq!(envs.get(EnvVars::UV_SYSTEM_PYTHON.name()), Some(&None));
        assert_eq!(envs.get(EnvVars::UV_PYTHON.name()), Some(&None));
    }

    #[test]
    fn prek_managed_attempt_uses_only_prek_managed_python() {
        assert_venv_attempt(
            VenvAttempt::PrekManaged,
            &[
                "--no-project",
                "--project",
                "/",
                "--python-preference",
                "only-managed",
                "--no-python-downloads",
            ],
            true,
        );
    }

    #[test]
    fn external_attempt_does_not_override_uv_python_preference() {
        assert_venv_attempt(
            VenvAttempt::External,
            &["--no-project", "--project", "/", "--no-python-downloads"],
            false,
        );
    }

    #[test]
    fn download_attempt_installs_only_into_prek_managed_store() {
        assert_venv_attempt(
            VenvAttempt::Download,
            &[
                "--no-project",
                "--project",
                "/",
                "--python-preference",
                "only-managed",
                "--allow-python-downloads",
            ],
            true,
        );
    }

    #[test]
    fn pip_install_command_removes_uv_system_python_override() {
        let (temp, uv, store, info) = setup_test_install();
        let cmd = Python::pip_install_command(&uv, &store, &info, Some(temp.path()))
            .expect("a hook repository requires installation");
        let envs = env_map(&cmd);

        assert_eq!(envs.get(EnvVars::UV_SYSTEM_PYTHON.name()), Some(&None));
        assert_eq!(envs.get(EnvVars::UV_PYTHON.name()), Some(&None));
    }
}
