use prek_consts::PRE_COMMIT_CONFIG_YAML;

use crate::common::{TestEnv, cmd_snapshot};

mod common;

#[test]
fn validate_config() {
    let context = TestEnv::new();

    // No files to validate.
    cmd_snapshot!(context, context.validate_config(), @r"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    warning: No configs to check
    ");

    context.write_config(indoc::indoc! {r"
        repos:
          - repo: https://github.com/pre-commit/pre-commit-hooks
            rev: v5.0.0
            hooks:
              - id: trailing-whitespace
              - id: end-of-file-fixer
              - id: check-json
    "});
    // Validate one file.
    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    warning: Skipped hooks from 1 uncached repository in `.pre-commit-config.yaml`. Use `--full` to validate them.
    success: All available hooks are valid
    ");

    context.write_file(
        "config-1.yaml",
        indoc::indoc! {r"
            repos:
              - repo: https://github.com/pre-commit/pre-commit-hooks
        "},
    );

    // Validate multiple files.
    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML).arg("config-1.yaml"), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    warning: Skipped hooks from 1 uncached repository in `.pre-commit-config.yaml`. Use `--full` to validate them.
    error: Failed to parse `config-1.yaml`
      caused by: error: line 2 column 5: missing field `rev`
     --> <input>:2:5
      |
    1 | repos:
    2 |   - repo: https://github.com/pre-commit/pre-commit-hooks
      |     ^ missing field `rev`
    ");
}

/// Offline validation should reject dependencies a local system hook cannot install.
#[test]
fn local_hook_with_unsupported_dependencies() {
    let context = TestEnv::new().with_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - id: lint
                name: Lint
                entry: ruff check
                language: system
                additional_dependencies: [ruff]
    "});

    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: Failed to validate hooks in `.pre-commit-config.yaml`
      caused by: Invalid hook `lint`
      caused by: Hook specified `additional_dependencies: ruff` but the language `system` does not install an environment
    ");
}

/// Fetching a missing revision exposes unknown hook IDs. A later offline check must
/// use that manifest for overrides and skip any other revision of the same repository.
#[test]
fn validate_remote_hooks_at_the_configured_revision() {
    let context = TestEnv::new();
    let repo = context
        .create_hook_repo(
            "hooks",
            "- {id: lint, name: Lint, entry: lint, language: system}",
        )
        .build();
    let config = |rev: &str, hook: &str| {
        indoc::formatdoc! {"
            repos:
              - repo: '{repo}'
                rev: '{rev}'
                hooks: [{{{hook}}}]
        "}
    };

    context.write_config(config("v1.0.0", "id: missing"));
    cmd_snapshot!(context, context.validate_config().args(["--full", PRE_COMMIT_CONFIG_YAML]), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: Failed to validate hooks in `.pre-commit-config.yaml`
      caused by: Hook `missing` was not found in repository `[HOME]/test-repos/hooks@v1.0.0`. Check the hook ID or choose a `rev` that includes it
    ");

    context.write_config(config(
        "v1.0.0",
        "id: lint, additional_dependencies: [ruff]",
    ));
    context.write_file("other.yaml", config("v2.0.0", "id: lint"));
    cmd_snapshot!(context, context.validate_config().args(["other.yaml", PRE_COMMIT_CONFIG_YAML]), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    warning: Skipped hooks from 1 uncached repository in `other.yaml`. Use `--full` to validate them.
    error: Failed to validate hooks in `.pre-commit-config.yaml`
      caused by: Invalid hook `lint`
      caused by: Hook specified `additional_dependencies: ruff` but the language `system` does not install an environment
    ");
}

#[test]
fn mutable_revision_warning_has_actionable_guidance() {
    let context = TestEnv::new().with_config(indoc::indoc! {r"
        repos:
          - repo: https://example.com/hooks
            rev: main
            hooks: []
    "});

    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @r"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    warning: The following repositories use mutable `rev` values (branches or moving tags):
    https://example.com/hooks: main
    `prek` does not automatically detect changes to these references after the first install.
    Use a tag or commit SHA for each `rev`, or run `prek update` to select the latest eligible tag.
    See https://prek.j178.dev/reference/configuration/#rev for details.
    success: All configs are valid
    ");
}

#[test]
fn invalid_config_error() {
    let context = TestEnv::new().with_config(indoc::indoc! {r"
        repos:
          - repo: https://github.com/pre-commit/pre-commit-hooks
            hooks:
              - id: trailing-whitespace
              - id: end-of-file-fixer
              - id: check-json
            rev: 1.0
    "});

    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    warning: Skipped hooks from 1 uncached repository in `.pre-commit-config.yaml`. Use `--full` to validate them.
    success: All available hooks are valid
    ");

    context.write_config(indoc::indoc! {r"
        repos:
          - repo: https://github.com/pre-commit/pre-commit-hooks
            rev: v6.0.0
            hooks:
              - id: trailing-whitespace
              - id: end-of-file-fixer
          - repo: local
            hooks:
              - name: check-json
    "});

    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @r#"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: Failed to parse `.pre-commit-config.yaml`
      caused by: error: line 9 column 9: missing field `id`
     --> <input>:9:9
      |
    7 |   - repo: local
    8 |     hooks:
    9 |       - name: check-json
      |         ^ missing field `id`
    "#);
}

#[test]
fn unknown_priority_alias_is_invalid() {
    let context = TestEnv::new().with_config(indoc::indoc! {r"
        priorities:
          checks: 10
        repos:
          - repo: local
            hooks:
              - id: format
                name: Format
                entry: ruff format
                language: system
                priority: formatting
    "});

    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @r"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: Priority alias `formatting` referenced by hook `format` is not declared in `priorities`
    ");
}

#[test]
fn priority_aliases_cannot_contain_whitespace() {
    let context = TestEnv::new().with_config(indoc::indoc! {r#"
        priorities:
          "static checks": 10
        repos: []
    "#});

    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @r#"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: Failed to parse `.pre-commit-config.yaml`
      caused by: error: line 2 column 3: priority alias `static checks` cannot contain whitespace
     --> <input>:2:3
      |
    1 | priorities:
    2 |   "static checks": 10
      |   ^ priority alias `static checks` cannot contain whitespace
    3 | repos: []
      |
    "#);
}

#[test]
fn duplicate_and_unused_priority_aliases_are_valid() {
    let context = TestEnv::new().with_config(indoc::indoc! {r"
        priorities:
          checks: 10
          verification: 10
          unused: 20
        repos:
          - repo: local
            hooks:
              - id: check
                name: Check
                entry: check
                language: system
                priority: checks
              - id: verify
                name: Verify
                entry: verify
                language: system
                priority: verification
    "});

    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @r"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    success: All configs are valid
    ");
}

#[test]
fn validate_manifest() {
    let context = TestEnv::new();

    // No files to validate.
    cmd_snapshot!(context, context.validate_manifest(), @r"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    warning: No manifests to check
    ");

    context.write_file(
        ".pre-commit-hooks.yaml",
        indoc::indoc! {r"
            -   id: check-added-large-files
                name: check for added large files
                description: prevents giant files from being committed.
                entry: check-added-large-files
                language: python
                stages: [pre-commit, pre-push, manual]
                minimum_pre_commit_version: 3.2.0
        "},
    );
    // Validate one file.
    cmd_snapshot!(context, context.validate_manifest().arg(".pre-commit-hooks.yaml"), @r"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    success: All manifests are valid
    ");

    context.write_file(
        "hooks-1.yaml",
        indoc::indoc! {r"
            -   id: check-added-large-files
                name: check for added large files
                description: prevents giant files from being committed.
                language: python
                stages: [pre-commit, pre-push, manual]
                minimum_pre_commit_version: 3.2.0
        "},
    );

    // Validate multiple files.
    cmd_snapshot!(context, context.validate_manifest().arg(".pre-commit-hooks.yaml").arg("hooks-1.yaml"), @r#"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: Failed to parse `hooks-1.yaml`
      caused by: error: line 1 column 5: missing field `entry`
     --> <input>:1:5
      |
    1 | -   id: check-added-large-files
      |     ^ missing field `entry`
    2 |     name: check for added large files
    3 |     description: prevents giant files from being committed.
      |
    "#);
}

/// A pygrep manifest entry is a pattern, so declaring a shell must fail validation.
#[test]
fn validate_manifest_rejects_unsupported_shell() {
    let context = TestEnv::new().with_file(
        "hooks.yaml",
        indoc::indoc! {r"
        - {id: check-todo, name: Check TODO, entry: TODO, language: pygrep, shell: sh}
    "},
    );

    cmd_snapshot!(context, context.validate_manifest().arg("hooks.yaml"), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: Invalid hook `check-todo` in `hooks.yaml`
      caused by: Hook specified `shell` but the language `pygrep` does not support shell execution: `entry` is the regex pattern
    ");
}

/// A literal quote is a valid pygrep pattern. Only the empty system command should fail.
#[test]
fn validate_manifest_checks_command_entries() {
    let context = TestEnv::new().with_file(
        "hooks.yaml",
        indoc::indoc! {r#"
        - {id: quote, name: Quote, entry: "'", language: pygrep}
        - {id: empty, name: Empty, entry: "", language: system}
    "#},
    );
    cmd_snapshot!(context, context.validate_manifest().arg("hooks.yaml"), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: Invalid hook `empty` in `hooks.yaml`
      caused by: Failed to parse entry: entry is empty
    ");
}

/// Third-party flags are opaque, but conflicting flags on an explicit builtin must fail.
#[test]
fn validate_builtin_args() {
    let context = TestEnv::new().with_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - {id: custom, name: Custom, language: system, entry: check-yaml, args: [--custom]}
          - repo: builtin
            hooks:
              - {id: check-yaml, args: [--unsafe, --disallow-unknown-tags]}
    "});
    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: Failed to validate hooks in `.pre-commit-config.yaml`
      caused by: Invalid hook `check-yaml`
      caused by: error: the argument '--unsafe' cannot be used with '--disallow-unknown-tags'

    Usage: check-yaml --unsafe [FILENAMES]...
    ");
}

/// Pygrep options belong to prek and can be checked without installing Python.
#[test]
fn validate_pygrep_args() {
    let context = TestEnv::new().with_file(
        "hooks.yaml",
        indoc::indoc! {r"
        - {id: todo, name: TODO, language: pygrep, entry: TODO, args: [--multi-line]}
    "},
    );
    cmd_snapshot!(context, context.validate_manifest().arg("hooks.yaml"), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: Invalid hook `todo` in `hooks.yaml`
      caused by: Failed to parse `args`
      caused by: Unknown argument: --multi-line
    ");
}

/// Ignored fail-hook arguments should warn while the configuration remains valid.
#[test]
fn validate_fail_args_warns() {
    let context = TestEnv::new().with_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - {id: blocked, name: Blocked, language: fail, entry: Blocked, args: [message]}
              - {id: empty, name: Empty, language: fail, entry: Blocked, args: []}
    "});
    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    warning: Hook `blocked` in `.pre-commit-config.yaml` uses `language: fail`, which ignores `args`. Put the failure message in `entry`.
    success: All configs are valid
    ");
}

#[test]
fn unexpected_keys_warning() {
    let context = TestEnv::new().with_config(indoc::indoc! {r"
        x-anchor: &anchor
          language: system
        repos:
          - repo: local
            unexpected_repo_key: some_value
            x-repo-key: some_value
            hooks:
              - id: test-hook
                name: Test Hook
                entry: echo test
                <<: *anchor
                x-hook-key: some_value
        unexpected_top_level_key: some_value
        another_unknown: test
        minimum_pre_commit_version: 1.0.0
    "});

    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @r"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    warning: Ignored unexpected keys in `.pre-commit-config.yaml`: `another_unknown`, `unexpected_top_level_key`, `repos[0].unexpected_repo_key`
    success: All configs are valid
    ");

    context.write_config(indoc::indoc! {r"
        repos:
          - repo: local
            unexpected_repo_key: some_value
            hooks:
              - id: test-hook
                name: Test Hook
                entry: echo test
                language: system
                unexpected_hook_key_1: some_value
                unexpected_hook_key_2: some_value
                unexpected_hook_key_3: some_value
                unexpected_hook_key_4: some_value
        unexpected_top_level_key: some_value
        another_unknown: test
        minimum_pre_commit_version: 1.0.0
    "});

    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @r"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    warning: Ignored unexpected keys in `.pre-commit-config.yaml`:
      - `another_unknown`
      - `unexpected_top_level_key`
      - `repos[0].unexpected_repo_key`
      - `repos[0].hooks[0].unexpected_hook_key_1`
      - `repos[0].hooks[0].unexpected_hook_key_2`
      - `repos[0].hooks[0].unexpected_hook_key_3`
      - `repos[0].hooks[0].unexpected_hook_key_4`
    success: All configs are valid
    ");

    context.write_config(indoc::indoc! {r"
        x-anchor: &anchor
          language: system
        repos:
          - repo: local
            x-repo-key: test
            hooks:
              - id: test-hook
                name: Test Hook
                entry: echo test
                <<: *anchor
                x-hook-key: test
    "});

    cmd_snapshot!(context, context.validate_config().arg(PRE_COMMIT_CONFIG_YAML), @r"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    success: All configs are valid
    ");
}
