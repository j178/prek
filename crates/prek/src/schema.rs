use crate::config::{
    BuiltinHook, BuiltinRepo, FilePattern, FileRule, FileRules, LocalHook, LocalRepo, MetaHook,
    MetaRepo, PassFilenames, RemoteHook, RemoteRepo, Repo, Stage, Stages, StringOrList,
};
use std::borrow::Cow;

#[cfg(all(unix, test))]
fn strip_null_acceptance(schema: &mut schemars::Schema) {
    use serde_json::Value;

    let Some(obj) = schema.as_object_mut() else {
        return;
    };

    const ANNOTATION_KEYS: &[&str] = &["title", "description", "default", "examples"];

    // After stripping nullability, `default: null` is invalid for most schemas and can
    // trigger editor warnings. Treat it as "no default".
    if obj.get("default").is_some_and(Value::is_null) {
        obj.remove("default");
    }

    // Remove `null` from `type`.
    if let Some(ty) = obj.get_mut("type") {
        match ty {
            Value::String(s) if s == "null" => {
                *schema = schemars::json_schema!(false);
                return;
            }
            Value::Array(arr) => {
                arr.retain(|v| v != "null");
                match arr.len() {
                    0 => {
                        *schema = schemars::json_schema!(false);
                        return;
                    }
                    1 => {
                        if let Some(Value::String(single)) = arr.pop() {
                            *ty = Value::String(single);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    // Remove explicit `null` schemas from combinators.
    for key in ["anyOf", "oneOf", "allOf"] {
        let Some(Value::Array(arr)) = obj.get_mut(key) else {
            continue;
        };

        arr.retain(|sub| {
            let Some(sub_obj) = sub.as_object() else {
                return true;
            };

            match sub_obj.get("type") {
                Some(Value::String(s)) if s == "null" => false,
                Some(Value::Array(types)) if types.iter().all(|t| t == "null") => false,
                _ => true,
            }
        });

        if arr.is_empty() {
            *schema = schemars::json_schema!(false);
            return;
        }

        // If the combinator has only one subschema left, collapse it.
        if arr.len() == 1 {
            let only = arr[0].clone();

            // Preserve common annotations from the original wrapper schema.
            let mut annotations = Vec::new();
            for k in ANNOTATION_KEYS {
                if let Some(v) = obj.get(*k).cloned() {
                    if *k == "default" && v.is_null() {
                        continue;
                    }
                    annotations.push(((*k).to_string(), v));
                }
            }

            let Ok(only_schema) = serde_json::from_value::<schemars::Schema>(only) else {
                return;
            };

            *schema = only_schema;
            if let Some(new_obj) = schema.as_object_mut() {
                for (k, v) in annotations {
                    new_obj.entry(k).or_insert(v);
                }
            }

            return;
        }
    }

    // If a schema explicitly matches only `null`, block it.
    if obj.get("const").is_some_and(Value::is_null) {
        *schema = schemars::json_schema!(false);
        return;
    }
    if let Some(Value::Array(values)) = obj.get("enum") {
        if !values.is_empty() && values.iter().all(Value::is_null) {
            *schema = schemars::json_schema!(false);
        }
    }
}

impl schemars::JsonSchema for Stages {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Stages")
    }

    fn json_schema(generator: &mut schemars::generate::SchemaGenerator) -> schemars::Schema {
        let stage_schema = generator.subschema_for::<Stage>();
        schemars::json_schema!({
            "type": "array",
            "items": stage_schema,
            "uniqueItems": true,
        })
    }
}

impl schemars::JsonSchema for FilePattern {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("FilePattern")
    }

    fn json_schema(_gen: &mut schemars::generate::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A file pattern, either a regex or glob pattern(s).",
            "oneOf": [
                {
                    "type": "string",
                    "description": "A regular expression pattern.",
                },
                {
                    "type": "object",
                    "properties": {
                        "glob": {
                            "oneOf": [
                                {
                                    "type": "string",
                                    "description": "A glob pattern.",
                                },
                                {
                                    "type": "array",
                                    "items": {
                                        "type": "string",
                                    },
                                    "description": "A list of glob patterns.",
                                }
                            ]
                        }
                    },
                    "required": ["glob"],
                }
            ],
        })
    }
}

impl schemars::JsonSchema for FileRules {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("FileRules")
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        // The same fields are optional on a hook and form a closed, non-empty
        // object inside `match_any`.
        let mut schema = FileRule::json_schema(generator);
        schema.remove("minProperties");
        schema.remove("additionalProperties");
        schema.remove("description");
        schema.ensure_object()["properties"]["match_any"] = serde_json::json!({
            "description": "Match any of these rules. All conditions inside a rule must match.",
            "type": "array",
            "minItems": 1,
            "items": generator.subschema_for::<FileRule>(),
        });
        schema.insert("not".into(), serde_json::json!({
            "required": ["match_any"],
            "anyOf": [{"required": ["files"]}, {"required": ["types"]}, {"required": ["types_or"]}],
        }));
        schema
    }
}

/// Remote and predefined hooks can refer to their original matching rules.
pub(crate) fn allow_default_rule(schema: &mut schemars::Schema) {
    let items = &mut schema.ensure_object()["properties"]["match_any"]["items"];
    *items = serde_json::json!({
        "oneOf": [
            {"type": "string", "const": "default", "description": "Include the hook's original matching rules."},
            items.take()
        ]
    });
}

impl schemars::JsonSchema for StringOrList {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("StringOrList")
    }

    fn json_schema(_generator: &mut schemars::generate::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A configuration value that accepts either one string or a list of strings.",
            "anyOf": [
                { "type": "string" },
                {
                    "type": "array",
                    "items": { "type": "string" }
                }
            ]
        })
    }
}

