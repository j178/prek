use std::path::Path;
use std::sync::{Arc, LazyLock};

use anyhow::{Context, Result};
use asyncband::once::OnceCell;
use prek_consts::env_vars::EnvVars;
use prek_consts::prepend_paths;
use tracing::debug;

use crate::cli::reporter::HookInstallReporter;
use crate::git::GitCommandExt;
use crate::hook::{Hook, InstallInfo, InstalledHook};
use crate::languages::{ExecutionEnvironment, LanguageBackend};
use crate::process::Cmd;
use crate::store::Store;

static CABAL_UPDATE_ONCE: OnceCell<()> = OnceCell::new();
static SKIP_CABAL_UPDATE: LazyLock<bool> =
    LazyLock::new(|| EnvVars::PREK_INTERNAL__SKIP_CABAL_UPDATE.str().is_ok());

#[derive(Debug, Copy, Clone)]
pub(crate) struct Haskell;

#[async_trait::async_trait(?Send)]
impl LanguageBackend for Haskell {
    async fn install(
        &self,
        store: &Store,
        hook: Arc<Hook>,
        install_cwd: &Path,
        reporter: &HookInstallReporter,
    ) -> Result<InstalledHook> {
        let progress = reporter.on_install_start(&hook);

        let mut info = InstallInfo::new(&hook, &store.hooks_dir())?;

        debug!(%hook, target = %info.env_path.display(), "Installing Haskell environment");

        let bin_dir = info.env_path.join("bin");
        fs_err::tokio::create_dir_all(&bin_dir).await?;

        // A bare package name can match both the main library and an executable of the same name.
        // `pkg:<package>:exes` selects all executables in that package.
        let project_targets = fs_err::read_dir(install_cwd)?
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if path.is_file()
                    && path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("cabal"))
                {
                    path.file_stem()
                        .map(|name| format!("pkg:{}:exes", name.to_string_lossy()))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();

        if project_targets.is_empty() && hook.additional_dependencies.is_empty() {
            if hook.repo_path().is_none() {
                anyhow::bail!("Local Haskell hooks require `additional_dependencies`");
            }
            anyhow::bail!("Expected .cabal files or additional_dependencies");
        }

        // Run `cabal update` unless explicitly skipped via PREK_INTERNAL__SKIP_CABAL_UPDATE (e.g., in CI)
        if !*SKIP_CABAL_UPDATE {
            // `cabal update` is slow, so only run it once per process.
            CABAL_UPDATE_ONCE
                .get_or_try_init(async || {
                    Cmd::new("cabal")
                        .current_dir(install_cwd)
                        .arg("update")
                        .check(true)
                        .output()
                        .await
                        .context("Failed to run `cabal update`")
                        .map(|_| ())
                })
                .await?;
        }

        if !project_targets.is_empty() {
            cabal_install(install_cwd, &bin_dir, &project_targets)
                .await
                .context("Failed to install Haskell hook project")?;
        }

        if !hook.additional_dependencies.is_empty() {
            cabal_install(install_cwd, &bin_dir, &hook.additional_dependencies)
                .await
                .context("Failed to install Haskell additional dependencies")?;
        }

        info.persist_env_path();

        reporter.on_install_complete(progress);

        Ok(InstalledHook::Installed {
            hook,
            info: Arc::new(info),
        })
    }

    async fn check_health(&self, _store: &Store, _info: &InstallInfo) -> Result<()> {
        Ok(())
    }

    fn execution_environment(
        &self,
        _store: &Store,
        hook: &InstalledHook,
    ) -> Result<ExecutionEnvironment> {
        let env_dir = hook.env_path().expect("Haskell must have env path");
        let new_path = prepend_paths(&[&env_dir.join("bin")]).context("Failed to join PATH")?;

        let mut environment = ExecutionEnvironment::new();
        environment.set_path(&new_path);
        Ok(environment)
    }
}

async fn cabal_install(install_cwd: &Path, bin_dir: &Path, targets: &[String]) -> Result<()> {
    Cmd::new("cabal")
        .current_dir(install_cwd)
        .arg("v2-install")
        // Cabal's default symlinks can point into a store on a different machine.
        .arg("--install-method=copy")
        .arg("--installdir")
        .arg(bin_dir)
        .args(targets)
        .sanitize_git_repo_env()
        .check(true)
        .output()
        .await?;
    Ok(())
}
