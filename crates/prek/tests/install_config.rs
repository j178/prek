use std::path::Path;

use assert_cmd::assert::OutputAssertExt;
use indoc::indoc;

use crate::common::{TestEnv, cmd_snapshot};

mod common;

/// A real commit in another checkout must run one registered launcher and the
/// existing directory hook. Removing one event must preserve the others and their stdin.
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
        "#!/bin/sh\necho directory >> \"$PREK_HOME/calls\"\n",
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
    let calls = context.home_dir().join("calls");
    context
        .git_at(&linked)
        .run(["commit", "-qm", "from linked", "--allow-empty"]);
    assert_eq!(
        fs_err::read_to_string(&calls)?.lines().collect::<Vec<_>>(),
        ["from linked", "directory"]
    );

    context
        .uninstall()
        .current_dir(&linked)
        .args(["--scope", "repo", "-t", "commit-msg"])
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
    assert_eq!(
        fs_err::read_to_string(&calls)?.lines().collect::<Vec<_>>(),
        [
            "from linked",
            "directory",
            "directory",
            "origin remote-url",
            "two refs"
        ]
    );
    context.uninstall().args(["--all"]).assert().success();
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
    context.write_executable_file(".git/hooks/commit-msg", "#!/bin/sh\necho original\n");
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
    assert_eq!(
        context.read(".git/hooks/commit-msg"),
        "#!/bin/sh\necho original\n"
    );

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
    context
        .git()
        .command()
        .args(["hook", "run", "pre-push"])
        .assert()
        .success()
        .stderr(predicates::str::contains("retained"));
    context.install().assert().success();
    cmd_snapshot!(context, context.install_shims(), @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: `pre-commit` is already registered in Git config. Run `prek uninstall --scope repo --hook-type pre-commit` before installing a shim.
    ");
}

/// Each worktree inherits repository hooks and can override and restore individual events.
#[test]
fn worktree_overrides_repository_events() -> anyhow::Result<()> {
    let context = TestEnv::new()
        .with_file(
            "prek.toml",
            indoc! {r#"
            [[repos]]
            repo = "local"
            [[repos.hooks]]
            id = "record"
            name = "record"
            language = "system"
            entry = "sh project.sh"
            always_run = true
            stages = ["pre-commit"]
        "#},
        )
        .with_file("project.sh", "echo project >> \"$PREK_HOME/calls\"\n")
        .with_file(
            "launcher.sh",
            indoc! {r#"
            label=$1
            shift
            case "$2" in
                --hook-type=post-checkout) test "$#" = 6 && test "$6" = 1 || exit 1 ;;
                --hook-type=commit-msg) test -f "$4" || exit 1 ;;
            esac
            echo "$label ${2#--hook-type=}" >> "$PREK_HOME/calls"
        "#},
        )
        .init_git();
    if !context.git().supports_config_hooks() {
        return Ok(());
    }
    context
        .git()
        .add(".")
        .commit("initial")
        .run(["worktree", "add", "--detach", "a"]);
    let (main, a, b) = (
        context.work_dir().path(),
        context.child("a"),
        context.child("b"),
    );
    context
        .git()
        .command()
        .args(["config", "core.worktree"])
        .arg(main)
        .assert()
        .success();
    let calls = context.home_dir().join("calls");
    let take_calls = || -> anyhow::Result<String> {
        let output = fs_err::read_to_string(&calls)?.replace("\r\n", "\n");
        fs_err::write(&calls, "")?;
        Ok(output)
    };
    let commit = |cwd: &Path| -> anyhow::Result<String> {
        context
            .git_at(cwd)
            .run(["commit", "--allow-empty", "-m", "check hooks"]);
        take_calls()
    };
    let install = |cwd: &Path, args: &[&str]| {
        context
            .install()
            .current_dir(cwd)
            .args(args)
            .assert()
            .success();
    };
    let checkout = |cwd: &Path| {
        context.git_at(cwd).run(["checkout", "--detach", "HEAD"]);
    };
    context
        .command()
        .arg("init")
        .current_dir(&a)
        .assert()
        .success();
    install(&a, &[]);
    context
        .git_at(&a)
        .run(["worktree", "add", "--detach", "../b"]);
    install(
        &a,
        &["-t", "post-checkout", "--hook-command", "sh launcher.sh A"],
    );
    assert_eq!(
        dunce::canonicalize(context.git_at(&a).rev_parse("--show-toplevel")?)?,
        dunce::canonicalize(&a)?
    );
    checkout(&a);
    assert_eq!(take_calls()?, "A post-checkout\n");
    checkout(&b);
    assert_eq!(take_calls()?, "");
    assert_eq!(commit(&a)?, "project\n");
    assert_eq!(commit(&b)?, "");

    install(
        &b,
        &[
            "--scope",
            "repo",
            "-t",
            "pre-commit",
            "-t",
            "commit-msg",
            "-t",
            "post-checkout",
            "--hook-command",
            "sh launcher.sh repo",
        ],
    );
    checkout(&a);
    checkout(&b);
    assert_eq!(take_calls()?, "A post-checkout\nrepo post-checkout\n");
    assert_eq!(commit(&a)?, "project\nrepo commit-msg\n");
    assert_eq!(commit(&b)?, "repo pre-commit\nrepo commit-msg\n");

    install(
        main,
        &[
            "--scope",
            "worktree",
            "--hook-command",
            "sh launcher.sh main",
        ],
    );
    assert_eq!(commit(main)?, "main pre-commit\nrepo commit-msg\n");
    context
        .uninstall()
        .current_dir(&a)
        .args(["-t", "pre-commit"])
        .assert()
        .success();
    assert_eq!(commit(&a)?, "repo pre-commit\nrepo commit-msg\n");
    context.uninstall().args(["--all"]).assert().success();
    checkout(&a);
    assert_eq!(take_calls()?, "A post-checkout\n");
    assert_eq!(commit(main)?, "main pre-commit\n");
    context
        .uninstall()
        .current_dir(&a)
        .args(["--all"])
        .assert()
        .success();
    checkout(&a);
    assert_eq!(take_calls()?, "");
    Ok(())
}

