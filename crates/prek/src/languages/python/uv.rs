use std::env::consts::EXE_EXTENSION;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use http::header::ACCEPT;
use semver::{Version, VersionReq};
use serde::Deserialize;
use target_lexicon::{Architecture, ArmArchitecture, Environment, HOST, OperatingSystem, Triple};
use tracing::{debug, trace, warn};

use prek_consts::env_vars::{EnvVars, EnvVarsRead};

use crate::checksum::{digest_from_sha256sums, fetch_checksum};
use crate::fs::LockedFile;
use crate::http::{TempDownload, download_artifact, reqwest_client};
use crate::process::Cmd;
use crate::store::{CacheBucket, Store};
use crate::warn_user;

// The default version of `uv` to install. Should update periodically.
const DEFAULT_UV_VERSION: &str = "0.13.10";
static UV_INSTALL_VERSION: LazyLock<String> = LazyLock::new(|| {
    EnvVars::PREK_UV_VERSION
        .str()
        .unwrap_or_else(|_| DEFAULT_UV_VERSION.to_string())
});
static UV_VERSION_RANGE: LazyLock<VersionReq> =
    LazyLock::new(|| VersionReq::parse(">=0.7.0").unwrap());

// Base URLs for the uv release archive. Astral's CDN mirrors GitHub release assets under
// `/github/<repo>/releases/download/...` and is the default; GitHub stays reachable via
// `PREK_UV_SOURCE=github`.
const ASTRAL_UV_RELEASE_BASE: &str = "https://releases.astral.sh/github/uv/releases/download";
const GITHUB_UV_RELEASE_BASE: &str = "https://github.com/astral-sh/uv/releases/download";

fn release_archive_url(base: &str, version: &str, archive_name: &str) -> String {
    format!("{base}/{version}/{archive_name}")
}

fn static_musl_release_target_for_host(
    operating_system: OperatingSystem,
    architecture: Architecture,
    environment: Environment,
) -> Option<&'static str> {
    match (operating_system, architecture, environment) {
        (OperatingSystem::Linux, Architecture::X86_64, Environment::Gnu) => {
            Some("x86_64-unknown-linux-musl")
        }
        (
            OperatingSystem::Linux,
            Architecture::Aarch64(target_lexicon::Aarch64Architecture::Aarch64),
            Environment::Gnu,
        ) => Some("aarch64-unknown-linux-musl"),
        _ => None,
    }
}

fn wheel_platform_tag(host: &Triple) -> Result<&'static str> {
    let is_musl = matches!(
        host.environment,
        Environment::Musl
            | Environment::Musleabi
            | Environment::Musleabihf
            | Environment::Muslabi64
    );
    Ok(match (host.operating_system, host.architecture, is_musl) {
        (OperatingSystem::Linux, Architecture::X86_64, false) => "manylinux_2_17_x86_64",
        (OperatingSystem::Linux, Architecture::X86_64, true) => "musllinux_1_1_x86_64",
        // uv also publishes a glibc 2.28 wheel. The 2.17 tag keeps older GNU hosts supported.
        (OperatingSystem::Linux, Architecture::Aarch64(_), false) => "manylinux_2_17_aarch64",
        (OperatingSystem::Linux, Architecture::Aarch64(_), true) => "musllinux_1_1_aarch64",
        (OperatingSystem::Linux, Architecture::Arm(ArmArchitecture::Armv7), false) => {
            "manylinux_2_17_armv7l"
        }
        (OperatingSystem::Linux, Architecture::Arm(ArmArchitecture::Armv7), true) => {
            "musllinux_1_1_armv7l"
        }
        (OperatingSystem::Linux, Architecture::Arm(ArmArchitecture::Armv6), _) => "linux_armv6l", // Raspberry Pi Zero/1
        (OperatingSystem::Linux, Architecture::X86_32(_), false) => "manylinux_2_17_i686",
        (OperatingSystem::Linux, Architecture::X86_32(_), true) => "musllinux_1_1_i686",
        (OperatingSystem::Linux, Architecture::Powerpc64, false) => "manylinux_2_17_ppc64",
        (OperatingSystem::Linux, Architecture::Powerpc64le, false) => "manylinux_2_17_ppc64le",
        (OperatingSystem::Linux, Architecture::S390x, false) => "manylinux_2_17_s390x",
        (OperatingSystem::Linux, Architecture::Riscv64(_), false) => "manylinux_2_31_riscv64",
        (OperatingSystem::Linux, Architecture::Riscv64(_), true) => "musllinux_1_1_riscv64",

        (OperatingSystem::Darwin(_), Architecture::X86_64, _) => "macosx_10_12_x86_64",
        (OperatingSystem::Darwin(_), Architecture::Aarch64(_), _) => "macosx_11_0_arm64",
        (OperatingSystem::Windows, Architecture::X86_64, _) => "win_amd64",
        (OperatingSystem::Windows, Architecture::X86_32(_), _) => "win32",
        (OperatingSystem::Windows, Architecture::Aarch64(_), _) => "win_arm64",

        _ => bail!("Unsupported platform for uv wheels: {host}"),
    })
}

