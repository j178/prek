use regex::Regex;
use semver::{Comparator, Op, Version};

use crate::languages::python::PythonRequest;
use crate::languages::version::{LanguageRequest, VersionRequest};
use crate::process;

pub(super) fn retry_request(
    error: &process::Error,
    request: &LanguageRequest,
    current: &Version,
) -> Option<LanguageRequest> {
    let process::Error::Status { error, .. } = error else {
        return None;
    };
    if error.status.code() != Some(1) {
        return None;
    }
    let stderr = String::from_utf8_lossy(&error.output.as_ref()?.stderr);
    let version = infer_version(&stderr, request.version(), current)?;
    let mut retry = request.clone();
    retry.set_version(VersionRequest::Python(version));
    Some(retry)
}

fn infer_version(
    stderr: &str,
    request: &PythonRequest,
    current: &Version,
) -> Option<PythonRequest> {
    // uv prints a resolver explanation even in JSON mode. Local packages and index
    // packages use different wording, and older uv releases wrap the explanation.
    let (_, explanation) = stderr.split_once("No solution found when resolving dependencies")?;
    let requirement = Regex::new(
        r"\b(?:requires?|does\s+not\s+satisfy)\s+Python\s*(>=?[0-9.]+)(?:,\s*(<=?[0-9.]+))?(?:,?\s|$)",
    )
    .ok()?;

    // A conflict can list several package versions. Prefer the strongest lower
    // bound that still fits the hook's request.
    let bounds = requirement
        .captures_iter(explanation)
        .filter_map(|caps| {
            let start = release_boundary(&caps[1])?;
            let end = match caps.get(2) {
                Some(upper) => Some(release_boundary(upper.as_str())?),
                None => None,
            };
            Some(PythonBounds { start, end })
        })
        .filter(|b| b.start > *current && request.permits(&b.start))
        .filter(|b| b.end.as_ref().is_none_or(|end| b.start < *end))
        .max_by(|a, b| a.start.cmp(&b.start))?;

    let range = match bounds.end {
        Some(end) => format!(">={},<{end}", bounds.start),
        None => format!(">={}", bounds.start),
    };
    let range = match request {
        PythonRequest::Any => range,
        PythonRequest::Major(major) => format!("{range},<{}", major.checked_add(1)?),
        PythonRequest::MajorMinor(major, minor) => {
            format!("{range},<{major}.{}", minor.checked_add(1)?)
        }
        PythonRequest::MajorMinorPatch(..) => return None,
        PythonRequest::Range(_, raw) => format!("{range},{raw}"),
    };
    range.parse().ok()
}

/// A single dependency's Python requirement as a half-open range of releases.
struct PythonBounds {
    start: Version,
    end: Option<Version>,
}

fn release_boundary(bound: &str) -> Option<Version> {
    let bound = bound.parse::<Comparator>().ok()?;
    let mut version = Version::new(
        bound.major,
        bound.minor.unwrap_or(0),
        bound.patch.unwrap_or(0),
    );
    // Python treats 3.9 as 3.9.0. Both >3.9 and <=3.9 split releases at 3.9.1.
    if matches!(bound.op, Op::Greater | Op::LessEq) {
        version.patch = version.patch.checked_add(1)?;
    }
    Some(version)
}

#[cfg(test)]
mod tests {
    use anyhow::Context;

    use super::*;

    /// A wrapped uv diagnostic can list several releases. Keep the strongest
    /// compatible bound and respect both the hook's and the package's limits.
    #[test]
    fn wrapped_requirements() -> anyhow::Result<()> {
        let stderr = indoc::indoc! {"
            × No solution found when resolving dependencies:
            ╰─▶ Because dep==1 requires Python >=3.9, we can conclude that ...
                And because dep==2 requires Python
                >=3.10, <=3.12, we can conclude that ...
                And because dep==3 requires Python >=3.13 and you require dep, ...
        "};
        let request = ">=3.8, <3.13".parse()?;
        let range = infer_version(stderr, &request, &Version::new(3, 8, 20))
            .context("expected a compatible Python range")?;
        assert!(!range.permits(&Version::new(3, 9, 9)));
        assert!(range.permits(&Version::new(3, 10, 0)));
        assert!(range.permits(&Version::new(3, 12, 0)));
        assert!(!range.permits(&Version::new(3, 12, 1)));
        Ok(())
    }

    /// A minor pin allows patch upgrades, but an exact pin never does.
    #[test]
    fn patch_upgrade() -> anyhow::Result<()> {
        let stderr = indoc::indoc! {"
            error: No solution found when resolving dependencies
              cause: Because the current Python version (3.9.0) does not satisfy Python>3.9 and ...
        "};
        let current = Version::new(3, 9, 0);
        let range = infer_version(stderr, &"python3.9".parse()?, &current)
            .context("expected a patch upgrade")?;
        assert!(!range.permits(&current));
        assert!(range.permits(&Version::new(3, 9, 1)));
        assert!(!range.permits(&Version::new(3, 10, 0)));
        assert!(infer_version(stderr, &"3.9.0".parse()?, &current).is_none());
        Ok(())
    }

    /// Preserve the original error if another interpreter cannot fix it.
    #[test]
    fn no_compatible_upgrade() -> anyhow::Result<()> {
        let current = Version::new(3, 11, 1);
        let stderr = "No solution found when resolving dependencies\nBecause dep requires Python >=3.12 and ...";
        assert!(infer_version(stderr, &"python3.11".parse()?, &current).is_none());
        assert!(infer_version(stderr, &"<3.12".parse()?, &current).is_none());
        assert!(infer_version(stderr, &PythonRequest::Any, &Version::new(3, 12, 1)).is_none());
        let build_error = "Build failed: dep requires Python >=3.12";
        assert!(infer_version(build_error, &PythonRequest::Any, &current).is_none());
        Ok(())
    }
}
