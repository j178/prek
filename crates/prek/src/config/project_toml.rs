use std::path::Path;

use itertools::Itertools;
use prek_consts::{CARGO_TOML, PYPROJECT_TOML};
use toml::Spanned;
use toml::de::{DeTable, DeValue};

use super::Error;
use crate::fs::Simplified;

fn manifest_sections(path: &Path) -> Option<&'static [&'static str]> {
    let name = path.file_name()?;
    if name.eq_ignore_ascii_case(PYPROJECT_TOML) {
        Some(&["tool.prek"])
    } else if name.eq_ignore_ascii_case(CARGO_TOML) {
        Some(&["package.metadata.prek", "workspace.metadata.prek"])
    } else {
        None
    }
}

fn take_section<'a>(mut document: DeTable<'a>, sections: &[&str]) -> Option<Spanned<DeValue<'a>>> {
    sections.iter().find_map(|section| {
        let (parents, key) = section.rsplit_once('.')?;
        let mut table = &mut document;
        for parent in parents.split('.') {
            let DeValue::Table(child) = table.get_mut(parent)?.get_mut() else {
                return None;
            };
            table = child;
        }
        table.remove(key)
    })
}

/// Dedicated configs always qualify. A language manifest must contain a prek section,
/// even if the settings inside that section are invalid.
pub(crate) fn has_project_config(path: &Path) -> std::io::Result<bool> {
    let Some(sections) = manifest_sections(path) else {
        return Ok(true);
    };
    let content = fs_err::read_to_string(path)?;
    // Recover the table names so a syntax error in an opted-in manifest is reported on load.
    let (document, _) = DeTable::parse_recoverable(&content);
    Ok(take_section(document.into_inner(), sections).is_some())
}

/// Select the project settings and retain their byte offsets in the original document.
pub(crate) fn parse_project_toml<'a>(
    path: &Path,
    content: &'a str,
) -> Result<Spanned<DeValue<'a>>, Error> {
    let document = DeTable::parse(content)
        .map_err(|e| Error::Toml(path.user_display().to_string(), Box::new(e)))?;
    if let Some(sections) = manifest_sections(path) {
        take_section(document.into_inner(), sections).ok_or_else(|| Error::MissingSection {
            path: path.user_display().to_string(),
            expected: sections
                .iter()
                .map(|section| format!("`[{section}]`"))
                .join(" or "),
        })
    } else {
        Ok(Spanned::new(
            document.span(),
            DeValue::Table(document.into_inner()),
        ))
    }
}
