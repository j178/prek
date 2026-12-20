use std::fmt;
use std::path::Path;
use std::slice;

use prek_identify::{TagSet, tags};
use serde::de::{self, MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer};

use super::FilePattern;

/// A path and its tags must satisfy every condition in the same rule.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(extend("minProperties" = 1)))]
pub(crate) struct FileRule {
    /// The pattern of files to run on.
    pub files: Option<Box<FilePattern>>,
    /// List of file types to run on (AND).
    /// Default is `[file]`, which matches all files.
    pub types: Option<TagSet>,
    /// List of file types to run on (OR).
    /// Default is `[]`.
    pub types_or: Option<TagSet>,
}

impl FileRule {
    pub(super) fn is_empty(&self) -> bool {
        self.files.is_none() && self.types.is_none() && self.types_or.is_none()
    }

    fn update(&mut self, other: &Self) {
        if other.files.is_some() {
            self.files.clone_from(&other.files);
        }
        if other.types.is_some() {
            self.types = other.types;
        }
        if other.types_or.is_some() {
            self.types_or = other.types_or;
        }
    }

    fn matches(&self, path: &Path, tags: &TagSet) -> bool {
        self.types.as_ref().is_none_or(|all| all.is_subset(tags))
            && self
                .types_or
                .as_ref()
                .is_none_or(|any| any.is_empty() || !any.is_disjoint(tags))
            && self
                .files
                .as_ref()
                .is_none_or(|pattern| pattern.is_match(path))
    }
}

/// Flat fields override the corresponding fields of the hook definition. A list
/// replaces its positive rules unless it explicitly includes `default`.
#[derive(Debug, Clone)]
pub(crate) enum FileRules {
    Single(FileRule),
    Any(Vec<FileRule>),
    Extend(Vec<FileRule>),
}

impl Default for FileRules {
    fn default() -> Self {
        Self::Single(FileRule::default())
    }
}

impl FileRules {
    pub fn files(files: FilePattern) -> Self {
        Self::Single(FileRule {
            files: Some(Box::new(files)),
            ..FileRule::default()
        })
    }

    pub fn types(types: TagSet) -> Self {
        Self::Single(FileRule {
            types: Some(types),
            ..FileRule::default()
        })
    }

    pub(super) fn update(&mut self, other: &Self) {
        match other {
            Self::Single(rule) if rule.is_empty() => {}
            Self::Single(rule) => {
                // Keep field-by-field overrides even when a manifest defines several rules.
                for base in self.rules_mut() {
                    base.update(rule);
                }
            }
            Self::Any(_) => self.clone_from(other),
            Self::Extend(extra) if extra.is_empty() => {}
            Self::Extend(extra) => match self {
                Self::Single(base) => {
                    let mut rules = Vec::with_capacity(1 + extra.len());
                    rules.push(std::mem::take(base));
                    rules.extend_from_slice(extra);
                    *self = Self::Any(rules);
                }
                Self::Any(rules) | Self::Extend(rules) => rules.extend_from_slice(extra),
            },
        }
    }

    fn rules_mut(&mut self) -> &mut [FileRule] {
        match self {
            Self::Single(rule) => slice::from_mut(rule),
            Self::Any(rules) | Self::Extend(rules) => rules,
        }
    }

    fn rules(&self) -> &[FileRule] {
        match self {
            Self::Single(rule) => slice::from_ref(rule),
            Self::Any(rules) | Self::Extend(rules) => rules,
        }
    }

    pub fn apply_defaults(&mut self) {
        for rule in self.rules_mut() {
            rule.types.get_or_insert(tags::TAG_SET_FILE);
        }
    }

    pub fn required_tags(&self) -> TagSet {
        let mut required = TagSet::default();
        for rule in self.rules() {
            if let Some(types) = &rule.types {
                required |= types;
            }
            if let Some(types_or) = &rule.types_or {
                required |= types_or;
            }
        }
        required
    }

    pub fn matches(&self, path: &Path, tags: &TagSet) -> bool {
        self.rules().iter().any(|rule| rule.matches(path, tags))
    }
}

pub(super) fn deserialize_match_any<'de, D>(deserializer: D) -> Result<Option<FileRules>, D::Error>
where
    D: Deserializer<'de>,
{
    let items = Vec::<MatchItem>::deserialize(deserializer)?;
    if items.is_empty() {
        return Err(de::Error::custom("`match_any` cannot be empty"));
    }

    let mut inherit = false;
    let mut rules = Vec::with_capacity(items.len());
    for item in items {
        match item {
            MatchItem::Default => inherit = true,
            MatchItem::Rule(rule) => rules.push(rule),
        }
    }
    if inherit {
        Ok(Some(FileRules::Extend(rules)))
    } else {
        Ok(Some(FileRules::Any(rules)))
    }
}

enum MatchItem {
    Default,
    Rule(FileRule),
}

// Dispatch on the input shape so errors in a pattern or tag retain their source location.
impl<'de> Deserialize<'de> for MatchItem {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ItemVisitor;

        impl<'de> Visitor<'de> for ItemVisitor {
            type Value = MatchItem;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("`default` or a rule with `files`, `types`, or `types_or`")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                match value {
                    "default" => Ok(MatchItem::Default),
                    _ => Err(E::invalid_value(de::Unexpected::Str(value), &self)),
                }
            }

            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                let mut rule = FileRule::deserialize(MapAccessDeserializer::new(map))?;
                if rule.is_empty() {
                    return Err(de::Error::custom(
                        "a `match_any` rule must specify `files`, `types`, or `types_or`",
                    ));
                }
                // A list item is self-contained, even when check-useless-excludes
                // inspects the project config without loading a remote manifest.
                rule.types.get_or_insert(tags::TAG_SET_FILE);
                Ok(MatchItem::Rule(rule))
            }
        }

        deserializer.deserialize_any(ItemVisitor)
    }
}
