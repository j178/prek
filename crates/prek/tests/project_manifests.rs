mod common;

use assert_cmd::assert::OutputAssertExt;
use indoc::indoc;

use crate::common::{TestEnv, cmd_snapshot};

/// Discover opted-in Cargo and Python projects, including descendants of ordinary packages.
#[test]
fn discover_manifest_projects() {
    let context = TestEnv::new()
        .with_files([
            (
                "Cargo.toml",
                indoc! {r#"
                [workspace]
                members = ["rust"]

                [[workspace.metadata.prek.repos]]
                repo = "meta"
                hooks = [{ id = "identity" }]
            "#},
            ),
            (
                "rust/Cargo.toml",
                indoc! {r#"
                [package]
                name = "rust"
                [package.metadata.prek]
                repos = [{ repo = "builtin", hooks = [{ id = "check-toml" }] }]
            "#},
            ),
            (
                "python/pyproject.toml",
                indoc! {r#"
                [project]
                name = "example"
                description = "See [tool.prek] in the example below"
                [tool.ruff]
                # [tool.prek]
            "#},
            ),
            (
                "python/child/pyproject.toml",
                indoc! {r#"
                [tool]
                prek.repos = [{ repo = "builtin", hooks = [{ id = "check-json" }] }]
            "#},
            ),
        ])
        .init_git();

    cmd_snapshot!(context, context.list(), @"
    success: true
    exit_code: 0
    ----- stdout -----
    python/child:check-json
    rust:check-toml
    .:identity

    ----- stderr -----
    ");

    // Removing the section must drop the cached child, even though its manifest still exists.
    context.write_file("python/child/pyproject.toml", "[tool.ruff]\n");
    cmd_snapshot!(context, context.list().current_dir(context.work_dir().join("python/child")), @"
    success: true
    exit_code: 0
    ----- stdout -----
    rust:check-toml
    .:identity

    ----- stderr -----
    ");
}

/// Standalone configs win over opted-in manifests. Plain manifests do not participate in conflicts.
#[test]
fn manifest_precedence() {
    let context = TestEnv::new()
        .with_config("repos: [{ repo: meta, hooks: [{ id: identity }] }]")
        .with_files([
            (
                "pyproject.toml",
                indoc! {r#"
                [[tool.prek.repos]]
                repo = "builtin"
                hooks = [{ id = "check-json" }]
            "#},
            ),
            ("Cargo.toml", "[package.metadata.prek]\nrepos = []\n"),
        ])
        .init_git();

    cmd_snapshot!(context, context.list(), @"
    success: true
    exit_code: 0
    ----- stdout -----
    .:identity

    ----- stderr -----
    warning: Multiple configuration files found (`.pre-commit-config.yaml`, `pyproject.toml`, `Cargo.toml`); using `[TEMP_DIR]/.pre-commit-config.yaml`
    ");

    context.git().rm(".pre-commit-config.yaml");
    cmd_snapshot!(context, context.list(), @"
    success: true
    exit_code: 0
    ----- stdout -----
    .:check-json

    ----- stderr -----
    warning: Multiple configuration files found (`pyproject.toml`, `Cargo.toml`); using `[TEMP_DIR]/pyproject.toml`
    ");

    context.write_file("Cargo.toml", "[package.metadata.other]\nname = 'prek'\n");
    cmd_snapshot!(context, context.list().arg("--refresh"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    .:check-json

    ----- stderr -----
    ");
}

/// An explicit manifest needs a prek section, and a broken opted-in section surfaces a parse error.
#[test]
fn missing_and_invalid_manifest_config() {
    let context = TestEnv::new()
        .with_file("Cargo.toml", "[dependencies.prek]\nversion = '1'\n")
        .with_file("pyproject.toml", "[project]\nname = 'prek'\n")
        .init_git();
    cmd_snapshot!(context, context.validate_config().args(["Cargo.toml", "pyproject.toml"]), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: No prek configuration found in `Cargo.toml` (expected `[package.metadata.prek]` or `[workspace.metadata.prek]`)
    error: No prek configuration found in `pyproject.toml` (expected `[tool.prek]`)
    ");

    context.write_file("pyproject.toml", "[tool.prek]\nrepos = ?\n");
    cmd_snapshot!(context, context.list(), @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: Failed to parse `pyproject.toml`
      caused by: TOML parse error at line 2, column 9
      |
    2 | repos = ?
      |         ^
    string values must be quoted, expected literal string
    ");
}

/// Meta hooks check the embedded configuration and ignore a sibling manifest with no prek table.
#[test]
fn meta_hooks_on_manifest_projects() {
    let context = TestEnv::new()
        .with_file("Cargo.toml", "[package]\nname = 'ordinary'\n")
        .with_file(
            "pyproject.toml",
            indoc! {r#"
            [tool.prek]
            exclude = "^missing$"
            [[tool.prek.repos]]
            repo = "meta"
            hooks = [{ id = "check-useless-excludes" }]
        "#},
        )
        .init_git();

    cmd_snapshot!(context, context.run().arg("--all-files"), @"
    success: false
    exit_code: 1
    ----- stdout -----
    Check useless excludes...................................................Failed
    - hook id: check-useless-excludes
    - exit code: 1

      The global exclude pattern `regex: ^missing$` does not match any files

    ----- stderr -----
    ");
}

/// The installed shim uses the manifest's hook type and honors --allow-missing-config
/// if a checkout removes the prek section but keeps the Python project.
#[test]
fn installed_hook_after_manifest_opts_out() {
    let context = TestEnv::new()
        .with_file(
            "pyproject.toml",
            indoc! {r#"
            [tool.prek]
            default_install_hook_types = ["post-commit"]
            repos = []
        "#},
        )
        .init_git();
    context
        .install()
        .args(["--config", "pyproject.toml", "--allow-missing-config"])
        .assert()
        .success();
    context.write_file("pyproject.toml", "[project]\nname = 'example'\n");

    cmd_snapshot!(context, context.git().command().args(["hook", "run", "post-commit"]), @"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    ");
}
