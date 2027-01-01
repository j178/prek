use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

use anyhow::{Context, Result};
use prek_consts::env_vars::EnvVars;
use tracing::debug;

use crate::cli::reporter::HookInstallReporter;
use crate::cli::run::HookRunReporter;
use crate::concurrency::run_by_batch;
use crate::git::GitCommandExt;
use crate::hook::{Hook, InstallInfo, InstalledHook};
use crate::hooks::HookOutput;
use crate::languages::LanguageBackend;
use crate::process::Cmd;
use crate::store::{CacheBucket, Store};

#[derive(Debug, Copy, Clone)]
pub(crate) struct Julia;

fn depot_path(store: &Store) -> Result<OsString> {
    let mut depot = store.cache_path(CacheBucket::Julia).into_os_string();
    let separator = if cfg!(windows) { ";" } else { ":" };
    // Julia splits on every separator, even inside the quotes join_paths adds on Windows.
    if depot.to_string_lossy().contains(separator) {
        anyhow::bail!(
            "Julia depot path `{}` cannot contain `{separator}`",
            depot.display()
        );
    }

    // The trailing empty entry keeps Julia's bundled precompiled libraries available.
    depot.push(separator);
    Ok(depot)
}

#[async_trait::async_trait(?Send)]
impl LanguageBackend for Julia {
    async fn install(
        &self,
        store: &Store,
        hook: Arc<Hook>,
        install_cwd: &Path,
        reporter: &HookInstallReporter,
    ) -> Result<InstalledHook> {
        let progress = reporter.on_install_start(&hook);

        let mut info = InstallInfo::new(&hook, &store.hooks_dir())?;

        debug!(%hook, target = %info.env_path.display(), "Installing Julia environment");

        let find_src = |names: &[&str]| {
            names
                .iter()
                .map(|n| install_cwd.join(n))
                .find(|p| p.exists())
        };

        let project = find_src(&["JuliaProject.toml", "Project.toml"]);
        let manifest = find_src(&["JuliaManifest.toml", "Manifest.toml"]);
        let project_dest = info.env_path.join("Project.toml");
        if let Some(src) = &project {
            fs_err::tokio::copy(src, project_dest).await?;
        } else {
            // Even a standalone script needs its own active project.
            fs_err::tokio::File::create(project_dest).await?;
        }
        if let Some(src) = &manifest {
            fs_err::tokio::copy(src, info.env_path.join("Manifest.toml")).await?;
        }

        let mut cmd = Cmd::new("julia");
        cmd.current_dir(install_cwd)
            .sanitize_git_repo_env()
            .env(EnvVars::JULIA_DEPOT_PATH, depot_path(store)?)
            .arg("--startup-file=no");

        if project.is_none() && manifest.is_none() && hook.additional_dependencies.is_empty() {
            // Pkg.instantiate() downloads the registry even for an empty project in a new depot.
            cmd.arg("--version");
        } else {
            let julia_code = indoc::indoc! {r#"
                using Pkg
                if isempty(ARGS)
                    Pkg.instantiate()
                else
                    # Pkg.add precompiles the final set of dependencies.
                    withenv("JULIA_PKG_PRECOMPILE_AUTO" => "0") do
                        Pkg.instantiate()
                    end
                    Pkg.REPLMode.pkgstr("add " * join(ARGS, " "))
                end
            "#};
            cmd.arg(format!("--project={}", info.env_path.display()))
                .arg("-e")
                .arg(julia_code)
                .arg("--")
                .args(&hook.additional_dependencies);
        }

        cmd.check(true)
            .output()
            .await
            .context("Failed to instantiate Julia environment")?;

        info.persist_env_path();

        reporter.on_install_complete(progress);

        Ok(InstalledHook::Installed {
            hook,
            info: Arc::new(info),
        })
    }

    async fn check_health(&self, _store: &Store, _info: &InstallInfo) -> Result<()> {
        Cmd::new("julia")
            .arg("--version")
            .check(true)
            .output()
            .await
            .context("Julia is not available")?;
        Ok(())
    }

    async fn run(
        &self,
        store: &Store,
        hook: &InstalledHook,
        filenames: &[&Path],
        reporter: &HookRunReporter,
    ) -> Result<HookOutput> {
        let progress = reporter.on_run_start(hook, filenames.len());

        let env_dir = hook.env_path().context("Missing Julia hook environment")?;
        let depot_path = depot_path(store)?;

        let mut entry = hook.entry.argv()?.to_vec();
        if let Some(repo_path) = hook.repo_path() {
            let jl_path = repo_path.join(&entry[0]);
            if jl_path.exists() {
                entry[0] = jl_path.into_os_string();
            }
        }

        let run = async |batch: &[&Path]| {
            let output = Cmd::new("julia")
                .current_dir(hook.work_dir())
                .preserve_current_worktree(hook.work_dir())
                .arg("--startup-file=no")
                .arg(format!("--project={}", env_dir.display()))
                .args(&entry)
                .envs(&hook.env)
                .env(EnvVars::JULIA_DEPOT_PATH, &depot_path)
                .args(&hook.args)
                .file_args(batch)
                .check(false)
                .stdin(Stdio::null())
                .pty_output_with_sink(reporter.output_sink(progress))
                .await?;

            reporter.on_run_progress(progress, batch.len() as u64);

            anyhow::Ok(output)
        };

        let output = run_by_batch(hook, filenames, &entry, run).await?;

        reporter.on_run_complete(progress);

        Ok(output)
    }
}
