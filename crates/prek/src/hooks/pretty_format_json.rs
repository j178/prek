use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::Parser;
use prek_json::FormatOptions;

use crate::hook::Hook;
use crate::hooks::{
    AfterRun, FixCheck, FixMode, HookOutput, parse_hook_args, run_blocking_file_checks,
};

#[derive(Parser, Debug)]
#[command(disable_help_subcommand = true)]
#[command(disable_version_flag = true)]
#[command(disable_help_flag = true)]
pub(crate) struct Args {
    /// Rewrite files in place.
    #[arg(long = "autofix")]
    auto_fix: bool,

    /// Indentation width or string.
    #[arg(long, default_value = "2")]
    indent: String,

    /// Keep non-ASCII characters as UTF-8.
    #[arg(long)]
    no_ensure_ascii: bool,

    /// Preserve object key order.
    #[arg(long)]
    no_sort_keys: bool,

    /// Object keys to move to the front, comma-separated.
    #[arg(long, value_name = "KEYS", value_delimiter = ',')]
    top_keys: Vec<String>,
    #[arg(value_name = "FILENAMES")]
    filenames: Vec<PathBuf>,
}

#[derive(Default)]
struct PreparedArgs {
    auto_fix: bool,
    options: FormatOptions,
}

impl PreparedArgs {
    fn after_fix(&self) -> AfterRun {
        // A literal indent like "." can make an array invalid JSON, but is never
        // used for a scalar. Let the formatter check the actual output in that case.
        if self
            .options
            .indent
            .bytes()
            .all(|b| matches!(b, b' ' | b'\t'))
        {
            AfterRun::Satisfied
        } else {
            AfterRun::CheckWritten(FixCheck::PrettyFormatJson)
        }
    }
}

impl From<Args> for PreparedArgs {
    fn from(args: Args) -> Self {
        let indent = match args.indent.parse::<usize>() {
            Ok(num_spaces) => " ".repeat(num_spaces),
            Err(_) => args.indent,
        };

        Self {
            auto_fix: args.auto_fix,
            options: FormatOptions {
                ensure_ascii: !args.no_ensure_ascii,
                indent,
                top_keys: args.top_keys,
                sort_keys: !args.no_sort_keys,
            },
        }
    }
}

/// Runs the `pretty-format-json` hook.
pub(super) async fn run(hook: &Hook, filenames: &[&Path], mode: FixMode) -> Result<HookOutput> {
    let mut args: Args = parse_hook_args(hook)?;
    if mode == FixMode::CheckOnly {
        args.auto_fix = false;
        args.filenames.clear();
    }
    let explicit = std::mem::take(&mut args.filenames);
    let prepared = PreparedArgs::from(args);

    run_blocking_file_checks(
        hook.project().relative_path(),
        &explicit,
        filenames,
        move |file_path, display_path| check_file(file_path, display_path, &prepared),
    )
    .await
}

fn check_file(file_path: &Path, display_path: &Path, args: &PreparedArgs) -> Result<HookOutput> {
    let original = fs_err::read_to_string(file_path)?;
    let invalid = |err: prek_json::Error| {
        let message = format!(
            "{}: invalid JSON ({err}). Consider using the `check-json` hook.\n",
            display_path.display(),
        );
        HookOutput::unchanged(1, message.into_bytes())
    };

    if !args.auto_fix {
        return Ok(match args.options.is_formatted(&original) {
            Ok(true) => HookOutput::unchanged(0, Vec::new()),
            Ok(false) => {
                let message = format!("{}: not pretty-formatted.\n", display_path.display());
                HookOutput::unchanged(1, message.into_bytes())
            }
            Err(err) => invalid(err),
        });
    }

    let formatted = match args.options.format(&original) {
        Ok(text) => text,
        Err(err) => return Ok(invalid(err)),
    };
    if matches_pretty_format(&original, &formatted) {
        return Ok(HookOutput::unchanged(0, Vec::new()));
    }

    let output = with_original_line_ending(formatted, &original);
    fs_err::write(file_path, output)?;
    let message = format!("Fixing file {}\n", display_path.display());
    Ok(HookOutput::written(
        display_path,
        message.into_bytes(),
        args.after_fix(),
    ))
}

