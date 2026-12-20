use assert_cmd::assert::OutputAssertExt;
use assert_fs::fixture::{PathChild, PathCreateDir};
use prek_consts::{PRE_COMMIT_CONFIG_YAML, PREK_TOML};

use crate::common::{TestEnv, cmd_snapshot};

mod common;

fn init_context() -> TestEnv {
    TestEnv::new().with_filter(
        r"Installed Git hook at `[^`]+/pre-commit`|Registered `pre-commit` for this repository",
        "Installed pre-commit hook",
    )
}

#[test]
fn init_defaults_to_git_root() -> anyhow::Result<()> {
    let context = init_context().init_git();
    let child = context.child("child");
    child.create_dir_all()?;

    cmd_snapshot!(context, context.command().arg("init").current_dir(&child), @"
    success: true
    exit_code: 0
    ----- stdout -----
    Created `[TEMP_DIR]/prek.toml`
    Installed pre-commit hook

    ----- stderr -----
    ");

    assert!(context.child(PREK_TOML).is_file());
    assert!(!child.child(PREK_TOML).exists());

    Ok(())
}

#[test]
fn init_child_project_refreshes_parent_workspace() -> anyhow::Result<()> {
    let context = init_context().with_config("repos: []\n").init_git();
    context.list().assert().success();

    let child = context.child("child");
    child.create_dir_all()?;

    cmd_snapshot!(context, context.command().arg("init").arg("child"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    Created `child/prek.toml`
    Installed pre-commit hook

    ----- stderr -----
    ");
    assert!(child.child(PREK_TOML).is_file());

    cmd_snapshot!(context, context.list(), @r#"
    success: true
    exit_code: 0
    ----- stdout -----
    child:trailing-whitespace
    child:end-of-file-fixer
    child:check-added-large-files

    ----- stderr -----
    "#);

    Ok(())
}

#[test]
fn init_preserves_existing_config() {
    let config = "repos: []\n";
    let context = init_context().with_config(config).init_git();

    cmd_snapshot!(context, context.command().arg("init"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    Found existing `.pre-commit-config.yaml`; skipping creation
    Installed pre-commit hook

    ----- stderr -----
    ");

    assert_eq!(context.read(PRE_COMMIT_CONFIG_YAML), config);
    assert!(!context.child(PREK_TOML).exists());
}

#[test]
fn init_can_create_yaml_config() {
    let context = init_context().init_git();

    cmd_snapshot!(context, context.command().args(["init", "--format", "yaml"]), @"
    success: true
    exit_code: 0
    ----- stdout -----
    Created `.pre-commit-config.yaml`
    Installed pre-commit hook

    ----- stderr -----
    ");

    assert!(context.child(PRE_COMMIT_CONFIG_YAML).is_file());
    assert!(!context.child(PREK_TOML).exists());
}

#[test]
fn init_can_skip_hook_installation() {
    let context = init_context().init_git();

    cmd_snapshot!(context, context.command().args(["init", "--no-install"]), @r#"
    success: true
    exit_code: 0
    ----- stdout -----
    Created `prek.toml`

    ----- stderr -----
    "#);

    assert!(context.child(PREK_TOML).is_file());
    assert!(!context.child(".git/hooks/pre-commit").exists());
    context
        .git()
        .command()
        .args(["config", "--get", "hook.prek-managed-pre-commit.event"])
        .assert()
        .code(1);
}