impl schemars::JsonSchema for PassFilenames {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("PassFilenames")
    }

    fn json_schema(_gen: &mut schemars::generate::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "Whether to pass filenames to the hook. \
            `true` passes all matching filenames (default), \
            `false` passes none, and \
            a positive integer limits each invocation to at most that many filenames.",
            "oneOf": [
                {"type": "boolean"},
                {"type": "integer", "exclusiveMinimum": 0}
            ]
        })
    }
}

fn predefined_hook_schema(
    schema_gen: &mut schemars::SchemaGenerator,
    description: &str,
    id_schema: schemars::Schema,
) -> schemars::Schema {
    let mut schema = <RemoteHook as schemars::JsonSchema>::json_schema(schema_gen);

    let root = schema.ensure_object();
    root.insert("description".to_string(), serde_json::json!(description));
    root.insert("required".to_string(), serde_json::json!(["id"]));

    let properties = root
        .get_mut("properties")
        .and_then(serde_json::Value::as_object_mut);

    if let Some(properties) = properties {
        properties.insert("id".to_string(), id_schema.into());
        properties.insert(
            "language".to_string(),
            serde_json::json!({
                "type": "string",
                "enum": ["system"],
                "description": "Language must be `system` for predefined hooks (or omitted)."
            }),
        );
        // `entry` is not allowed for predefined hooks.
        properties.insert(
            "entry".to_string(),
            serde_json::json!({
                "const": false,
                "description": "Entry is not allowed for predefined hooks.",
            }),
        );
    }

    schema
}

impl schemars::JsonSchema for RemoteRepo {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("RemoteRepo")
    }

    fn json_schema(schema_gen: &mut schemars::generate::SchemaGenerator) -> schemars::Schema {
        let hook_schema = schema_gen.subschema_for::<RemoteHook>();
        schemars::json_schema!({
            "type": "object",
            "properties": {
                "repo": {
                    "type": "string",
                    "not": {
                        "enum": ["local", "meta", "builtin"],
                    },
                    "description": "Remote repository location. Must not be `local`, `meta`, or `builtin`.",
                },
                "rev": {
                    "type": "string",
                },
                "hooks": {
                    "type": "array",
                    "items": hook_schema,
                    "writeOnly": true,
                },
            },
            "required": ["repo", "rev", "hooks"],
            "additionalProperties": true,
        })
    }
}

impl schemars::JsonSchema for LocalRepo {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("LocalRepo")
    }

    fn json_schema(schema_gen: &mut schemars::generate::SchemaGenerator) -> schemars::Schema {
        let hook_schema = schema_gen.subschema_for::<LocalHook>();
        schemars::json_schema!({
            "type": "object",
            "properties": {
                "repo": {
                    "type": "string",
                    "const": "local",
                    "description": "Must be `local`.",
                },
                "hooks": {
                    "type": "array",
                    "items": hook_schema,
                },
                "rev": false,
            },
            "required": ["repo", "hooks"],
            "additionalProperties": true,
        })
    }
}

impl schemars::JsonSchema for MetaHook {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("MetaHook")
    }

    fn json_schema(schema_gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
        use crate::hooks::MetaHooks;

        let id_schema = schema_gen.subschema_for::<MetaHooks>();
        predefined_hook_schema(schema_gen, "A meta hook predefined in prek.", id_schema)
    }
}

impl schemars::JsonSchema for MetaRepo {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("MetaRepo")
    }

    fn json_schema(schema_gen: &mut schemars::generate::SchemaGenerator) -> schemars::Schema {
        let hook_schema = schema_gen.subschema_for::<MetaHook>();
        schemars::json_schema!({
            "type": "object",
            "properties": {
                "repo": {
                    "type": "string",
                    "const": "meta",
                    "description": "Must be `meta`.",
                },
                "hooks": {
                    "type": "array",
                    "items": hook_schema,
                },
                "rev": false,
            },
            "required": ["repo", "hooks"],
            "additionalProperties": true,
        })
    }
}