fn select_uv_wheel<'a, T>(
    files: impl IntoIterator<Item = (&'a str, T)>,
    version: &str,
    platform_tag: &str,
) -> Option<(&'a str, T)> {
    let prefix = format!("uv-{version}-py3-none-");
    // PEP 600 makes manylinux2014 an alias for manylinux_2_17 on these architectures.
    let manylinux2014_arch = platform_tag.strip_prefix("manylinux_2_17_");
    let matches_tag = |tag: &str| {
        tag == platform_tag
            || manylinux2014_arch
                .is_some_and(|arch| tag.strip_prefix("manylinux2014_") == Some(arch))
    };

    let mut fallback = None;
    for (filename, file) in files {
        let Some(platforms) = filename
            .strip_prefix(&prefix)
            .and_then(|stem| stem.strip_suffix(".whl"))
        else {
            continue;
        };
        if filename.contains(['/', '\\']) {
            continue;
        }

        // uv publishes both a GNU wheel and a static wheel tagged for GNU and musl
        // on some architectures. Prefer the dedicated build when both are available.
        let mut tags = platforms.split('.');
        if tags.clone().all(matches_tag) {
            return Some((filename, file));
        }
        if fallback.is_none() && tags.any(matches_tag) {
            fallback = Some((filename, file));
        }
    }
    fallback
}

fn simple_index_links(html: &str) -> impl Iterator<Item = (&str, &str)> {
    html.split(r#"href=""#).skip(1).filter_map(|link| {
        let (href, rest) = link.split_once('"')?;
        let path = href.split(['?', '#']).next()?;
        let filename = path.rsplit('/').next()?;
        if !filename.contains('%')
            && Path::new(filename)
                .extension()
                .is_some_and(|ext| ext == "whl")
        {
            return Some((filename, href));
        }

        // The link text carries the original filename when the URL is percent-encoded.
        let (element, _) = rest.split_once('<')?;
        let (_, filename) = element.rsplit_once('>')?;
        Some((filename.trim(), href))
    })
}

fn get_uv_version(uv_path: &Path) -> Result<Version> {
    let output = Command::new(uv_path)
        .arg("--version")
        .output()
        .context("Failed to execute uv")?;

    if !output.status.success() {
        bail!("Failed to get uv version");
    }

    let version_output = str::from_utf8(&output.stdout)?;
    let version_str = version_output
        .split_whitespace()
        .nth(1)
        .context("Invalid version output format")?;

    Version::parse(version_str).map_err(Into::into)
}

fn validate_uv_binary(uv_path: &Path) -> Result<Version> {
    let version = get_uv_version(uv_path)?;
    if !UV_VERSION_RANGE.matches(&version) {
        bail!(
            "uv version `{version}` does not satisfy required range `{}`",
            *UV_VERSION_RANGE
        );
    }
    Ok(version)
}

fn should_use_static_musl_fallback(error: &anyhow::Error, uv_path: &Path) -> bool {
    // Linux reports ENOENT for both a missing executable and a missing ELF interpreter. Checking
    // the downloaded file distinguishes NixOS's nonstandard loader path from a missing archive entry.
    if !uv_path.is_file() {
        return false;
    }

    error.chain().any(|cause| {
        cause
            .downcast_ref::<io::Error>()
            .is_some_and(|error| error.kind() == io::ErrorKind::NotFound)
    })
}

fn invalid_uv_binary_error(uv_path: &Path, error: anyhow::Error) -> anyhow::Error {
    error.context(format!(
        "uv binary at `{}` failed validation. This usually means the downloaded uv binary is \
         incompatible with the current runtime environment, for example due to a libc mismatch \
         or a missing dynamic loader path. If this keeps happening, please report it with details \
         about your environment and the full error output",
        uv_path.display()
    ))
}

/// Keeps the temporary download directory alive while its extracted binary is inspected.
struct DownloadedUv {
    path: PathBuf,
    _download: TempDownload,
}

impl DownloadedUv {
    fn path(&self) -> &Path {
        &self.path
    }
}

async fn replace_uv_binary(source: &Path, target_path: &Path) -> Result<()> {
    if let Some(parent) = target_path.parent() {
        fs_err::tokio::create_dir_all(parent).await?;
    }

    if target_path.exists() {
        debug!(target = %target_path.display(), "Removing existing uv binary");
        fs_err::tokio::remove_file(target_path).await?;
    }

    crate::fs::rename_with_retry(source, target_path).await?;
    Ok(())
}

