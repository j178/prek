use std::fmt;
use std::path::Path;
use std::slice;

use prek_identify::{TagSet, tags};
use serde::de::{
    self, DeserializeSeed, MapAccess, SeqAccess, Visitor, value::MapAccessDeserializer,
};
use serde::{Deserialize, Deserializer};

use super::FilePattern;

/// A path and its tags must satisfy every condition in the same rule.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(extend("anyOf" = [
    {"required": ["files"]},
    {"required": ["types"], "properties": {"types": {"minItems": 1}}},
    {"required": ["types_or"], "properties": {"types_or": {"minItems": 1}}}
])))]
pub(crate) struct FileRule {
    files: Option<FilePattern>,
    types: Option<TagSet>,
    #[serde(default)]
    types_or: TagSet,
}

impl FileRule {
    fn types(&self) -> &TagSet {
        self.types.as_ref().unwrap_or(&tags::TAG_SET_FILE)
    }

    fn matches(&self, path: &Path, tags: &TagSet) -> bool {
        self.types().is_subset(tags)
            && (self.types_or.is_empty() || !self.types_or.is_disjoint(tags))
            && self
                .files
                .as_ref()
                .is_none_or(|pattern| pattern.is_match(path))
    }
}

/// Resolved rules. The common single-rule case needs no list allocation.
#[derive(Debug, Clone)]
pub(crate) enum FileRules {
    Single(FileRule),
    Any(Vec<FileRule>),
}

impl FileRules {
    pub fn new(
        files: Option<FilePattern>,
        types: Option<TagSet>,
        types_or: Option<TagSet>,
        match_any: Option<MatchAny>,
    ) -> Self {
        let base = FileRule {
            files,
            types,
            types_or: types_or.unwrap_or_default(),
        };
        let Some(mut selection) = match_any else {
            return Self::Single(base);
        };
        if selection.include_default {
            selection.rules.push(base);
        }
        Self::Any(selection.rules)
    }

    fn rules(&self) -> &[FileRule] {
        match self {
            Self::Single(rule) => slice::from_ref(rule),
            Self::Any(rules) => rules,
        }
    }

    pub fn required_tags(&self) -> TagSet {
        let mut required = TagSet::default();
        for rule in self.rules() {
            required |= rule.types();
            required |= &rule.types_or;
        }
        required
    }

    pub fn matches(&self, path: &Path, tags: &TagSet) -> bool {
        self.rules().iter().any(|rule| rule.matches(path, tags))
    }
}

/// Only a project can ask to include the original hook rule.
#[derive(Debug, Clone)]
pub(crate) struct MatchAny {
    pub include_default: bool,
    rules: Vec<FileRule>,
}

pub(super) fn deserialize_match_any<'de, D>(deserializer: D) -> Result<Option<MatchAny>, D::Error>
where
    D: Deserializer<'de>,
{
    struct RulesVisitor;

    impl<'de> Visitor<'de> for RulesVisitor {
        type Value = MatchAny;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a non-empty list of file matching rules")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<MatchAny, A::Error> {
            let mut selection = MatchAny {
                include_default: false,
                rules: Vec::with_capacity(seq.size_hint().unwrap_or_default()),
            };
            while seq.next_element_seed(&mut selection)?.is_some() {}
            if selection.rules.is_empty() && !selection.include_default {
                return Err(de::Error::custom("`match_any` cannot be empty"));
            }
            Ok(selection)
        }
    }

    deserializer.deserialize_seq(RulesVisitor).map(Some)
}

// Decode directly into the rule list so pattern and tag errors retain their source location.
impl<'de> DeserializeSeed<'de> for &mut MatchAny {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for &mut MatchAny {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("`default` or a rule with `files`, `types`, or `types_or`")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<(), E> {
        if value != "default" {
            return Err(E::invalid_value(de::Unexpected::Str(value), &self));
        }
        self.include_default = true;
        Ok(())
    }

    fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<(), M::Error> {
        let rule = FileRule::deserialize(MapAccessDeserializer::new(map))?;
        if rule.files.is_none()
            && rule.types.as_ref().is_none_or(TagSet::is_empty)
            && rule.types_or.is_empty()
        {
            return Err(de::Error::custom(
                "a `match_any` rule must specify `files` or at least one type tag",
            ));
        }
        self.rules.push(rule);
        Ok(())
    }
}