// A mixture of CR, CRLF and LF alone should never cause a rewrite.
fn matches_pretty_format(original: &str, formatted: &str) -> bool {
    if original == formatted {
        return true;
    }

    let mut rest = original;
    for line in formatted.split_terminator('\n') {
        let Some(tail) = rest.strip_prefix(line) else {
            return false;
        };
        let Some(next) = tail
            .strip_prefix("\r\n")
            .or_else(|| tail.strip_prefix(['\r', '\n']))
        else {
            return false;
        };
        rest = next;
    }
    rest.is_empty()
}

// Preserve the first line ending in the file. When there is none, keep LF.
fn with_original_line_ending(formatted: String, original: &str) -> String {
    let Some(first) = original.find(['\r', '\n']) else {
        return formatted;
    };
    match &original.as_bytes()[first..] {
        [b'\r', b'\n', ..] => formatted.replace('\n', "\r\n"),
        [b'\r', ..] => formatted.replace('\n', "\r"),
        _ => formatted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tempfile::tempdir;

    const PRETTY_JSON: &str = indoc::indoc! {r#"
    {
      "alist": [
        2,
        34,
        234
      ],
      "blah": null,
      "foo": "bar"
    }
    "#};

    const UNSORTED_JSON: &str = indoc::indoc! {r#"
    {
      "foo": "bar",
      "alist": [
        2,
        34,
        234
      ],
      "blah": null
    }
    "#};

    const NON_ASCII_JSON: &str = indoc::indoc! {r#"
    {
      "alist": [
        2,
        34,
        234
      ],
      "blah": null,
      "foo": "bar",
      "non_ascii": "\u4E2D\u6587\u306B\u307B\u3093\u3054\uD55C\uAD6D\uC5B4"
    }
    "#};

    async fn create_test_file(
        dir: &tempfile::TempDir,
        name: &str,
        content: &str,
    ) -> Result<PathBuf> {
        let file_path = dir.path().join(name);
        fs_err::tokio::write(&file_path, content).await?;

        Ok(file_path)
    }

    #[tokio::test]
    async fn test_empty_json_file() -> Result<()> {
        let dir = tempdir()?;
        create_test_file(&dir, "empty.json", "").await?;
        let args = PreparedArgs::default();

        let result = check_file(
            &dir.path().join("empty.json"),
            Path::new("empty.json"),
            &args,
        )?;

        assert_eq!(result.exit_status, 1);
        let output = String::from_utf8(result.output)?;
        assert_eq!(
            output,
            "empty.json: invalid JSON (EOF while parsing a value at line 1 column 0). Consider using the `check-json` hook.\n",
        );

        Ok(())
    }

    #[tokio::test]
    async fn test_invalid_json() -> Result<()> {
        let dir = tempdir()?;
        create_test_file(&dir, "invalid.json", r#"{"foo": bar}"#).await?;
        let args = PreparedArgs::default();

        let result = check_file(
            &dir.path().join("invalid.json"),
            Path::new("invalid.json"),
            &args,
        )?;

        assert_eq!(result.exit_status, 1);
        let output = String::from_utf8(result.output)?;
        assert_eq!(
            output,
            "invalid.json: invalid JSON (expected value at line 1 column 9). Consider using the `check-json` hook.\n",
        );

        Ok(())
    }

    #[tokio::test]
    async fn test_pretty_json_file() -> Result<()> {
        let dir = tempdir()?;
        let file_path = create_test_file(&dir, "pretty.json", PRETTY_JSON).await?;
        let args = PreparedArgs::default();

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 0);
        assert_eq!(result.output, b"");

        Ok(())
    }

    // Both modes treat line endings as equivalent, even in a mixed file.
    #[test]
    fn line_endings_alone_never_trigger_a_rewrite() -> Result<()> {
        let dir = tempdir()?;
        let path = dir.path().join("pretty.json");
        for input in [
            PRETTY_JSON.replace('\n', "\r\n"),
            PRETTY_JSON.replace('\n', "\r"),
            PRETTY_JSON
                .replacen('\n', "\r\n", 3)
                .replacen("\r\n", "\r", 1),
        ] {
            fs_err::write(&path, &input)?;
            for auto_fix in [false, true] {
                let args = PreparedArgs {
                    auto_fix,
                    ..PreparedArgs::default()
                };
                let result = check_file(&path, &path, &args)?;
                assert_eq!(result.exit_status, 0);
                assert_eq!(result.output, b"");
                assert_eq!(fs_err::read_to_string(&path)?, input);
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn test_unsorted_json_file() -> Result<()> {
        let dir = tempdir()?;
        create_test_file(&dir, "non_pretty.json", UNSORTED_JSON).await?;
        let args = PreparedArgs::default();
        let result = check_file(
            &dir.path().join("non_pretty.json"),
            Path::new("non_pretty.json"),
            &args,
        )?;

        assert_eq!(result.exit_status, 1);
        let output = String::from_utf8(result.output)?;
        assert_eq!(output, "non_pretty.json: not pretty-formatted.\n");
        assert_eq!(
            fs_err::tokio::read_to_string(dir.path().join("non_pretty.json")).await?,
            UNSORTED_JSON
        );

        Ok(())
    }

    #[tokio::test]
    async fn test_sorting_disabled() -> Result<()> {
        let dir = tempdir()?;
        let file_path = create_test_file(&dir, "non_pretty.json", UNSORTED_JSON).await?;
        let args = PreparedArgs {
            auto_fix: false,
            options: FormatOptions {
                sort_keys: false,
                ..FormatOptions::default()
            },
        };

        let result = check_file(&file_path, &file_path, &args)?;

        // With sorting disabled, no changes needed
        assert_eq!(result.exit_status, 0);
        assert_eq!(result.output, b"");

        Ok(())
    }

    #[tokio::test]
    async fn test_top_keys() -> Result<()> {
        let dir = tempdir()?;
        let file_path = create_test_file(&dir, "non_pretty.json", UNSORTED_JSON).await?;
        let args = PreparedArgs {
            auto_fix: false,
            options: FormatOptions {
                top_keys: vec!["blah".to_string()],
                ..FormatOptions::default()
            },
        };

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 1);
        let output_str = String::from_utf8_lossy(&result.output);
        assert!(output_str.contains("not pretty-formatted."));

        Ok(())
    }

    // A duplicate would lose data if a formatter silently kept either value.
    #[test]
    fn duplicate_keys_prevent_autofix() -> Result<()> {
        let dir = tempdir()?;
        let path = dir.path().join("duplicate.json");
        let input = r#"{"nested":{"a":1,"\u0061":2}}"#;
        fs_err::write(&path, input)?;
        for auto_fix in [false, true] {
            let args = PreparedArgs {
                auto_fix,
                ..PreparedArgs::default()
            };
            let result = check_file(&path, &path, &args)?;
            assert_eq!(result.exit_status, 1);
            assert!(String::from_utf8(result.output)?.contains("duplicate key"));
            assert_eq!(fs_err::read_to_string(&path)?, input);
        }
        Ok(())
    }

    // With arbitrary precision enabled, serde_json can treat an ordinary
    // object with this key as a number and replace the whole object.
    #[test]
    fn autofix_preserves_objects_named_like_the_serde_number_marker() -> Result<()> {
        let dir = tempdir()?;
        let path = dir.path().join("marker.json");
        fs_err::write(
            &path,
            r#"{"nested":{"$serde_json::private::Number":"123"}}"#,
        )?;
        let args = PreparedArgs {
            auto_fix: true,
            ..PreparedArgs::default()
        };
        check_file(&path, &path, &args)?;
        assert_eq!(
            fs_err::read_to_string(&path)?,
            indoc::indoc! {r#"
            {
              "nested": {
                "$serde_json::private::Number": "123"
              }
            }
        "#}
        );
        Ok(())
    }

    // Formatting must preserve numbers beyond f64's precision and range.
    #[test]
    fn test_numbers_keep_precision() -> Result<()> {
        let json = indoc::indoc! {r#"
        {
          "big": 123456789012345678901234567890,
          "neg": -18446744073709551617,
          "zero": -0,
          "f": 1.50,
          "decimal": 1.234567890123456789,
          "huge": 1e400,
          "tiny": 1e-400
        }
        "#};
        let expected = indoc::indoc! {r#"
        {
          "big": 123456789012345678901234567890,
          "decimal": 1.234567890123456789,
          "f": 1.50,
          "huge": 1e+400,
          "neg": -18446744073709551617,
          "tiny": 1e-400,
          "zero": -0
        }
        "#};
        assert_eq!(FormatOptions::default().format(json)?, expected);

        Ok(())
    }

    #[test]
    fn repeated_top_keys_keep_their_first_position() -> Result<()> {
        let args = Args {
            auto_fix: false,
            indent: "2".to_string(),
            no_ensure_ascii: false,
            no_sort_keys: false,
            top_keys: vec![
                "name".to_string(),
                "version".to_string(),
                "name".to_string(),
            ],
            filenames: Vec::new(),
        };
        let prepared = PreparedArgs::from(args);

        let formatted = prepared.options.format(r#"{"a":1,"version":2,"name":3}"#)?;
        assert_eq!(
            formatted,
            indoc::indoc! {r#"
            {
              "name": 3,
              "version": 2,
              "a": 1
            }
        "#}
        );
        Ok(())
    }

    #[tokio::test]
    async fn test_autofix() -> Result<()> {
        let dir = tempdir()?;
        let file_path = create_test_file(&dir, "non_pretty.json", UNSORTED_JSON).await?;
        let args = PreparedArgs {
            auto_fix: true,
            ..PreparedArgs::default()
        };

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 1);
        assert!(String::from_utf8_lossy(&result.output).contains("Fixing file"));

        // Verify the file was actually fixed
        let result = fs_err::tokio::read_to_string(&file_path).await?;
        assert_eq!(result, PRETTY_JSON);

        Ok(())
    }

    #[tokio::test]
    async fn test_autofix_preserves_crlf() -> Result<()> {
        let dir = tempdir()?;
        let unsorted_crlf_json = UNSORTED_JSON.replace('\n', "\r\n");
        let file_path = create_test_file(&dir, "non_pretty.json", &unsorted_crlf_json).await?;
        let args = PreparedArgs {
            auto_fix: true,
            ..PreparedArgs::default()
        };

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 1);
        assert!(String::from_utf8_lossy(&result.output).contains("Fixing file"));

        let result = fs_err::tokio::read_to_string(&file_path).await?;
        assert_eq!(result, PRETTY_JSON.replace('\n', "\r\n"));

        Ok(())
    }

    #[tokio::test]
    async fn test_tab_indent() -> Result<()> {
        let dir = tempdir()?;
        let file_path = create_test_file(&dir, "non_pretty.json", UNSORTED_JSON).await?;
        let args = PreparedArgs {
            auto_fix: true,
            options: FormatOptions {
                indent: "\t".to_owned(),
                ..FormatOptions::default()
            },
        };

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 1);
        assert!(String::from_utf8_lossy(&result.output).contains("Fixing file"));

        let result = fs_err::tokio::read_to_string(&file_path).await?;
        let expected = "{\n\t\"alist\": [\n\t\t2,\n\t\t34,\n\t\t234\n\t],\n\t\"blah\": null,\n\t\"foo\": \"bar\"\n}\n";
        assert_eq!(result, expected);

        Ok(())
    }

    #[tokio::test]
    async fn test_custom_space_indent() -> Result<()> {
        let dir = tempdir()?;
        let file_path = create_test_file(&dir, "non_pretty.json", UNSORTED_JSON).await?;
        let args = PreparedArgs {
            auto_fix: true,
            options: FormatOptions {
                indent: "    ".to_owned(),
                ..FormatOptions::default()
            },
        };

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 1);
        assert!(String::from_utf8_lossy(&result.output).contains("Fixing file"));

        let result = fs_err::tokio::read_to_string(&file_path).await?;
        let expected = indoc::indoc! {r#"
        {
            "alist": [
                2,
                34,
                234
            ],
            "blah": null,
            "foo": "bar"
        }
        "#};
        assert_eq!(result, expected);

        Ok(())
    }

    #[tokio::test]
    async fn test_remove_tab_indent() -> Result<()> {
        let dir = tempdir()?;
        let tab_content = indoc::indoc! {r#"
        {
            "alist": [
                2,
                34,
                234
            ],
            "blah": null,
            "foo": "bar"
        }
        "#};
        let file_path = create_test_file(&dir, "tab_indented.json", tab_content).await?;
        let args = PreparedArgs {
            auto_fix: true,
            ..PreparedArgs::default()
        };

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 1);
        assert!(String::from_utf8_lossy(&result.output).contains("Fixing file"));

        let result = fs_err::tokio::read_to_string(&file_path).await?;
        assert_eq!(result, PRETTY_JSON);

        Ok(())
    }

    #[tokio::test]
    async fn test_ensure_ascii_uppercase_to_lowercase() -> Result<()> {
        let dir = tempdir()?;
        let file_path = create_test_file(&dir, "non_ascii.json", NON_ASCII_JSON).await?;
        let args = PreparedArgs {
            auto_fix: true,
            ..PreparedArgs::default()
        };

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 1);
        assert!(String::from_utf8_lossy(&result.output).contains("Fixing file"));

        let result = fs_err::tokio::read_to_string(&file_path).await?;
        let expected = indoc::indoc! {r#"
        {
          "alist": [
            2,
            34,
            234
          ],
          "blah": null,
          "foo": "bar",
          "non_ascii": "\u4e2d\u6587\u306b\u307b\u3093\u3054\ud55c\uad6d\uc5b4"
        }
        "#};
        assert_eq!(result, expected);

        Ok(())
    }

    #[tokio::test]
    async fn test_ensure_ascii_already_lowercase() -> Result<()> {
        let dir = tempdir()?;
        let lowercase_content = NON_ASCII_JSON.to_lowercase();
        let file_path = create_test_file(&dir, "non_ascii.json", &lowercase_content).await?;
        let args = PreparedArgs {
            auto_fix: true,
            ..PreparedArgs::default()
        };

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 0);
        let result = fs_err::tokio::read_to_string(&file_path).await?;
        let expected = indoc::indoc! {r#"
        {
          "alist": [
            2,
            34,
            234
          ],
          "blah": null,
          "foo": "bar",
          "non_ascii": "\u4e2d\u6587\u306b\u307b\u3093\u3054\ud55c\uad6d\uc5b4"
        }
        "#};
        assert_eq!(result, expected);

        Ok(())
    }

    #[tokio::test]
    async fn test_no_ensure_ascii() -> Result<()> {
        let dir = tempdir()?;
        let file_path = create_test_file(&dir, "non_ascii.json", NON_ASCII_JSON).await?;
        let args = PreparedArgs {
            auto_fix: true,
            options: FormatOptions {
                ensure_ascii: false,
                ..FormatOptions::default()
            },
        };

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 1);
        assert!(String::from_utf8_lossy(&result.output).contains("Fixing file"));

        let result = fs_err::tokio::read_to_string(&file_path).await?;
        let expected = indoc::indoc! {r#"
        {
          "alist": [
            2,
            34,
            234
          ],
          "blah": null,
          "foo": "bar",
          "non_ascii": "中文にほんご한국어"
        }
        "#};
        assert_eq!(result, expected);

        Ok(())
    }

    #[test]
    fn test_ensure_ascii_surrogate_pair_and_object_keys() -> Result<()> {
        let formatted = FormatOptions::default().format(r#"{"emoji":"🐐","α":"beta"}"#)?;

        let expected = indoc::indoc! {r#"
        {
          "emoji": "\ud83d\udc10",
          "\u03b1": "beta"
        }
        "#};
        assert_eq!(formatted, expected);

        Ok(())
    }

    #[tokio::test]
    async fn test_nested_objects() -> Result<()> {
        let dir = tempdir()?;
        let nested = r#"{"outer": {"inner": "value", "another": 123}, "top": true}"#;
        let file_path = create_test_file(&dir, "nested.json", nested).await?;
        let args = PreparedArgs {
            auto_fix: true,
            ..PreparedArgs::default()
        };

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 1);
        let result = fs_err::tokio::read_to_string(&file_path).await?;
        let expected = indoc::indoc! {r#"
        {
          "outer": {
            "another": 123,
            "inner": "value"
          },
          "top": true
        }
        "#};
        assert_eq!(result, expected);

        Ok(())
    }

    #[tokio::test]
    async fn test_array_preservation() -> Result<()> {
        let dir = tempdir()?;
        let array_json = r#"{"numbers": [5, 1, 9, 3], "sorted": false}"#;
        let file_path = create_test_file(&dir, "array.json", array_json).await?;
        let args = PreparedArgs {
            auto_fix: true,
            ..PreparedArgs::default()
        };

        let result = check_file(&file_path, &file_path, &args)?;

        assert_eq!(result.exit_status, 1);
        let result = fs_err::tokio::read_to_string(&file_path).await?;
        let expected = indoc::indoc! {r#"
        {
          "numbers": [
            5,
            1,
            9,
            3
          ],
          "sorted": false
        }
        "#};
        assert_eq!(result, expected);

        Ok(())
    }
}
