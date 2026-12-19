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
    let (minimum, upper) = requirement
        .captures_iter(explanation)
        .filter_map(|caps| {
            let minimum = minimum_version(&caps[1])?;
            if minimum <= *current || !request.matches(&minimum) {
                return None;
            }
            let upper = caps.get(2).map(|m| m.as_str());
            if let Some(upper) = upper
                && !upper.parse::<Comparator>().ok()?.matches(&minimum)
            {
                return None;
            }
            Some((minimum, upper))
        })
        .max_by(|a, b| a.0.cmp(&b.0))?;

    let mut range = format!(">={minimum}");
    if let Some(upper) = upper {
        range.push(',');
        range.push_str(upper);
    }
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

fn minimum_version(bound: &str) -> Option<Version> {
    let lower = bound.parse::<Comparator>().ok()?;
    let mut version = Version::new(
        lower.major,
        lower.minor.unwrap_or(0),
        lower.patch.unwrap_or(0),
    );
    // Python's >3.9 allows 3.9.1, whereas semver's >3.9 excludes all of 3.9.
    if lower.op == Op::Greater {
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
                >=3.10, <3.12, we can conclude that ...
                And because dep==3 requires Python >=3.13 and you require dep, ...
        "};
        let request = ">=3.8, <3.13".parse()?;
        let range = infer_version(stderr, &request, &Version::new(3, 8, 20))
            .context("expected a compatible Python range")?;
        assert!(!range.matches(&Version::new(3, 9, 9)));
        assert!(range.matches(&Version::new(3, 10, 0)));
        assert!(range.matches(&Version::new(3, 11, 1)));
        assert!(!range.matches(&Version::new(3, 12, 0)));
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
        assert!(!range.matches(&current));
        assert!(range.matches(&Version::new(3, 9, 1)));
        assert!(!range.matches(&Version::new(3, 10, 0)));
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
        assert!(
            infer_version(
                "Build failed: dep requires Python >=3.12",
                &PythonRequest::Any,
                &current
            )
            .is_none()
        );
        Ok(())
    }
}
