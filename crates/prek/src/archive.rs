// MIT License
//
// Copyright (c) 2023 Astral Software Inc.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
use std::io::{self, BufReader, Read, Seek};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use flate2::bufread::GzDecoder;
use tracing::{debug, warn};

use crate::fs::PathClean;

const BUFFER_SIZE: usize = 128 * 1024;

enum ArchiveFormat {
    Zip,
    TarGz,
}

impl ArchiveFormat {
    fn from_path(path: &Path) -> Result<Self> {
        let is_tar = path
            .file_stem()
            .and_then(|stem| Path::new(stem).extension())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tar"));
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("zip" | "whl") => Ok(Self::Zip),
            Some("tgz") => Ok(Self::TarGz),
            Some("gz") if is_tar => Ok(Self::TarGz),
            _ => bail!("Unsupported archive type: {}", path.display()),
        }
    }
}

/// Extract a downloaded archive and return its only top-level entry, or the
/// containing directory if there are several.
pub(crate) fn extract_archive(path: &Path) -> Result<PathBuf> {
    let format = ArchiveFormat::from_path(path)?;
    let target = path.with_file_name("extract");

    debug!(path = %path.display(), "Extracting archive");
    let reader = BufReader::with_capacity(BUFFER_SIZE, fs_err::File::open(path)?);
    fs_err::create_dir(&target)?;
    match format {
        ArchiveFormat::Zip => unzip(reader, &target)?,
        ArchiveFormat::TarGz => untar(GzDecoder::new(reader), &target)?,
    }

    let mut entries = fs_err::read_dir(&target)?;
    let first = entries.next().transpose()?.context("Archive is empty")?;
    let extracted = if entries.next().transpose()?.is_some() {
        target
    } else {
        first.path()
    };
    debug!(target = %extracted.display(), "Extracted archive");
    Ok(extracted)
}

fn unzip(reader: impl Read + Seek, target: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(reader)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name()?;
        // enclosed_name can strip a leading root. Skip those entries entirely.
        let relative = entry
            .enclosed_name()
            .filter(|_| !is_rooted(Path::new(name.as_ref())));
        let Some(relative) = relative else {
            warn!("Skipping unsafe file name: {name}");
            continue;
        };

        let path = target.join(relative);
        if entry.is_dir() {
            fs_err::create_dir_all(path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs_err::create_dir_all(parent)?;
        }
        // Toolchain ZIPs have historically extracted symlink entries as plain files.
        let mut file = fs_err::File::create(&path)?;
        let mut contents = BufReader::with_capacity(BUFFER_SIZE, &mut entry);
        io::copy(&mut contents, &mut file)?;
        #[cfg(unix)]
        if entry.system() == zip::System::Unix {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(
                entry.external_attributes() >> 16,
            ))?;
        }
    }
    Ok(())
}

fn untar(reader: impl Read, target: &Path) -> Result<()> {
    let mut archive = tar::Archive::new(reader);
    archive.set_preserve_permissions(true);
    archive.set_preserve_mtime(true);
    let root = fs_err::canonicalize(target)?;
    let mut directories = Vec::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            directories.push(entry);
            continue;
        }

        let is_link = kind.is_symlink() || kind.is_hard_link();
        if is_link {
            let link = entry.link_name()?.context("Missing tar link target")?;
            if is_rooted(&link) {
                bail!("Tar link target `{}` is absolute", link.display());
            }
        }
        // tar confines writes but allows external links. Check every new link
        // before a later entry or the installer can use it.
        let unpacked = entry.unpack_in(&root)?;
        if is_link && unpacked {
            // unpack_in strips root and prefix components and skips names containing '..'.
            let name: PathBuf = entry
                .path()?
                .components()
                .filter(|part| matches!(part, Component::Normal(_)))
                .collect();
            let path = root.join(name);
            // A hard link can also refer to a symlink inode at a different depth.
            let metadata = fs_err::symlink_metadata(&path)?;
            if metadata.is_symlink() {
                confine_tar_symlink(&root, &path, &metadata)?;
            }
        }
    }

    // Match tar::Archive::unpack: apply restrictive directory modes after their children.
    directories.sort_by(|a, b| b.path_bytes().cmp(&a.path_bytes()));
    for mut directory in directories {
        directory.unpack_in(&root)?;
    }
    Ok(())
}

fn is_rooted(path: &Path) -> bool {
    matches!(
        path.components().next(),
        Some(Component::RootDir | Component::Prefix(_))
    )
}

