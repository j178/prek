use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Context, Result};
use itertools::Itertools;
use regex::Regex;

use crate::config::parse_project_toml;
use crate::fs::Simplified;
use crate::yaml::serialize_yaml_scalar;

use super::{FrozenCommentSite, FrozenRef, Revision};

static FROZEN_REF_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"#\s*frozen:\s*([^\s#]+)").expect("frozen ref regex must be valid")
});

static YAML_REV_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s+rev:\s*['"]?[^\s#]+.*$"#).expect("YAML rev line regex must be valid")
});

static YAML_REV_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^(\s+)rev:(\s*)(['"]?)([^\s#]+)(.*)(\r?\n)$"#)
        .expect("YAML rev regex must be valid")
});

fn parse_frozen_ref(line: &str, line_number: usize, comment_start: usize) -> FrozenRef {
    let Some(captures) = FROZEN_REF_RE.captures_at(line, comment_start) else {
        return FrozenRef {
            line_number,
            current_frozen: None,
            site: None,
        };
    };
    let frozen_match = captures.get(1).expect("capture group 1 must exist");
    FrozenRef {
        line_number,
        current_frozen: Some(frozen_match.as_str().to_string()),
        site: Some(FrozenCommentSite {
            line_number,
            source_line: line.to_string(),
            span: frozen_match.start()..frozen_match.end(),
        }),
    }
}

pub(super) fn read_frozen_refs(path: &Path) -> Result<Vec<FrozenRef>> {
    let content = fs_err::read_to_string(path)?;

    match path.extension() {
        Some(ext) if ext.eq_ignore_ascii_case("toml") => {
            let line_starts = std::iter::once(0)
                .chain(content.match_indices('\n').map(|(pos, _)| pos + 1))
                .collect::<Vec<_>>();
            Ok(toml_revisions(path, &content)?
                .into_iter()
                .map(|rev| {
                    let line_number = line_starts.partition_point(|&start| start <= rev.value.end);
                    let start = line_starts[line_number - 1];
                    let line = &content[start..rev.value.end + rev.suffix.len()];
                    let comment_start = if rev.suffix.trim_start().starts_with('#') {
                        rev.value.end - start
                    } else {
                        line.len()
                    };
                    parse_frozen_ref(line, line_number, comment_start)
                })
                .collect())
        }
        _ => Ok(content
            .lines()
            .enumerate()
            .filter(|(_, line)| YAML_REV_LINE_RE.is_match(line))
            .map(|(index, line)| parse_frozen_ref(line, index + 1, 0))
            .collect()),
    }
}

fn inline_comment_spacing(comment: &str) -> Option<&str> {
    let comment_index = comment.find('#')?;
    let (spacing, _) = comment.split_at(comment_index);
    spacing.chars().all(char::is_whitespace).then_some(spacing)
}

/// Rewrites one config file with the resolved revisions for its remote repos.
pub(super) async fn write_new_config(path: &Path, revisions: &[Option<Revision>]) -> Result<()> {
    let content = fs_err::tokio::read_to_string(path).await?;
    let new_content = match path.extension() {
        Some(ext) if ext.eq_ignore_ascii_case("toml") => {
            render_updated_toml_config(path, &content, revisions)?
        }
        _ => render_updated_yaml_config(path, &content, revisions)?,
    };

    fs_err::tokio::write(path, new_content)
        .await
        .with_context(|| {
            format!(
                "Failed to write updated config file `{}`",
                path.user_display()
            )
        })?;

    Ok(())
}

struct TomlRevision<'a> {
    value: Range<usize>,
    /// Text after the value up to the end of its line, excluding the line ending.
    suffix: &'a str,
}

fn toml_revisions<'a>(path: &Path, content: &'a str) -> Result<Vec<TomlRevision<'a>>> {
    let config = parse_project_toml(path, content)?;
    let repos = config
        .get_ref()
        .get("repos")
        .and_then(|v| v.get_ref().as_array())
        .with_context(|| format!("Missing `repos` array in `{}`", path.user_display()))?;
    let mut remote_repos = Vec::new();
    for repo in repos {
        let repo = repo.get_ref();
        let name = repo.get("repo").and_then(|v| v.get_ref().as_str());
        if matches!(name, Some("local" | "meta" | "builtin")) {
            continue;
        }
        let value = repo
            .get("rev")
            .with_context(|| {
                format!(
                    "Found remote repo without `rev` in `{}`",
                    path.user_display()
                )
            })?
            .span();
        let suffix = content[value.end..].lines().next().unwrap_or_default();
        remote_repos.push(TomlRevision { value, suffix });
    }
    Ok(remote_repos)
}