static UV_EXE: LazyLock<Option<(PathBuf, Version)>> = LazyLock::new(|| {
    for uv_path in which::which_all("uv").ok()? {
        debug!("Found uv in PATH: {}", uv_path.display());

        match validate_uv_binary(&uv_path) {
            Ok(version) => return Some((uv_path, version)),
            Err(err) => warn!(uv = %uv_path.display(), error = %err, "Skipping incompatible uv"),
        }
    }

    None
});

#[derive(Deserialize)]
struct PyPiRelease {
    #[serde(rename = "urls")]
    files: Vec<PyPiFile>,
}

#[derive(Deserialize)]
struct PyPiFile {
    filename: String,
    url: String,
    #[serde(rename = "packagetype")]
    package_type: String,
    #[serde(default)]
    yanked: bool,
    #[serde(default)]
    digests: PyPiDigests,
}

#[derive(Default, Deserialize)]
struct PyPiDigests {
    sha256: Option<String>,
}

impl PyPiRelease {
    fn wheel(&self, version: &str, platform_tag: &str) -> Option<&PyPiFile> {
        let files = self
            .files
            .iter()
            .filter(|file| !file.yanked && file.package_type == "bdist_wheel")
            .map(|file| (file.filename.as_str(), file));
        select_uv_wheel(files, version, platform_tag).map(|(_, file)| file)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum PyPiMirror {
    Pypi,
    Tuna,
    Aliyun,
    Tencent,
    Custom(String),
}

// TODO: support reading pypi source user config, or allow user to set mirror
// TODO: allow opt-out uv

impl PyPiMirror {
    fn url(&self) -> &str {
        match self {
            Self::Pypi => "https://pypi.org/simple/",
            Self::Tuna => "https://pypi.tuna.tsinghua.edu.cn/simple/",
            Self::Aliyun => "https://mirrors.aliyun.com/pypi/simple/",
            Self::Tencent => "https://mirrors.cloud.tencent.com/pypi/simple/",
            Self::Custom(url) => url,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum UvSource {
    Auto,
    None,
    Explicit(InstallSource),
}

#[derive(Debug, PartialEq, Eq)]
enum InstallSource {
    /// Download uv from Astral's CDN (the default).
    Astral,
    /// Download uv from GitHub releases.
    GitHub,
    /// Download uv from `PyPi`.
    PyPi(PyPiMirror),
    /// Install uv by running `pip install uv`.
    Pip,
}

impl InstallSource {
    async fn install(&self, store: &Store, target: &Path) -> Result<Uv> {
        match self {
            Self::Astral => {
                self.install_from_release_archive(store, target, ASTRAL_UV_RELEASE_BASE, &HOST)
                    .await?;
            }
            Self::GitHub => {
                self.install_from_release_archive(store, target, GITHUB_UV_RELEASE_BASE, &HOST)
                    .await?;
            }
            Self::PyPi(PyPiMirror::Pypi) => self.install_from_pypi(store, target).await?,
            Self::PyPi(mirror) => self.install_from_simple_api(store, target, mirror).await?,
            Self::Pip => self.install_from_pip(target).await?,
        }

        let uv_path = target.join("uv").with_extension(EXE_EXTENSION);
        let version = validate_uv_binary(&uv_path)
            .map_err(|error| invalid_uv_binary_error(&uv_path, error))?;
        trace!(version = %version, "Successfully installed uv");

        Ok(Uv::new(uv_path))
    }

    async fn install_from_release_archive(
        &self,
        store: &Store,
        target: &Path,
        base_url: &str,
        host: &Triple,
    ) -> Result<()> {
        let host_target = host.to_string();
        let downloaded = self
            .download_release_archive(store, base_url, &host_target)
            .await?;

        let downloaded = match validate_uv_binary(downloaded.path()) {
            Ok(_) => downloaded,
            Err(error) => {
                let Some(static_target) = static_musl_release_target_for_host(
                    host.operating_system,
                    host.architecture,
                    host.environment,
                ) else {
                    return Err(invalid_uv_binary_error(downloaded.path(), error));
                };

                if !should_use_static_musl_fallback(&error, downloaded.path()) {
                    return Err(invalid_uv_binary_error(downloaded.path(), error));
                }

                warn!(
                    target = %host_target,
                    fallback_target = static_target,
                    %error,
                    "uv release binary cannot start; retrying with the static musl binary"
                );
                drop(downloaded);

                let fallback = self
                    .download_release_archive(store, base_url, static_target)
                    .await
                    .with_context(|| {
                        format!("Failed to download static uv fallback `{static_target}`")
                    })?;
                validate_uv_binary(fallback.path())
                    .map_err(|error| invalid_uv_binary_error(fallback.path(), error))?;
                fallback
            }
        };

        let target_path = target.join("uv").with_extension(EXE_EXTENSION);

        debug!(source = ?downloaded.path(), target = %target_path.display(), "Moving uv to target");
        replace_uv_binary(downloaded.path(), &target_path).await?;

        Ok(())
    }

    async fn download_release_archive(
        &self,
        store: &Store,
        base_url: &str,
        release_target: &str,
    ) -> Result<DownloadedUv> {
        let ext = if cfg!(windows) { "zip" } else { "tar.gz" };
        let archive_name = format!("uv-{release_target}.{ext}");
        let download_url = release_archive_url(base_url, &UV_INSTALL_VERSION, &archive_name);
        let checksum_url = format!("{download_url}.sha256");

        let download = download_artifact(&download_url, &archive_name, store, async || {
            let Some(checksum) = fetch_checksum(&checksum_url).await? else {
                return Ok(None);
            };
            digest_from_sha256sums(&checksum, &archive_name)
        })
        .await
        .context("Failed to download uv")?;
        let extracted = download.extract().await.context("Failed to extract uv")?;
        let path = extracted.path().join("uv").with_extension(EXE_EXTENSION);

        Ok(DownloadedUv {
            path,
            _download: extracted,
        })
    }

    async fn install_from_pypi(&self, store: &Store, target: &Path) -> Result<()> {
        let version = &*UV_INSTALL_VERSION;
        let platform_tag = wheel_platform_tag(&HOST)?;
        let api_url = format!("https://pypi.org/pypi/uv/{version}/json");

        debug!("Fetching uv metadata from: {}", api_url);
        let response = reqwest_client()?
            .get(&api_url)
            .header("Accept", "*/*")
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .with_context(|| format!("Failed to fetch uv metadata from PyPI at {api_url}"))?;

        let release: PyPiRelease = response
            .json()
            .await
            .context("Failed to parse uv release metadata from PyPI")?;
        let wheel = release.wheel(version, platform_tag).with_context(|| {
            format!("Could not find a uv {version} wheel for {platform_tag} in PyPI response")
        })?;

        self.install_from_wheel_url(
            store,
            target,
            &wheel.filename,
            &wheel.url,
            wheel.digests.sha256.as_deref(),
        )
        .await
    }

    async fn install_from_simple_api(
        &self,
        store: &Store,
        target: &Path,
        source: &PyPiMirror,
    ) -> Result<()> {
        let version = &*UV_INSTALL_VERSION;
        let platform_tag = wheel_platform_tag(&HOST)?;

        let simple_url = format!("{}uv/", source.url());

        debug!("Fetching from simple API: {}", simple_url);
        let response = reqwest_client()?
            .get(&simple_url)
            .header(ACCEPT, "*/*")
            .send()
            .await?;
        let base_url = response.url().clone();
        let html = response.text().await?;
        let (wheel_name, download_path) = select_uv_wheel(
            simple_index_links(&html),
            version,
            platform_tag,
        )
        .with_context(|| {
            format!("Could not find a uv {version} wheel for {platform_tag} in simple API response")
        })?;

        let (download_path, digest) = match download_path.split_once('#') {
            Some((path, fragment)) => (path, fragment.strip_prefix("sha256=")),
            None => (download_path, None),
        };

        let download_url = base_url.join(download_path)?;

        self.install_from_wheel_url(store, target, wheel_name, download_url.as_str(), digest)
            .await
    }

    async fn install_from_wheel_url(
        &self,
        store: &Store,
        target: &Path,
        filename: &str,
        download_url: &str,
        expected_digest: Option<&str>,
    ) -> Result<()> {
        let download = download_artifact(download_url, filename, store, async || {
            expected_digest.map(str::parse).transpose()
        })
        .await
        .context("Failed to download uv wheel")?;
        let extracted = download
            .extract()
            .await
            .context("Failed to extract uv wheel")?;

        // Find the uv binary in the extracted contents
        let version = &*UV_INSTALL_VERSION;
        let data_dir = format!("uv-{version}.data");
        let extracted_uv = extracted
            .path()
            .join(data_dir)
            .join("scripts")
            .join("uv")
            .with_extension(EXE_EXTENSION);

        // Copy the binary to the target location
        let target_path = target.join("uv").with_extension(EXE_EXTENSION);

        debug!(?extracted_uv, target = %target_path.display(), "Moving uv to target");
        replace_uv_binary(&extracted_uv, &target_path).await?;

        crate::fs::make_executable(&target_path)?;

        Ok(())
    }

    async fn install_from_pip(&self, target: &Path) -> Result<()> {
        let version = &*UV_INSTALL_VERSION;
        // When running `pip install` in multiple threads, it can fail
        // without extracting files properly.
        Cmd::new("python3")
            .arg("-m")
            .arg("pip")
            .arg("install")
            .arg("--prefix")
            .arg(target)
            .arg("--only-binary=:all:")
            .arg("--progress-bar=off")
            .arg("--disable-pip-version-check")
            .arg(format!("uv=={version}"))
            .check(true)
            .output()
            .await?;

        let local_dir = target.join("local");
        let uv_src = if local_dir.is_dir() {
            &local_dir
        } else {
            target
        };

        let bin_dir = uv_src.join(if cfg!(windows) { "Scripts" } else { "bin" });
        let lib_dir = uv_src.join(if cfg!(windows) { "Lib" } else { "lib" });

        let uv = bin_dir.join("uv").with_extension(EXE_EXTENSION);
        let target_path = target.join("uv").with_extension(EXE_EXTENSION);
        replace_uv_binary(&uv, &target_path).await?;
        fs_err::tokio::remove_dir_all(bin_dir).await?;
        fs_err::tokio::remove_dir_all(lib_dir).await?;

        Ok(())
    }
}

pub(crate) struct Uv {
    path: PathBuf,
}

impl Uv {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub(crate) fn cmd(&self, store: &Store) -> Cmd {
        let mut cmd = Cmd::new(&self.path);
        cmd.env(EnvVars::UV_CACHE_DIR, store.cache_path(CacheBucket::Uv));
        cmd
    }

    /// Install managed uv, trying each default source in order until one succeeds.
    ///
    /// The order is Astral CDN, `PyPI` and its mirrors, then `pip` as a last resort.
    async fn install_with_fallbacks(store: &Store, uv_dir: &Path) -> Result<Self> {
        for source in [
            InstallSource::Astral,
            InstallSource::PyPi(PyPiMirror::Pypi),
            InstallSource::PyPi(PyPiMirror::Tuna),
            InstallSource::PyPi(PyPiMirror::Aliyun),
            InstallSource::PyPi(PyPiMirror::Tencent),
        ] {
            match source.install(store, uv_dir).await {
                Ok(uv) => return Ok(uv),
                Err(err) => {
                    warn!(?source, %err, "Failed to install uv, trying next source");
                }
            }
        }

        InstallSource::Pip
            .install(store, uv_dir)
            .await
            .context("Failed to install uv from every source")
    }

    pub(crate) async fn find_or_install(store: &Store, uv_dir: &Path) -> Result<Self> {
        // 1) Check `uv` alongside `prek` binary (e.g. `uv tool install prek --with uv`)
        let prek_exe = std::env::current_exe()?.canonicalize()?;
        if let Some(prek_dir) = prek_exe.parent() {
            let uv_path = prek_dir.join("uv").with_extension(EXE_EXTENSION);
            if uv_path.is_file() {
                match validate_uv_binary(&uv_path) {
                    Ok(_) => {
                        trace!(uv = %uv_path.display(), "Found compatible uv alongside prek binary");
                        return Ok(Self::new(uv_path));
                    }
                    Err(err) => {
                        warn!(uv = %uv_path.display(), error = %err, "Skipping incompatible uv");
                    }
                }
            }
        }

        // 2) Check if system `uv` meets minimum version requirement
        if let Some((uv_path, version)) = UV_EXE.as_ref() {
            trace!(
                "Using system uv version {} at {}",
                version,
                uv_path.display()
            );
            return Ok(Self::new(uv_path.clone()));
        }

        // 3) Use or install managed `uv`
        let uv_path = uv_dir.join("uv").with_extension(EXE_EXTENSION);

        if uv_path.is_file() {
            match validate_uv_binary(&uv_path) {
                Ok(_) => {
                    trace!(uv = %uv_path.display(), "Found compatible managed uv");
                    return Ok(Self::new(uv_path));
                }
                Err(err) => {
                    warn!(uv = %uv_path.display(), error = %err, "Skipping incompatible managed uv");
                }
            }
        }

        let source = match uv_source_from_env(&EnvVars) {
            UvSource::Auto => None,
            UvSource::None => bail!(
                "No compatible uv found and automatic installation is disabled by {}=none. \
                 Install uv ({}) and add it to PATH",
                EnvVars::PREK_UV_SOURCE,
                *UV_VERSION_RANGE,
            ),
            UvSource::Explicit(source) => Some(source),
        };

        // Install new managed uv with proper locking
        fs_err::tokio::create_dir_all(&uv_dir).await?;
        let _lock = LockedFile::acquire(uv_dir.join(".lock"), "uv").await?;

        if uv_path.is_file() {
            match validate_uv_binary(&uv_path) {
                Ok(_) => {
                    trace!(uv = %uv_path.display(), "Found compatible managed uv");
                    return Ok(Self::new(uv_path));
                }
                Err(err) => {
                    warn!(uv = %uv_path.display(), error = %err, "Skipping incompatible managed uv");
                }
            }
        }

        if let Some(source) = source {
            source.install(store, uv_dir).await
        } else {
            Self::install_with_fallbacks(store, uv_dir).await
        }
    }
}

fn uv_source_from_env(env: &impl EnvVarsRead) -> UvSource {
    let Ok(var) = EnvVars::PREK_UV_SOURCE.in_env(env).str() else {
        return UvSource::Auto;
    };
    match var.as_str() {
        "none" => UvSource::None,
        "astral" => UvSource::Explicit(InstallSource::Astral),
        "github" => UvSource::Explicit(InstallSource::GitHub),
        "pypi" => UvSource::Explicit(InstallSource::PyPi(PyPiMirror::Pypi)),
        "tuna" => UvSource::Explicit(InstallSource::PyPi(PyPiMirror::Tuna)),
        "aliyun" => UvSource::Explicit(InstallSource::PyPi(PyPiMirror::Aliyun)),
        "tencent" => UvSource::Explicit(InstallSource::PyPi(PyPiMirror::Tencent)),
        "pip" => UvSource::Explicit(InstallSource::Pip),
        custom if custom.starts_with("http") => {
            UvSource::Explicit(InstallSource::PyPi(PyPiMirror::Custom(var)))
        }
        _ => {
            warn_user!(
                "Invalid value for {}: {:?}. Expected none, astral, github, pypi, tuna, aliyun, tencent, pip, or an http(s) URL; using default ({:?})",
                EnvVars::PREK_UV_SOURCE,
                var,
                "auto",
            );
            UvSource::Auto
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_default_uv_version_in_range() {
        let version = Version::parse(DEFAULT_UV_VERSION).expect("Invalid DEFAULT_UV_VERSION");
        assert!(
            UV_VERSION_RANGE.matches(&version),
            "DEFAULT_UV_VERSION {DEFAULT_UV_VERSION} does not satisfy the version requirement {}",
            *UV_VERSION_RANGE
        );
    }

    #[test]
    fn release_archive_url_joins_base_version_and_name() {
        assert_eq!(
            release_archive_url(
                ASTRAL_UV_RELEASE_BASE,
                "0.11.29",
                "uv-x86_64-unknown-linux-gnu.tar.gz",
            ),
            "https://releases.astral.sh/github/uv/releases/download/0.11.29/uv-x86_64-unknown-linux-gnu.tar.gz"
        );
        assert_eq!(
            release_archive_url(
                GITHUB_UV_RELEASE_BASE,
                "0.11.29",
                "uv-x86_64-pc-windows-msvc.zip"
            ),
            "https://github.com/astral-sh/uv/releases/download/0.11.29/uv-x86_64-pc-windows-msvc.zip"
        );
    }

    #[test]
    fn uv_source_from_env_reads_source_override() {
        assert_eq!(uv_source_from_env(&EnvVars::from_map(&[])), UvSource::Auto);
        assert_eq!(
            uv_source_from_env(&EnvVars::from_map(&[(EnvVars::PREK_UV_SOURCE, "none")])),
            UvSource::None
        );
        assert_eq!(
            uv_source_from_env(&EnvVars::from_map(&[(EnvVars::PREK_UV_SOURCE, "astral")])),
            UvSource::Explicit(InstallSource::Astral)
        );
        assert_eq!(
            uv_source_from_env(&EnvVars::from_map(&[(EnvVars::PREK_UV_SOURCE, "github")])),
            UvSource::Explicit(InstallSource::GitHub)
        );
        assert_eq!(
            uv_source_from_env(&EnvVars::from_map(&[(EnvVars::PREK_UV_SOURCE, "pypi")])),
            UvSource::Explicit(InstallSource::PyPi(PyPiMirror::Pypi))
        );
        assert_eq!(
            uv_source_from_env(&EnvVars::from_map(&[(EnvVars::PREK_UV_SOURCE, "pip")])),
            UvSource::Explicit(InstallSource::Pip)
        );
        assert_eq!(
            uv_source_from_env(&EnvVars::from_map(&[(
                EnvVars::PREK_UV_SOURCE,
                "https://example.com/simple",
            )])),
            UvSource::Explicit(InstallSource::PyPi(PyPiMirror::Custom(
                "https://example.com/simple".to_string()
            )))
        );
        assert_eq!(
            uv_source_from_env(&EnvVars::from_map(&[(EnvVars::PREK_UV_SOURCE, "unknown")])),
            UvSource::Auto
        );
    }

    fn wheel_tag_for(target: &str) -> Result<&'static str> {
        let host = target.parse().map_err(anyhow::Error::msg)?;
        wheel_platform_tag(&host)
    }

    /// uv releases use both orders of the manylinux aliases. Either spelling
    /// alone declares the same glibc baseline.
    #[test]
    fn selects_x86_64_gnu_wheels_across_uv_versions() -> Result<()> {
        let tag = wheel_tag_for("x86_64-unknown-linux-gnu")?;
        for (version, platforms) in [
            ("0.13.10", "manylinux_2_17_x86_64.manylinux2014_x86_64"),
            ("0.13.14", "manylinux2014_x86_64.manylinux_2_17_x86_64"),
            ("0.13.14", "manylinux_2_17_x86_64"),
            ("0.13.14", "manylinux2014_x86_64"),
        ] {
            let filename = format!("uv-{version}-py3-none-{platforms}.whl");
            let file = (filename.as_str(), ());
            assert_eq!(select_uv_wheel([file], version, tag), Some(file));
        }
        Ok(())
    }

    /// Both ARM libc targets can use the static wheel, but only GNU can use
    /// the dedicated manylinux build. Mirrors can list the two in either order.
    #[test]
    fn simple_index_selects_the_armv7_wheel_for_each_libc() -> Result<()> {
        let gnu_tag = wheel_tag_for("armv7-unknown-linux-gnueabihf")?;
        let musl_tag = wheel_tag_for("armv7-unknown-linux-musleabihf")?;
        let gnu = "uv-0.13.14-py3-none-manylinux2014_armv7l.manylinux_2_17_armv7l.whl";
        let musl = "uv-0.13.14-py3-none-manylinux2014_armv7l.manylinux_2_17_armv7l.musllinux_1_1_armv7l.whl";
        let musl_href = format!("../../packages/{}#sha256=abcd", musl.replace('-', "%2D"));
        let gnu_link = format!(r#"<a href="{gnu}">{gnu}</a>"#);
        let musl_link = format!(r#"<a href="{musl_href}">{musl}</a>"#);

        let html = format!("{musl_link}{gnu_link}");
        assert_eq!(
            select_uv_wheel(simple_index_links(&html), "0.13.14", gnu_tag),
            Some((gnu, gnu))
        );
        assert_eq!(
            select_uv_wheel(simple_index_links(&musl_link), "0.13.14", gnu_tag),
            Some((musl, musl_href.as_str()))
        );

        let html = format!("{gnu_link}{musl_link}");
        assert_eq!(
            select_uv_wheel(simple_index_links(&html), "0.13.14", musl_tag),
            Some((musl, musl_href.as_str()))
        );
        assert_eq!(
            select_uv_wheel(simple_index_links(&gnu_link), "0.13.14", musl_tag),
            None
        );
        assert_eq!(
            select_uv_wheel(simple_index_links(&html), "0.13.10", musl_tag),
            None
        );
        Ok(())
    }

    /// A release can have a withdrawn wheel. Keep the URL and digest of the
    /// compatible file actually selected for the host.
    #[test]
    fn pypi_selects_available_riscv64_wheels() -> Result<()> {
        let release: PyPiRelease = serde_json::from_str(
            r#"{"urls":[
            {"filename":"uv-0.13.14-py3-none-musllinux_1_1_riscv64.whl","url":"withdrawn","packagetype":"bdist_wheel","yanked":true},
            {"filename":"uv-0.13.14-py3-none-manylinux_2_31_riscv64.musllinux_1_1_riscv64.whl","url":"shared","packagetype":"bdist_wheel","digests":{"sha256":"abcd"}},
            {"filename":"uv-0.13.14-py3-none-manylinux_2_31_riscv64.whl","url":"gnu","packagetype":"bdist_wheel"}
        ]}"#,
        )?;
        for (target, url, digest) in [
            ("riscv64gc-unknown-linux-gnu", "gnu", None),
            ("riscv64gc-unknown-linux-musl", "shared", Some("abcd")),
        ] {
            let wheel = release
                .wheel("0.13.14", wheel_tag_for(target)?)
                .context("missing wheel")?;
            assert_eq!(wheel.url, url);
            assert_eq!(wheel.digests.sha256.as_deref(), digest);
        }
        Ok(())
    }

    /// Check the published wheel names for hosts with separate GNU and musl
    /// builds and for aarch64, which uses one wheel for both at the 2.17 baseline.
    #[test]
    fn matches_published_linux_wheels() -> Result<()> {
        let aarch64_platforms =
            "manylinux2014_aarch64.manylinux_2_17_aarch64.musllinux_1_1_aarch64";
        for (target, platforms) in [
            ("x86_64-unknown-linux-musl", "musllinux_1_1_x86_64"),
            (
                "i686-unknown-linux-gnu",
                "manylinux2014_i686.manylinux_2_17_i686",
            ),
            ("i686-unknown-linux-musl", "musllinux_1_1_i686"),
            ("aarch64-unknown-linux-gnu", aarch64_platforms),
            ("aarch64-unknown-linux-musl", aarch64_platforms),
        ] {
            let filename = format!("uv-0.13.14-py3-none-{platforms}.whl");
            let file = (filename.as_str(), ());
            assert_eq!(
                select_uv_wheel([file], "0.13.14", wheel_tag_for(target)?),
                Some(file),
                "{target}"
            );
        }
        Ok(())
    }

    #[cfg(unix)]
    mod install_from_release_archive {
        use std::collections::HashMap;

        use anyhow::{Context, Result};
        use aws_lc_rs::digest::{SHA256, digest};
        use flate2::Compression;
        use flate2::write::GzEncoder;
        use tar::{Builder, Header};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;
        use tokio::task::JoinHandle;

        use super::*;

        fn uv_archive(contents: &[u8]) -> Result<Vec<u8>> {
            let mut header = Header::new_gnu();
            header.set_mode(0o755);
            header.set_size(contents.len().try_into()?);

            let mut archive = Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
            archive.append_data(&mut header, "uv-release/uv", contents)?;
            Ok(archive.into_inner()?.finish()?)
        }

        fn add_release(
            files: &mut HashMap<String, Vec<u8>>,
            release_target: &str,
            archive: Vec<u8>,
        ) {
            let archive_name = format!("uv-{release_target}.tar.gz");
            let archive_path = format!("/{DEFAULT_UV_VERSION}/{archive_name}");
            let checksum = hex::encode(digest(&SHA256, &archive).as_ref());
            files.insert(
                format!("{archive_path}.sha256"),
                format!("{checksum}  {archive_name}\n").into_bytes(),
            );
            files.insert(archive_path, archive);
        }

        async fn serve_files(
            files: HashMap<String, Vec<u8>>,
        ) -> Result<(String, JoinHandle<Result<()>>)> {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
            let url = format!("http://{}", listener.local_addr()?);
            let server = tokio::spawn(async move {
                loop {
                    let (mut stream, _) = listener.accept().await?;
                    let mut request = Vec::new();
                    loop {
                        let mut buffer = [0_u8; 1024];
                        let read = stream.read(&mut buffer).await?;
                        if read == 0 {
                            break;
                        }
                        request.extend_from_slice(&buffer[..read]);
                        if request.windows(4).any(|window| window == b"\r\n\r\n") {
                            break;
                        }
                    }

                    let request = std::str::from_utf8(&request)?;
                    let path = request
                        .split_ascii_whitespace()
                        .nth(1)
                        .context("Missing request path")?;
                    let body = files
                        .get(path)
                        .cloned()
                        .with_context(|| format!("Unexpected request path `{path}`"))?;
                    stream
                        .write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            )
                            .as_bytes(),
                        )
                        .await?;
                    stream.write_all(&body).await?;
                }
            });

            Ok((url, server))
        }

        #[tokio::test]
        async fn retries_with_static_musl_when_native_interpreter_is_missing() -> Result<()> {
            let host: Triple = "x86_64-unknown-linux-gnu"
                .parse()
                .map_err(|error| anyhow::anyhow!("Failed to parse test target: {error}"))?;
            let static_target = static_musl_release_target_for_host(
                host.operating_system,
                host.architecture,
                host.environment,
            )
            .context("Missing static musl target")?;
            let working_uv =
                format!("#!/bin/sh\nprintf 'uv {DEFAULT_UV_VERSION}\\n'\n").into_bytes();

            let mut files = HashMap::new();
            add_release(
                &mut files,
                &host.to_string(),
                uv_archive(b"#!/definitely/missing/prek-uv-interpreter\n")?,
            );
            add_release(&mut files, static_target, uv_archive(&working_uv)?);
            let (base_url, server) = serve_files(files).await?;

            let temp = tempfile::tempdir()?;
            let store = Store::init_at(temp.path().join("store"))?;
            let target = temp.path().join("target");
            let source = InstallSource::Astral;
            let result = source
                .install_from_release_archive(&store, &target, &base_url, &host)
                .await;
            server.abort();
            result?;

            let installed = target.join("uv").with_extension(EXE_EXTENSION);
            assert_eq!(fs_err::read(installed)?, working_uv);
            Ok(())
        }
    }

    #[test]
    fn missing_download_does_not_use_static_musl_fallback() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let uv = temp.path().join("missing-uv");
        let error = validate_uv_binary(&uv).unwrap_err();

        assert!(!should_use_static_musl_fallback(&error, &uv));
        Ok(())
    }

    #[tokio::test]
    async fn replace_uv_binary_overwrites_existing_file() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source-uv");
        let target_dir = temp.path().join("tools").join("uv");
        let target_path = target_dir.join("uv").with_extension(EXE_EXTENSION);

        fs_err::create_dir_all(&target_dir)?;
        fs_err::write(&source, b"new")?;
        fs_err::write(&target_path, b"old")?;

        replace_uv_binary(&source, &target_path).await?;

        assert!(!source.exists());
        assert_eq!(fs_err::read(&target_path)?, b"new");

        Ok(())
    }

    #[tokio::test]
    async fn replace_uv_binary_recreates_missing_parent_dir() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("source-uv");
        let target_dir = temp.path().join("tools").join("uv");
        let target_path = target_dir.join("uv").with_extension(EXE_EXTENSION);

        fs_err::create_dir_all(&target_dir)?;
        fs_err::write(&target_path, b"old")?;
        fs_err::remove_dir_all(&target_dir)?;
        fs_err::write(&source, b"new")?;

        replace_uv_binary(&source, &target_path).await?;

        assert!(target_dir.exists());
        assert_eq!(fs_err::read(&target_path)?, b"new");

        Ok(())
    }
}