fn confine_tar_symlink(root: &Path, path: &Path, metadata: &std::fs::Metadata) -> Result<()> {
    let link = fs_err::read_link(path)?;
    let normalized = link.clean();
    let parent = fs_err::canonicalize(path.parent().context("Missing tar link parent")?)?;
    let parent = parent
        .strip_prefix(root)
        .context("Tar link parent is outside the archive")?;
    if is_rooted(&normalized) || parent.join(&normalized).clean().starts_with("..") {
        bail!(
            "Symlink `{}` points outside the archive: {}",
            path.display(),
            link.display()
        );
    }

    // Store the same normalized target we checked. Otherwise an intermediate
    // symlink can change the meaning of a later '..'. The target may not exist yet.
    if link.as_os_str() != normalized.as_os_str() {
        fs_err::remove_file(path)?;
        #[cfg(unix)]
        fs_err::os::unix::fs::symlink(&normalized, path)?;
        #[cfg(windows)]
        fs_err::os::windows::fs::symlink_file(&normalized, path)?;
        #[allow(deprecated, reason = "std::fs::set_times_nofollow requires Rust 1.99")]
        filetime::set_symlink_file_times(
            path,
            metadata.accessed()?.into(),
            metadata.modified()?.into(),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use anyhow::Result;
    use zip::write::SimpleFileOptions;

    #[test]
    fn extract_archive_rejects_unsupported_archive() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let archive = temp.path().join("archive.rar");
        fs_err::write(&archive, b"data")?;

        let err = super::extract_archive(&archive).unwrap_err();

        assert!(err.to_string().contains("Unsupported archive type"));
        Ok(())
    }

    /// The installer needs the wheel root and the executable mode of its script,
    /// even when the ZIP omits directory entries.
    #[test]
    fn extracts_nested_zip_executable_and_skips_unsafe_paths() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("tool.whl");
        let mut zip = zip::ZipWriter::new(fs_err::File::create(&path)?);
        let options = SimpleFileOptions::default().unix_permissions(0o751);
        zip.start_file("../ignored", options)?;
        zip.write_all(b"ignored")?;
        zip.start_file("tool.dist-info/METADATA", SimpleFileOptions::default())?;
        zip.write_all(b"Name: tool\n")?;
        zip.start_file("tool.data/scripts/tool", options)?;
        zip.write_all(b"executable")?;
        zip.finish()?;

        let root = super::extract_archive(&path)?;
        let tool = root.join("tool.data/scripts/tool");
        assert_eq!(fs_err::read(&tool)?, b"executable");
        assert!(!temp.path().join("ignored").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs_err::metadata(tool)?.permissions().mode() & 0o777, 0o751);
        }
        Ok(())
    }

    /// Runtime distributions use relative links to other archive members,
    /// including members that are absent or appear later in the archive.
    #[cfg(unix)]
    #[test]
    fn tar_links_must_stay_in_the_extraction_directory() -> Result<()> {
        use flate2::Compression;
        use flate2::write::GzEncoder;
        use std::path::Path;
        use std::time::{Duration, UNIX_EPOCH};

        const MTIME: u64 = 1_700_000_000;

        for (target, expected) in [
            ("../unused/../lib/tool", Some("../lib/tool")),
            ("../lib/missing", Some("../lib/missing")),
            ("../../../tool", None),
        ] {
            let temp = tempfile::tempdir()?;
            let path = temp.path().join("runtime.tar.gz");
            let mut tar = tar::Builder::new(GzEncoder::new(
                fs_err::File::create(&path)?,
                Compression::fast(),
            ));
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            header.set_mode(0o777);
            header.set_mtime(MTIME);
            tar.append_link(&mut header, "runtime/bin/tool", target)?;
            let mut file = tar::Header::new_gnu();
            file.set_size(4);
            file.set_mode(0o755);
            tar.append_data(&mut file, "runtime/lib/tool", &b"tool"[..])?;
            tar.into_inner()?.finish()?;

            let result = super::extract_archive(&path);
            if let Some(expected) = expected {
                let link = result?.join("bin/tool");
                assert_eq!(fs_err::read_link(&link)?, Path::new(expected));
                assert_eq!(
                    fs_err::symlink_metadata(&link)?.modified()?,
                    UNIX_EPOCH + Duration::from_secs(MTIME)
                );
                if expected == "../lib/tool" {
                    assert_eq!(fs_err::read(link)?, b"tool");
                }
            } else {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("outside the archive")
                );
            }
        }
        Ok(())
    }
}