/// Replace just the revision values and their frozen comments. Re-serializing a shared
/// manifest could change the formatting or ordering of another tool's settings.
pub(super) fn render_updated_toml_config(
    path: &Path,
    content: &str,
    revisions: &[Option<Revision>],
) -> Result<String> {
    let remote_repos = toml_revisions(path, content)?;
    if remote_repos.len() != revisions.len() {
        anyhow::bail!(
            "Found {} remote repos in `{}` but expected {}, file content may have changed",
            remote_repos.len(),
            path.user_display(),
            revisions.len()
        );
    }

    let mut output = String::with_capacity(content.len());
    let mut last_end = 0;
    for (rev, revision) in remote_repos.into_iter().zip_eq(revisions) {
        let Some(revision) = revision else {
            continue;
        };

        output.push_str(&content[last_end..rev.value.start]);
        output.push_str(&toml_edit::Value::from(revision.rev.as_str()).to_string());
        last_end = rev.value.end;
        if let Some(frozen) = &revision.frozen {
            if !rev.suffix.trim().is_empty() && !rev.suffix.trim_start().starts_with('#') {
                anyhow::bail!(
                    "Put `rev` on its own line in `{}` to add a frozen comment",
                    path.user_display()
                );
            }
            output.push_str(inline_comment_spacing(rev.suffix).unwrap_or("  "));
            output.push_str("# frozen: ");
            output.push_str(frozen);
            last_end += rev.suffix.len();
        } else if rev.suffix.trim_start().starts_with("# frozen:") {
            last_end += rev.suffix.len();
        }
    }
    output.push_str(&content[last_end..]);
    Ok(output)
}

/// Updates `rev` values and `# frozen:` comments in a YAML config while preserving line layout.
pub(super) fn render_updated_yaml_config(
    path: &Path,
    content: &str,
    revisions: &[Option<Revision>],
) -> Result<String> {
    let mut lines = content
        .split_inclusive('\n')
        .map(ToString::to_string)
        .collect::<Vec<_>>();

    let rev_lines = lines
        .iter()
        .enumerate()
        .filter_map(|(line_no, line)| {
            if YAML_REV_RE.is_match(line) {
                Some(line_no)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();

    if rev_lines.len() != revisions.len() {
        anyhow::bail!(
            "Found {} `rev:` lines in `{}` but expected {}, file content may have changed",
            rev_lines.len(),
            path.user_display(),
            revisions.len()
        );
    }

    for (line_no, revision) in rev_lines.iter().zip_eq(revisions) {
        let Some(revision) = revision else {
            continue;
        };

        let caps = YAML_REV_RE
            .captures(&lines[*line_no])
            .context("Failed to capture rev line")?;

        let new_rev = serialize_yaml_scalar(&revision.rev, &caps[3])?;

        let comment = if let Some(frozen) = &revision.frozen {
            format!(
                "{}# frozen: {frozen}",
                inline_comment_spacing(&caps[5]).unwrap_or("  ")
            )
        } else if caps[5].trim_start().starts_with("# frozen:") {
            String::new()
        } else {
            caps[5].to_string()
        };

        lines[*line_no] = format!(
            "{}rev:{}{}{}{}",
            &caps[1], &caps[2], new_rev, comment, &caps[6]
        );
    }

    Ok(lines.join(""))
}

#[cfg(test)]
mod tests {
    use super::{render_updated_toml_config, render_updated_yaml_config};
    use crate::cli::update::Revision;
    use std::path::Path;

    #[test]
    fn test_render_updated_yaml_config_uses_default_spacing_for_new_frozen_comment() {
        let config = indoc::indoc! {r"
            repos:
              - repo: https://example.com/repo
                rev: v1.0.0
                hooks:
                  - id: test-hook
        "};

        let rendered = render_updated_yaml_config(
            Path::new(".pre-commit-config.yaml"),
            config,
            &[Some(Revision {
                rev: "abc123".to_string(),
                frozen: Some("v1.1.0".to_string()),
            })],
        )
        .unwrap();

        assert!(rendered.contains("rev: abc123  # frozen: v1.1.0\n"));
    }

    #[test]
    fn test_render_updated_yaml_config_preserves_existing_frozen_comment_spacing() {
        let config = indoc::indoc! {r"
            repos:
              - repo: https://example.com/repo
                rev: v1.0.0   # frozen: v1.0.0
                hooks:
                  - id: test-hook
        "};

        let rendered = render_updated_yaml_config(
            Path::new(".pre-commit-config.yaml"),
            config,
            &[Some(Revision {
                rev: "abc123".to_string(),
                frozen: Some("v1.1.0".to_string()),
            })],
        )
        .unwrap();

        assert!(rendered.contains("rev: abc123   # frozen: v1.1.0\n"));
    }

    #[test]
    fn test_render_updated_toml_config_preserves_existing_frozen_comment_spacing() {
        let config = indoc::indoc! {r#"
            [[repos]]
            repo = "https://example.com/repo"
            rev = "v1.0.0" # frozen: v1.0.0
            hooks = [{ id = "test-hook" }]
        "#};

        let rendered = render_updated_toml_config(
            Path::new("prek.toml"),
            config,
            &[Some(Revision {
                rev: "abc123".to_string(),
                frozen: Some("v1.1.0".to_string()),
            })],
        )
        .unwrap();

        assert!(rendered.contains(r#"rev = "abc123" # frozen: v1.1.0"#));
    }
}
