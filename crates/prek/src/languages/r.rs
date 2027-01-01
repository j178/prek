use std::env::consts::EXE_EXTENSION;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::str;
use std::sync::Arc;

use anyhow::{Context, Result};
use prek_consts::env_vars::{EnvVar, EnvVars};
use tracing::debug;

use crate::cli::reporter::HookInstallReporter;
use crate::hook::{Hook, InstallInfo, InstalledHook};
use crate::hook_entry::PreparedHookEntry;
use crate::languages::{ExecutionEnvironment, LanguageBackend};
use crate::process::Cmd;
use crate::store::Store;

#[derive(Debug, Copy, Clone)]
pub(crate) struct R;

// RStudio can export the caller's renv project settings. Even --vanilla
// inherits them, which can redirect a hook to the caller's library or lockfile.
const RENV_PROJECT_VARS: &[EnvVar<'static>] = &[
    EnvVars::RENV_PROJECT,
    EnvVars::RENV_PROFILE,
    EnvVars::RENV_PATHS_RENV,
    EnvVars::RENV_PATHS_LIBRARY,
    EnvVars::RENV_PATHS_LIBRARY_ROOT,
    EnvVars::RENV_PATHS_LOCKFILE,
];

#[async_trait::async_trait(?Send)]
impl LanguageBackend for R {
    async fn install(
        &self,
        store: &Store,
        hook: Arc<Hook>,
        install_cwd: &Path,
        reporter: &HookInstallReporter,
    ) -> Result<InstalledHook> {
        let progress = reporter.on_install_start(&hook);

        let mut info = InstallInfo::new(&hook, &store.hooks_dir())?;

        debug!(%hook, target = %info.env_path.display(), "Installing R environment");

        let rscript = rscript_executable();
        let r_version = query_r_version(&rscript)
            .await
            .context("Failed to query R version")?;
        fs_err::tokio::create_dir_all(&info.env_path).await?;
        let activate = info.env_path.join("activate.R");

        if let Some(repo_path) = hook.repo_path() {
            fs_err::tokio::copy(repo_path.join("renv.lock"), info.env_path.join("renv.lock"))
                .await?;
            copy_dir_all(repo_path.join("renv"), info.env_path.join("renv")).await?;

            // Remote R hooks carry a renv project. Let renv/activate.R bootstrap
            // renv and choose the project library instead of overriding .libPaths.
            run_r_code(
                &rscript,
                &renv_project_install_code(repo_path),
                &hook.additional_dependencies,
                &info.env_path,
            )
            .await
            .context("Failed to install R hook environment")?;

            let env_dir = r_path(&info.env_path);
            fs_err::tokio::write(
                &activate,
                indoc::formatdoc! {r#"
                    options(renv.config.autoloader.enabled = TRUE)
                    suppressWarnings({{
                        old <- setwd({env_dir})
                        source("renv/activate.R")
                        setwd(old)
                        renv::load({env_dir})
                    }})
                "#},
            )
            .await?;
        } else if !hook.additional_dependencies.is_empty() {
            // Local hooks do not have a copied renv project to activate, and prek
            // intentionally avoids pre-commit's fake local project. Install deps
            // into a private library and expose it through R_PROFILE_USER.
            let lib_path = info.env_path.join("library");
            fs_err::tokio::create_dir_all(&lib_path).await?;

            run_r_code(
                &rscript,
                &additional_dependency_install_code(&info.env_path),
                &hook.additional_dependencies,
                install_cwd,
            )
            .await
            .context("Failed to install R additional dependencies")?;

            let lib_dir = r_path(&lib_path);
            fs_err::tokio::write(&activate, format!(".libPaths(c({lib_dir}, .libPaths()))\n"))
                .await?;
        } else {
            fs_err::tokio::write(&activate, "").await?;
        }

        info.with_language_version(r_version)
            .with_toolchain(rscript);
        info.persist_env_path();

        reporter.on_install_complete(progress);

        Ok(InstalledHook::Installed {
            hook,
            info: Arc::new(info),
        })
    }

    async fn check_health(&self, _store: &Store, info: &InstallInfo) -> Result<()> {
        let current = query_r_version(&rscript_executable())
            .await
            .context("Failed to query R version")?;

        if info.language_version != current {
            anyhow::bail!(
                "Hooks were installed for R version {}, but current R executable has version {}",
                info.language_version,
                current
            );
        }

        Ok(())
    }

    fn execution_environment(
        &self,
        _store: &Store,
        hook: &InstalledHook,
    ) -> Result<ExecutionEnvironment> {
        let env_path = hook.env_path().context("Missing R hook environment")?;
        let activate = env_path.join("activate.R");

        let mut environment = ExecutionEnvironment::new();
        for key in RENV_PROJECT_VARS {
            environment.env_remove(key);
        }
        environment.env(EnvVars::R_PROFILE_USER, activate);
        Ok(environment)
    }

    fn prepare_hook_entry(
        &self,
        _store: &Store,
        hook: &InstalledHook,
        _environment: &ExecutionEnvironment,
    ) -> Result<PreparedHookEntry> {
        Ok(PreparedHookEntry::argv(r_hook_entry(hook)?))
    }
}

fn vanilla_rscript(rscript: &Path) -> Cmd {
    let mut cmd = Cmd::new(rscript);
    cmd.arg("--vanilla");
    for key in RENV_PROJECT_VARS {
        cmd.env_remove(key);
    }
    cmd
}

async fn run_r_code(rscript: &Path, code: &str, args: &[String], cwd: &Path) -> Result<()> {
    let script_dir = tempfile::tempdir()?;
    let script_path = script_dir.path().join("script.R");
    fs_err::tokio::write(
        &script_path,
        indoc::formatdoc! {r#"
            options(
                install.packages.compile.from.source = "never",
                pkgType = "binary"
            )
            {code}
        "#},
    )
    .await?;

    vanilla_rscript(rscript)
        .current_dir(cwd)
        .arg(script_path)
        .args(args)
        .output()
        .await?;
    Ok(())
}

async fn query_r_version(rscript: &Path) -> Result<semver::Version> {
    let output = vanilla_rscript(rscript)
        .arg("-e")
        .arg("cat(as.character(getRversion()))")
        .output()
        .await?;
    let version = str::from_utf8(&output.stdout)?;
    let version = version.trim();
    semver::Version::parse(version)
        .with_context(|| format!("Failed to parse R version `{version}`"))
}

fn renv_project_install_code(repo_path: &Path) -> String {
    let repo_dir = r_path(repo_path);
    indoc::formatdoc! {r#"
        repo_dir <- {repo_dir}
        options(
            repos = c(CRAN = "https://cran.rstudio.com"),
            renv.consent = TRUE,
            renv.config.autoloader.enabled = TRUE
        )

        source("renv/activate.R")
        renv::restore()

        path_desc <- file.path(repo_dir, "DESCRIPTION")
        is_package <- tryCatch({{
            suppressWarnings(desc <- read.dcf(path_desc))
            "Package" %in% colnames(desc)
        }}, error = function(...) FALSE)
        if (is_package) {{
            renv::install(repo_dir)
        }}

        deps <- commandArgs(trailingOnly = TRUE)
        if (length(deps)) {{
            setwd(repo_dir)
            renv::install(deps)
        }}
    "#}
}

fn additional_dependency_install_code(env_path: &Path) -> String {
    let env_dir = r_path(env_path);
    indoc::formatdoc! {r#"
        env_dir <- {env_dir}
        lib_dir <- file.path(env_dir, "library")
        dir.create(lib_dir, recursive = TRUE, showWarnings = FALSE)
        .libPaths(c(lib_dir, .libPaths()))
        options(
            repos = c(CRAN = "https://cran.rstudio.com"),
            renv.consent = TRUE
        )
        if (!requireNamespace("renv", quietly = TRUE)) {{
            install.packages("renv", lib = lib_dir, type = .Platform$pkgType)
        }}

        deps <- commandArgs(trailingOnly = TRUE)
        renv::install(deps, library = lib_dir)
    "#}
}

fn r_hook_entry(hook: &InstalledHook) -> Result<Vec<OsString>> {
    let entry = hook.entry.argv()?;
    validate_r_entry(entry)?;

    let mut cmd = Vec::with_capacity(entry.len() + 4);
    cmd.push(rscript_executable().into_os_string());
    cmd.extend(
        [
            "--no-save",
            "--no-restore",
            "--no-site-file",
            "--no-environ",
        ]
        .map(OsString::from),
    );

    if let Some(repo_path) = hook.repo_path() {
        if entry[1] == "-e" {
            cmd.extend(entry[1..].iter().cloned());
        } else {
            cmd.push(repo_path.join(&entry[1]).into_os_string());
        }
    } else {
        cmd.extend(entry[1..].iter().cloned());
    }

    Ok(cmd)
}

fn validate_r_entry(entry: &[OsString]) -> Result<()> {
    if entry.len() < 2 || entry[0] != "Rscript" {
        anyhow::bail!("entry must start with `Rscript`");
    }

    if entry[1] == "-e" {
        if entry.len() > 3 {
            anyhow::bail!("You can supply at most one expression");
        }
    } else if entry.len() > 2 {
        anyhow::bail!(
            "The only valid syntax is `Rscript -e {{expr}}` or `Rscript path/to/hook/script`"
        );
    }

    Ok(())
}

fn rscript_executable() -> PathBuf {
    if let Some(r_home) = EnvVars::R_HOME.os_str() {
        PathBuf::from(r_home)
            .join("bin/Rscript")
            .with_extension(EXE_EXTENSION)
    } else {
        Path::new("Rscript").with_extension(EXE_EXTENSION)
    }
}

fn r_path(path: &Path) -> String {
    serde_json::to_string(path.to_string_lossy().as_ref()).expect("path string must serialize")
}

async fn copy_dir_all(src: PathBuf, dst: PathBuf) -> Result<()> {
    tokio::task::spawn_blocking(move || copy_dir_all_blocking(&src, &dst)).await?
}

fn copy_dir_all_blocking(src: &Path, dst: &Path) -> Result<()> {
    for entry in walkdir::WalkDir::new(src) {
        let entry = entry?;
        let target = dst.join(entry.path().strip_prefix(src)?);
        if entry.file_type().is_dir() {
            fs_err::create_dir_all(target)?;
        } else if entry.file_type().is_file() {
            if let Some(parent) = target.parent() {
                fs_err::create_dir_all(parent)?;
            }
            fs_err::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{r_path, validate_r_entry};

    #[test]
    fn r_path_quotes_lossy_path() {
        assert_eq!(
            r_path(Path::new(r#"C:\tmp\"quoted""#)),
            r#""C:\\tmp\\\"quoted\"""#
        );
    }

    #[test]
    fn validate_r_entry_allows_supported_forms() {
        validate_r_entry(&["Rscript".into(), "-e".into(), "1+1".into()]).unwrap();
        validate_r_entry(&["Rscript".into(), "hook.R".into()]).unwrap();
    }

    #[test]
    fn validate_r_entry_rejects_options_for_file_entries() {
        let err =
            validate_r_entry(&["Rscript".into(), "--vanilla".into(), "hook.R".into()]).unwrap_err();
        assert!(
            err.to_string()
                .contains("The only valid syntax is `Rscript -e {expr}`")
        );
    }

    #[test]
    fn r_path_preserves_spaces() {
        assert_eq!(r_path(Path::new("/tmp/r env")), r#""/tmp/r env""#);
    }
}
