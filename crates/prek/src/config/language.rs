use std::fmt;

use serde::de::value::MapAccessDeserializer;
use serde::de::{Error as _, IgnoredAny, IntoDeserializer, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(
    Debug,
    Copy,
    Clone,
    PartialEq,
    Eq,
    Hash,
    Deserialize,
    Serialize,
    clap::ValueEnum,
    strum::AsRefStr,
    strum::Display,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub enum Language {
    Bun,
    Conda,
    Coursier,
    Dart,
    Deno,
    Docker,
    DockerImage,
    Dotnet,
    Fail,
    Golang,
    Haskell,
    Julia,
    Lua,
    Mise,
    Node,
    Perl,
    Php,
    Pygrep,
    Python,
    R,
    Ruby,
    Rust,
    #[serde(alias = "unsupported_script")]
    Script,
    Swift,
    #[serde(alias = "unsupported")]
    System,
}

/// A hook can select a language by name or configure one backend by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub(crate) enum LanguageSpec {
    Name(Language),
    Options(LanguageOptions),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub(crate) enum LanguageOptions {
    Rust {
        /// Cargo package to install from the hook repository. Defaults to looking up the entry binary.
        #[serde(default, deserialize_with = "deserialize_package")]
        #[cfg_attr(feature = "schemars", schemars(regex(pattern = r"^\S+$")))]
        package: Option<String>,
    },
}

fn deserialize_package<'de, D: Deserializer<'de>>(de: D) -> Result<Option<String>, D::Error> {
    let name = String::deserialize(de)?;
    if name.is_empty() || name.contains(char::is_whitespace) {
        return Err(D::Error::custom(
            "expected a non-empty Cargo package name without whitespace",
        ));
    }
    Ok(Some(name))
}

impl LanguageSpec {
    pub(crate) fn kind(&self) -> Language {
        match self {
            Self::Name(language) => *language,
            Self::Options(LanguageOptions::Rust { .. }) => Language::Rust,
        }
    }
}

impl From<Language> for LanguageSpec {
    fn from(language: Language) -> Self {
        Self::Name(language)
    }
}

// Dispatch on the input shape so an invalid option retains its source location.
// An untagged derive would discard the error from the matching variant.
impl<'de> Deserialize<'de> for LanguageSpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LanguageVisitor;

        impl<'de> Visitor<'de> for LanguageVisitor {
            type Value = LanguageSpec;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a language name or a mapping with options for one language")
            }

            fn visit_str<E: serde::de::Error>(self, name: &str) -> Result<Self::Value, E> {
                Language::deserialize(name.into_deserializer()).map(LanguageSpec::Name)
            }

            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let options = LanguageOptions::deserialize(MapAccessDeserializer::new(&mut map))?;
                if map.next_key::<IgnoredAny>()?.is_some() {
                    return Err(M::Error::custom("expected exactly one language"));
                }
                // Empty options must inherit the same settings and reuse the same
                // environment as the bare language name.
                if let LanguageOptions::Rust { package: None } = options {
                    return Ok(LanguageSpec::Name(Language::Rust));
                }
                Ok(LanguageSpec::Options(options))
            }
        }

        deserializer.deserialize_any(LanguageVisitor)
    }
}
