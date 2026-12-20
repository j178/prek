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
    Docker(DockerOptions),
    DockerImage(DockerOptions),
    Rust(RustOptions),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub(crate) struct DockerOptions {
    /// Pass `--init` to the container runtime. Defaults to true.
    #[serde(default, deserialize_with = "deserialize_init")]
    init: Option<bool>,
}

fn deserialize_init<'de, D: Deserializer<'de>>(de: D) -> Result<Option<bool>, D::Error> {
    bool::deserialize(de).map(Some)
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub(crate) struct RustOptions {
    /// Cargo package to install from the hook repository. Defaults to looking up the entry binary.
    #[serde(
        default,
        deserialize_with = "deserialize_package",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "schemars", schemars(regex(pattern = r"^\S+$")))]
    package: Option<String>,
    /// Components required in the selected Rust toolchain.
    #[serde(
        default,
        deserialize_with = "deserialize_components",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(
        feature = "schemars",
        schemars(inner(regex(pattern = r"^[a-zA-Z0-9][a-zA-Z0-9_.-]*$")))
    )]
    components: Option<Vec<String>>,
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

fn deserialize_components<'de, D: Deserializer<'de>>(
    de: D,
) -> Result<Option<Vec<String>>, D::Error> {
    // Deserializing YAML directly into String also accepts numbers and booleans.
    let values = Vec::<serde_json::Value>::deserialize(de)?;
    let mut components = Vec::with_capacity(values.len());
    for value in values {
        let serde_json::Value::String(name) = value else {
            return Err(D::Error::custom("expected a Rust component name"));
        };
        if !name.starts_with(|ch: char| ch.is_ascii_alphanumeric())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(D::Error::custom(format!(
                "invalid Rust component name `{name}`"
            )));
        }
        components.push(name);
    }
    components.sort_unstable();
    components.dedup();
    Ok(Some(components))
}

impl LanguageSpec {
    pub(crate) fn kind(&self) -> Language {
        match self {
            Self::Name(language) => *language,
            Self::Options(LanguageOptions::Docker(_)) => Language::Docker,
            Self::Options(LanguageOptions::DockerImage(_)) => Language::DockerImage,
            Self::Options(LanguageOptions::Rust(_)) => Language::Rust,
        }
    }

    pub(crate) fn docker_init(&self) -> bool {
        match self {
            Self::Options(
                LanguageOptions::Docker(options) | LanguageOptions::DockerImage(options),
            ) => options.init.unwrap_or(true),
            _ => true,
        }
    }

    pub(crate) fn rust_package(&self) -> Option<&str> {
        match self {
            Self::Options(LanguageOptions::Rust(options)) => options.package.as_deref(),
            _ => None,
        }
    }

    pub(crate) fn rust_components(&self) -> &[String] {
        match self {
            Self::Options(LanguageOptions::Rust(options)) => {
                options.components.as_deref().unwrap_or_default()
            }
            _ => &[],
        }
    }

    /// Keep manifest options omitted by a project override of the same language.
    pub(crate) fn apply_override(&mut self, project: &Self) {
        match (self, project) {
            (current, Self::Name(language)) if current.kind() == *language => {}
            (
                Self::Options(LanguageOptions::Rust(base)),
                Self::Options(LanguageOptions::Rust(overrides)),
            ) => {
                if overrides.package.is_some() {
                    base.package.clone_from(&overrides.package);
                }
                if overrides.components.is_some() {
                    base.components.clone_from(&overrides.components);
                }
            }
            (current, project) => current.clone_from(project),
        }
    }

    pub(crate) fn is_satisfied_by(&self, installed: &Self) -> bool {
        if self.kind() != installed.kind() {
            return false;
        }
        match self.kind() {
            // The init process is selected at run time and does not affect the image.
            Language::Docker | Language::DockerImage => true,
            Language::Rust => {
                self.rust_package() == installed.rust_package()
                    && self
                        .rust_components()
                        .iter()
                        .all(|name| installed.rust_components().contains(name))
            }
            _ => self == installed,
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
                Ok(match options {
                    LanguageOptions::Docker(DockerOptions { init: None }) => {
                        Language::Docker.into()
                    }
                    LanguageOptions::DockerImage(DockerOptions { init: None }) => {
                        Language::DockerImage.into()
                    }
                    LanguageOptions::Rust(RustOptions {
                        package: None,
                        components: None,
                    }) => Language::Rust.into(),
                    options => LanguageSpec::Options(options),
                })
            }
        }

        deserializer.deserialize_any(LanguageVisitor)
    }
}
