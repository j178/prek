use assert_cmd::assert::OutputAssertExt;
use indoc::indoc;
use insta::assert_snapshot;

use crate::common::{TestEnv, cmd_snapshot};

mod common;

/// Report each event once, with a single workspace hint and selector warning
/// for the installation. Only list hooks actually removed.
#[test]
fn config_hook_reports_registered_and_removed_events() {
    let context = TestEnv::new()
        .with_project_config("project", "repos: []")
        .init_git();
    if !context.git().supports_config_hooks() {
        return;
    }

    let mut install = context.install();
    install.env("PREK_SKIP", "my-check");
    install.current_dir(context.child("project")).args([
        "--hook-type=pre-push",
        "--hook-type=commit-msg",
        "--hook-type=pre-push",
        "--hook-type=pre-commit",
    ]);
    cmd_snapshot!(context, install, @"
    success: true
    exit_code: 0
    ----- stdout -----
    Registered `pre-push`, `commit-msg` and `pre-commit` for this repository for workspace `[TEMP_DIR]/project`

    hint: Run `prek install` from `[TEMP_DIR]/` to include all projects in this checkout.

    ----- stderr -----
    warning: Skip selectors from environment variables `PREK_SKIP` are ignored during installing hooks.
    ");

    let mut uninstall = context.uninstall();
    uninstall.args([
        "--hook-type=pre-commit",
        "--hook-type=post-merge",
        "--hook-type=pre-push",
    ]);
    cmd_snapshot!(context, uninstall, @"
    success: true
    exit_code: 0
    ----- stdout -----
    Unregistered `pre-commit` and `pre-push` from this repository

    ----- stderr -----
    ");
}

/// A repository hook is registered directly in the shared config. Removing it
/// must preserve other events, their stdin, and the user's hook settings.
#[test]
fn repository_config_hook_lifecycle() -> anyhow::Result<()> {
    let context = TestEnv::new()
        .with_file(
            "launcher.sh",
            indoc! {r#"
        case "$2" in
            --hook-type=commit-msg) head -n 1 "$4" >> "$PREK_HOME/calls" ;;
            --hook-type=pre-push) echo "$4 $5" >> "$PREK_HOME/calls"; cat >> "$PREK_HOME/calls" ;;
            *) exit 1 ;;
        esac
    "#},
        )
        .init_git();
    if !context.git().supports_config_hooks() {
        context.install().assert().success();
        assert!(context.child(".git/hooks/pre-commit").is_file());
        return Ok(());
    }
    context
        .git()
        .add(".")
        .commit("initial")
        .run(["worktree", "add", "--detach", "linked"]);
    let linked = context.child("linked");
    context.write_executable_file(
        ".git/hooks/commit-msg",
        indoc! {r#"
            #!/bin/sh
            echo directory >> "$PREK_HOME/calls"
        "#},
    );
    for _ in 0..2 {
        context
            .install()
            .args([
                "--hook-command",
                "sh launcher.sh",
                "-t",
                "commit-msg",
                "-t",
                "pre-push",
            ])
            .assert()
            .success();
    }
    cmd_snapshot!(context, context.git().command()
        .args(["config", "--local", "--get", "hook.prek-managed-commit-msg.event"]), @"
    success: true
    exit_code: 0
    ----- stdout -----
    commit-msg

    ----- stderr -----
    ");
    context.git().run([
        "config",
        "--local",
        "hook.prek-managed-commit-msg.enabled",
        "true",
    ]);
    let calls = context.home_dir().join("calls");
    context
        .git_at(&linked)
        .run(["commit", "-qm", "from linked", "--allow-empty"]);
    assert_snapshot!(fs_err::read_to_string(&calls)?, @"
    from linked
    directory
    ");

    context
        .uninstall()
        .current_dir(&linked)
        .args(["-t", "commit-msg", "-t", "commit-msg"])
        .assert()
        .success();
    context
        .git()
        .run(["commit", "-qm", "after removal", "--allow-empty"]);
    context.write_file("refs", "two refs\n");
    context.git().run([
        "hook",
        "run",
        "--to-stdin=refs",
        "pre-push",
        "--",
        "origin",
        "remote-url",
    ]);
    assert_snapshot!(fs_err::read_to_string(&calls)?, @"
    from linked
    directory
    directory
    origin remote-url
    two refs
    ");
    context.uninstall().args(["--all"]).assert().success();
    cmd_snapshot!(context, context.git().command()
        .args(["config", "--local", "--get", "hook.prek-managed-commit-msg.enabled"]), @"
    success: true
    exit_code: 0
    ----- stdout -----
    true

    ----- stderr -----
    ");
    context
        .git()
        .command()
        .args(["hook", "list", "pre-push"])
        .assert()
        .code(1);
    Ok(())
}

/// Installing across backends must preserve an older shim and its legacy hook.
/// A reserved name in user config must also leave a multi-event install unapplied.
#[test]
fn config_hook_conflicts() {
    let context = TestEnv::new().init_git();
    if !context.git().supports_config_hooks() {
        return;
    }
    let original = indoc! {"
        #!/bin/sh
        echo original
    "};
    context.write_executable_file(".git/hooks/commit-msg", original);
    context
        .install_shims()
        .args(["-t", "commit-msg"])
        .assert()
        .success();
    context
        .install()
        .args(["-t", "pre-commit", "-t", "commit-msg"])
        .assert()
        .success();
    context.git().run(["hook", "list", "pre-commit"]);
    assert!(!context.child(".git/hooks/pre-commit").exists());
    context
        .git()
        .command()
        .args(["config", "--get", "hook.prek-managed-commit-msg.command"])
        .assert()
        .code(1);
    context
        .uninstall()
        .args(["-t", "pre-commit", "-t", "commit-msg"])
        .assert()
        .success();
    context
        .git()
        .command()
        .args(["hook", "list", "pre-commit"])
        .assert()
        .code(1);
    assert_eq!(context.read(".git/hooks/commit-msg"), original);

    context
        .git()
        .run(["config", "hook.prek-managed-commit-msg.event", "pre-push"])
        .run([
            "config",
            "hook.prek-managed-commit-msg.command",
            "echo retained",
        ]);
    let mut install = context.install();
    install.args(["-t", "pre-commit", "-t", "commit-msg"]);
    cmd_snapshot!(context, install, @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: Git setting `hook.prek-managed-commit-msg.event` in `file:.git/config` already uses a hook name reserved by prek.
    ");
    context
        .git()
        .command()
        .args(["hook", "list", "pre-commit"])
        .assert()
        .code(1);
    cmd_snapshot!(context, context.git().command().args(["hook", "run", "pre-push"]), @"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    retained
    ");
    // A different friendly name may start with the same prefix.
    context
        .git()
        .run([
            "config",
            "hook.prek-managed-pre-commit.audit.event",
            "pre-commit",
        ])
        .run([
            "config",
            "hook.prek-managed-pre-commit.audit.command",
            "echo audit",
        ]);
    context
        .install()
        .arg("--allow-missing-config")
        .assert()
        .success();
    cmd_snapshot!(context, context.git().command().args(["hook", "run", "pre-commit"]), @"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    audit
    ");
    cmd_snapshot!(context, context.install_shims(), @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: `pre-commit` is already registered in Git config. Run `prek uninstall --hook-type pre-commit` before installing a shim.
    ");
}