/// A shared shim would double-run a private hook in another worktree. Once
/// that checkout uses a separate hooksPath, the same shim is safe to install.
#[test]
fn shared_shim_checks_other_worktrees() -> anyhow::Result<()> {
    let context = TestEnv::new().with_file("tracked", "").init_git();
    context
        .git()
        .add(".")
        .commit("initial")
        .run(["worktree", "add", "--detach", "linked"]);
    let linked = context.child("linked");
    context
        .install_shims()
        .args(["-t", "commit-msg", "--allow-missing-config"])
        .assert()
        .success();
    let shared = context.read(".git/hooks/commit-msg");
    context
        .uninstall()
        .current_dir(&linked)
        .args(["-t", "commit-msg"])
        .assert()
        .success();
    assert_eq!(context.read(".git/hooks/commit-msg"), shared);

    let mut private = context.install();
    private.current_dir(&linked).args(["-t", "commit-msg"]);
    if !context.git().supports_config_hooks() {
        private
            .assert()
            .failure()
            .stderr(predicates::str::contains("prek install --scope repo"));
        assert_eq!(context.read(".git/hooks/commit-msg"), shared);
        context
            .install()
            .current_dir(&linked)
            .args(["--scope", "repo", "-t", "pre-push"])
            .assert()
            .success();
        assert!(context.child(".git/hooks/pre-push").is_file());
        return Ok(());
    }
    private.assert().failure().stderr(predicates::str::contains(
        "prek uninstall --scope repo --hook-type commit-msg",
    ));
    assert_eq!(context.read(".git/hooks/commit-msg"), shared);
    context
        .install()
        .current_dir(&linked)
        .args([
            "--hook-command",
            r#"sh -c 'echo private >> "$PREK_HOME/calls"'"#,
        ])
        .assert()
        .success();
    cmd_snapshot!(context, context.install_shims(), @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: `pre-commit` is already registered for the worktree at `linked`. Run `prek uninstall --scope worktree --hook-type pre-commit` there before installing a shim in its hooks directory.
    ");
    context
        .git_at(&linked)
        .run(["config", "--worktree", "core.hooksPath", "other-hooks"]);
    context
        .install_shims()
        .args([
            "--hook-command",
            r#"sh -c 'echo shared >> "$PREK_HOME/calls"'"#,
        ])
        .assert()
        .success();
    context
        .git_at(&linked)
        .run(["commit", "--allow-empty", "-m", "private"]);
    context
        .git()
        .run(["commit", "--allow-empty", "-m", "shared"]);
    assert_eq!(
        fs_err::read_to_string(context.home_dir().join("calls"))?
            .lines()
            .collect::<Vec<_>>(),
        ["private", "shared"]
    );
    Ok(())
}

/// Enabling worktree config from a checkout of a bare repository must leave the
/// original repository bare and both current and future linked checkouts usable.
#[test]
fn worktree_install_from_bare_clone() -> anyhow::Result<()> {
    let context = TestEnv::new().with_file("README.md", "hello").init_git();
    if !context.git().supports_config_hooks() {
        return Ok(());
    }
    context
        .git()
        .add(".")
        .commit("initial")
        .run(["clone", "--bare", ".", "bare.git"]);
    let bare = context.child("bare.git");
    let checkout = context.child("checkout");
    context
        .git_at(&bare)
        .run(["worktree", "add", "--detach", "../checkout"]);
    // A dormant hook in the bare repository would become active for a different checkout.
    let dormant = bare.join("config.worktree");
    fs_err::write(
        &dormant,
        "[hook \"dormant\"]\n\tevent = pre-push\n\tcommand = false\n",
    )?;
    context
        .install()
        .current_dir(&checkout)
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "would activate existing settings",
        ));
    context
        .git_at(&bare)
        .command()
        .args(["hook", "list", "pre-push"])
        .assert()
        .code(1);
    fs_err::remove_file(&dormant)?;
    context
        .install()
        .current_dir(&checkout)
        .arg("--allow-missing-config")
        .assert()
        .success();
    assert_eq!(
        context.git_at(&bare).rev_parse("--is-bare-repository")?,
        "true"
    );
    context
        .git_at(&checkout)
        .run(["commit", "--allow-empty", "-m", "scoped"]);
    context
        .git_at(&bare)
        .run(["worktree", "add", "--detach", "../another"]);
    context
        .git_at(context.child("another"))
        .command()
        .args(["hook", "list", "pre-commit"])
        .assert()
        .code(1);
    Ok(())
}
