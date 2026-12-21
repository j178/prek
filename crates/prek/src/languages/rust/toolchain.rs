use std::env::consts::EXE_EXTENSION;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use prek_consts::env_vars::EnvVars;
use semver::Version;

use crate::fs::is_executable;
use crate::process::Cmd;

/// A Rust compiler with a known version and Cargo in the same directory.
#[derive(Debug)]
pub(crate) struct RustToolchain {
    pub(crate) rustc: PathBuf,
    pub(crate) version: Version,
}

impl RustToolchain {
    pub(crate) async fn inspect_dir(dir: &Path) -> Result<Self> {
        let bin = dir.join("bin");
        let rustc = bin.join("rustc").with_extension(EXE_EXTENSION);
        let version = Self::query_version(&rustc).await?;

        Ok(Self { rustc, version })
    }

    pub(crate) async fn query_version(rustc: &Path) -> Result<Version> {
        let output = Cmd::new(rustc)
            .arg("-vV")
            .env(EnvVars::RUSTUP_AUTO_INSTALL, "0")
            .check(true)
            .output()
            .await
            .with_context(|| format!("Failed to query Rust version from {}", rustc.display()))?;

        let output = str::from_utf8(&output.stdout)?;
        let release = output
            .lines()
            .find_map(|line| line.strip_prefix("release: "))
            .with_context(|| format!("Failed to parse Rust version from output: {output}"))?;

        Version::parse(release).context("Invalid Rust release version")
    }

    pub(crate) fn bin_dir(&self) -> Result<&Path> {
        self.rustc
            .parent()
            .context("Rust compiler has no parent directory")
    }

    pub(crate) fn command(&self, executable: &Path) -> Cmd {
        let mut cmd = Cmd::new(executable);
        cmd.env(EnvVars::RUSTC, &self.rustc)
            .env(EnvVars::RUSTUP_AUTO_INSTALL, "0");

        cmd
    }

    pub(crate) fn cargo_command(&self) -> Cmd {
        let cargo = self
            .rustc
            .with_file_name("cargo")
            .with_extension(EXE_EXTENSION);

        self.command(&cargo)
    }
}

pub(super) fn check_components(rustc: &Path, components: &[String]) -> Result<()> {
    let missing = missing_components(rustc, components);
    if !missing.is_empty() {
        anyhow::bail!(
            "Rust toolchain is missing components: {}",
            missing.join(", ")
        );
    }
    Ok(())
}

/// Check the selected toolchain itself. A rustup proxy or a tool from a different
/// toolchain later on PATH must not satisfy a hook's component requirements.
pub(super) fn missing_components<'a>(rustc: &Path, components: &'a [String]) -> Vec<&'a str> {
    let executable =
        |name: &str| is_executable(&rustc.with_file_name(name).with_extension(EXE_EXTENSION));
    let rustlib = || {
        rustc
            .parent()?
            .parent()
            .map(|root| root.join("lib/rustlib"))
    };
    let installed = std::cell::OnceCell::new();
    let has_component = |name: &str| match name {
        // Standalone Rust installations may have these tools without any rustup metadata.
        "rustfmt" | "rustfmt-preview" => executable("rustfmt") && executable("cargo-fmt"),
        "clippy" | "clippy-preview" => executable("clippy-driver") && executable("cargo-clippy"),
        "miri" | "miri-preview" => executable("miri") && executable("cargo-miri"),
        "rust-src" => rustlib().is_some_and(|dir| dir.join("src/rust/library").is_dir()),
        "rust-analyzer" | "rust-analyzer-preview" => executable("rust-analyzer"),
        "cargo" | "rustc" => executable(name),
        _ => {
            let manifest = installed.get_or_init(|| {
                rustlib()
                    .and_then(|dir| fs_err::read_to_string(dir.join("components")).ok())
                    .unwrap_or_default()
            });
            component_in_manifest(manifest, name)
        }
    };
    components
        .iter()
        .map(String::as_str)
        .filter(|name| !has_component(name))
        .collect()
}

fn component_in_manifest(manifest: &str, name: &str) -> bool {
    // rustup records e.g. llvm-tools-preview-<host>. Use Cargo to find the host
    // because the rustc- prefix can also match rustc-dev and rustc-docs.
    let host = manifest
        .lines()
        .find_map(|line| line.strip_prefix("cargo-"));
    manifest.lines().any(|line| {
        let package = host
            .and_then(|host| line.strip_suffix(host)?.strip_suffix('-'))
            .unwrap_or(line);
        line == name || package == name || package.strip_suffix("-preview") == Some(name)
    })
}

#[cfg(test)]
mod tests {
    use super::component_in_manifest;

    /// Resolve host component aliases without mistaking a cross target for the host.
    #[test]
    fn rustup_component_names() {
        let manifest = indoc::indoc! {"
            cargo-x86_64-unknown-linux-gnu
            rustc-dev-x86_64-unknown-linux-gnu
            rustc-x86_64-unknown-linux-gnu
            llvm-tools-preview-x86_64-unknown-linux-gnu
            rust-std-wasm32-unknown-unknown
        "};
        assert!(component_in_manifest(manifest, "llvm-tools"));
        assert!(component_in_manifest(
            manifest,
            "rust-std-wasm32-unknown-unknown"
        ));
        assert!(!component_in_manifest(manifest, "rust-std"));
    }
}