impl schemars::JsonSchema for BuiltinHook {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("BuiltinHook")
    }

    fn json_schema(r#gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
        use crate::hooks::BuiltinHooks;

        let id_schema = r#gen.subschema_for::<BuiltinHooks>();
        predefined_hook_schema(r#gen, "A builtin hook predefined in prek.", id_schema)
    }
}

impl schemars::JsonSchema for BuiltinRepo {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("BuiltinRepo")
    }

    fn json_schema(schema_gen: &mut schemars::generate::SchemaGenerator) -> schemars::Schema {
        let hook_schema = schema_gen.subschema_for::<BuiltinHook>();
        schemars::json_schema!({
            "type": "object",
            "properties": {
                "repo": {
                    "type": "string",
                    "const": "builtin",
                    "description": "Must be `builtin`.",
                },
                "hooks": {
                    "type": "array",
                    "items": hook_schema,
                },
                "rev": false,
            },
            "required": ["repo", "hooks"],
            "additionalProperties": true,
        })
    }
}

impl schemars::JsonSchema for Repo {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Repo")
    }

    fn json_schema(r#gen: &mut schemars::generate::SchemaGenerator) -> schemars::Schema {
        let remote_schema = r#gen.subschema_for::<RemoteRepo>();
        let local_schema = r#gen.subschema_for::<LocalRepo>();
        let meta_schema = r#gen.subschema_for::<MetaRepo>();
        let builtin_schema = r#gen.subschema_for::<BuiltinRepo>();

        schemars::json_schema!({
            "type": "object",
            "description": "A repository of hooks, which can be remote, local, meta, or builtin.",
            "oneOf": [
                remote_schema,
                local_schema,
                meta_schema,
                builtin_schema,
            ],
            "additionalProperties": true,
        })
    }
}

#[cfg(unix)]
#[cfg(all(test, feature = "schemars"))]
mod _gen {
    use crate::config::{Config, Manifest};
    use anyhow::bail;
    use prek_consts::env_vars::EnvVars;
    use pretty_assertions::StrComparison;
    use std::path::PathBuf;

    const ROOT_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");

    #[derive(Clone, Copy)]
    enum Mode {
        /// Update the content.
        Write,

        /// Don't write to the file, check if the file is up-to-date and error if not.
        Check,
    }

    fn generate<T: schemars::JsonSchema>() -> String {
        let settings = schemars::generate::SchemaSettings::draft07()
            .with_transform(schemars::transform::RestrictFormats::default())
            .with_transform(schemars::transform::RecursiveTransform(
                super::strip_null_acceptance,
            ));
        let generator = schemars::SchemaGenerator::new(settings);
        let schema = generator.into_root_schema_for::<T>();
        serde_json::to_string_pretty(&schema).unwrap() + "\n"
    }

    #[test]
    fn generate_json_schema() -> anyhow::Result<()> {
        let mode = if EnvVars::PREK_GENERATE.is_set() {
            Mode::Write
        } else {
            Mode::Check
        };

        let schemas = [
            ("prek.schema.json", generate::<Config>()),
            ("prek-hooks.schema.json", generate::<Manifest>()),
        ];

        for (filename, schema_string) in schemas {
            let schema_path = PathBuf::from(ROOT_DIR).join(filename);

            match mode {
                Mode::Check => match fs_err::read_to_string(schema_path) {
                    Ok(current) => {
                        if current == schema_string {
                            anstream::println!("Up-to-date: {filename}");
                        } else {
                            let comparison = StrComparison::new(&current, &schema_string);
                            bail!(
                                "{filename} changed, please run `mise run generate` to update:\n{comparison}"
                            );
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        bail!("{filename} not found, please run `mise run generate` to generate");
                    }
                    Err(err) => {
                        bail!(
                            "{filename} changed, please run `mise run generate` to update:\n{err}"
                        );
                    }
                },
                Mode::Write => match fs_err::read_to_string(&schema_path) {
                    Ok(current) => {
                        if current == schema_string {
                            anstream::println!("Up-to-date: {filename}");
                        } else {
                            anstream::println!("Updating: {filename}");
                            fs_err::write(schema_path, schema_string.as_bytes())?;
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        anstream::println!("Updating: {filename}");
                        fs_err::write(schema_path, schema_string.as_bytes())?;
                    }
                    Err(err) => {
                        bail!(
                            "{filename} changed, please run `mise run generate` to update:\n{err}"
                        );
                    }
                },
            }
        }

        Ok(())
    }
}
