use std::path::Path;

use assert_cmd::assert::OutputAssertExt;
use indoc::{formatdoc, indoc};
use insta::assert_snapshot;

use crate::common::{TestEnv, cmd_snapshot};

mod common;

/// A bare mirror can push with a global hook, even when it has no project or
/// the registration pins a config that is unavailable on this machine.
#[test]
fn global_pre_push_skips_bare_repositories() {
    let context = TestEnv::new().init_git();
    if !context.git().supports_config_hooks() {
        return;
    }
    context
        .git()
        .run(["commit", "--allow-empty", "-m", "initial"])
        .run(["clone", "--bare", ".", "mirror.git"]);
    let mirror = context.child("mirror.git");
    let global = context.home_dir().join("gitconfig");
    let mut install = context.install();
    install.env("GIT_CONFIG_GLOBAL", &global).args([
        "--scope",
        "global",
        "--hook-type",
        "pre-push",
    ]);
    install.assert().success();

    // A launcher may invoke the registered hook without Git's exported GIT_DIR.
    context
        .command()
        .current_dir(&mirror)
        .env_remove("GIT_DIR")
        .args([
            "hook-impl",
            "--from-global",
            "--hook-type=pre-push",
            "--",
            "origin",
            "..",
        ])
        .assert()
        .success();

    let push = |refspec: &str| {
        let mut cmd = context.git_at(&mirror).command();
        cmd.env("GIT_CONFIG_GLOBAL", &global)
            .args(["push", "--quiet", "..", refspec]);
        cmd
    };
    push("HEAD:refs/heads/from-mirror").assert().success();
    install
        .args(["--config", "missing.toml"])
        .assert()
        .success();
    cmd_snapshot!(context, push("HEAD:refs/heads/from-mirror-pinned"), @"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    ");
}

/// A global hook discovers the committing repository or uses a pinned config.
/// A repository can disable the event or override its command with a narrower installation.
#[test]
fn global_hook_lifecycle() -> anyhow::Result<()> {
    let context = TestEnv::new();
    let outside = context.work_dir().path();
    let global = context.home_dir().join("gitconfig");
    // A dotfile manager can create this link before its target exists.
    #[cfg(unix)]
    fs_err::os::unix::fs::symlink("dotfile", &global)?;
    let calls = context.home_dir().join("calls");
    let prek = |cwd: &Path, args: &[&str]| {
        let mut cmd = context.command();
        cmd.current_dir(cwd)
            .env("GIT_CONFIG_GLOBAL", &global)
            .args(args);
        cmd
    };
    let git = |cwd: &Path, args: &[&str]| {
        let mut cmd = context.git_at(cwd).command();
        cmd.env("GIT_CONFIG_GLOBAL", &global).args(args);
        cmd
    };
    let manage = |cwd: &Path, args: &[&str]| {
        prek(cwd, args).assert().success();
    };
    git(outside, &["init", "project"]).assert().success();
    let project = context.child("project");
    let mut install = prek(outside, &["install", "--scope", "global"]);
    if !context.git_at(&project).supports_config_hooks() {
        install.assert().failure();
        assert!(!global.exists());
        return Ok(());
    }
    let config = |label: &str| {
        formatdoc! {r#"
            [[repos]]
            repo = "local"
            [[repos.hooks]]
            id = "record"
            name = "record"
            language = "system"
            entry = """sh -c 'echo {label} >> "$PREK_HOME/calls"'"""
            always_run = true
        "#}
    };
    let commit = |cwd: &Path| -> anyhow::Result<String> {
        git(cwd, &["commit", "--allow-empty", "-qm", "run hooks"])
            .assert()
            .success();
        let ran = fs_err::read_to_string(&calls)?.replace("\r\n", "\n");
        fs_err::write(&calls, "")?;
        Ok(ran)
    };
    git(outside, &["init", "empty"]).assert().success();
    let empty = context.child("empty");
    context.write_file("project/prek.toml", config("project"));
    context.write_file(
        "project/nested/prek.toml",
        indoc! {r#"
            default_install_hook_types = ["pre-push"]
            repos = []
        "#},
    );
    fs_err::write(&calls, "")?;
    install.assert().success();
    manage(&project.join("nested"), &["install", "--scope", "global"]);
    git(&project, &["hook", "list", "pre-push"])
        .assert()
        .code(1);
    assert_snapshot!(commit(&project)?, @"project");
    assert_snapshot!(commit(&empty)?, @"");

    context.write_file("personal hooks.toml", config("personal"));
    let pinned = [
        "install",
        "--scope",
        "global",
        "--config",
        "personal hooks.toml",
    ];
    manage(outside, &pinned);
    assert_snapshot!(commit(&project)?, @"personal");

    let enabled = "hook.prek-managed-pre-commit.enabled";
    git(&project, &["config", "--local", enabled, "false"])
        .assert()
        .success();
    assert_snapshot!(commit(&project)?, @"");
    assert_snapshot!(commit(&empty)?, @"personal");
    manage(&project, &["install"]);
    assert_snapshot!(commit(&project)?, @"");
    git(&project, &["config", "--local", "--unset", enabled])
        .assert()
        .success();
    assert_snapshot!(commit(&project)?, @"project");
    git(&project, &["worktree", "add", "--detach", "../linked"])
        .assert()
        .success();
    let linked = context.child("linked");
    manage(
        &linked,
        &[
            "install",
            "--hook-command",
            r#"sh -c 'echo linked >> "$PREK_HOME/calls"'"#,
        ],
    );
    assert_snapshot!(commit(&linked)?, @"linked");
    manage(&linked, &["uninstall"]);
    manage(&project, &["uninstall"]);
    assert_snapshot!(commit(&linked)?, @"personal");

    // A shim installed for an older Git client still owns its event.
    manage(&project, &["install", "--git-dir", ".git"]);
    assert_snapshot!(commit(&project)?, @"project");
    fs_err::remove_file(context.child("personal hooks.toml"))?;
    cmd_snapshot!(context, git(&empty, &["hook", "run", "pre-commit"]), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: config file not found: `[TEMP_DIR]/personal hooks.toml`

    hint: To retry without a configuration, run `PREK_ALLOW_NO_CONFIG=1 git ...`.
    hint: Reinstall the hook with `--allow-missing-config` to skip prek whenever the configuration is missing.
    hint: Uninstall this hook with `prek uninstall --scope global --hook-type pre-commit`.
    ");
    prek(outside, &pinned)
        .args(["--hook-type", "pre-commit", "--allow-missing-config"])
        .assert()
        .success();
    assert_snapshot!(commit(&empty)?, @"");
    manage(outside, &["uninstall", "--scope", "global", "--all"]);
    git(&empty, &["hook", "list", "pre-commit"])
        .assert()
        .code(1);
    assert_snapshot!(commit(&project)?, @"project");
    #[cfg(unix)]
    assert!(global.is_symlink());
    Ok(())
}

/// Register directly in the active global file. Even if ~/.gitconfig appears
/// later, uninstall must preserve the user's hook settings and included hooks.
#[test]
fn global_hook_preserves_user_config() -> anyhow::Result<()> {
    let context = TestEnv::new();
    let home = context.home_dir();
    let xdg = home.join("xdg");
    let git_dir = xdg.join("git");
    fs_err::create_dir_all(&git_dir)?;
    let isolated = |mut cmd: std::process::Command| {
        cmd.env("HOME", home.path())
            .env("XDG_CONFIG_HOME", &xdg)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_CONFIG_GLOBAL");
        cmd
    };
    isolated(context.git().command())
        .arg("init")
        .assert()
        .success();
    if !context.git().supports_config_hooks() {
        return Ok(());
    }
    let parent = git_dir.join("config");
    let original = indoc! {r#"
        [include]
            path = personal.config
        [hook "prek-managed-pre-commit"]
            enabled = true
        [hook "prek-managed-pre-push"]
            event = pre-push
            command = true
    "#};
    fs_err::write(&parent, original)?;
    fs_err::write(
        git_dir.join("personal.config"),
        indoc! {r#"
            [hook "prek-managed-commit-msg"]
                event = commit-msg
                command = true
        "#},
    )?;
    let install = || {
        let mut cmd = isolated(context.install());
        cmd.args(["--scope", "global"]);
        cmd
    };
    let mut conflicting = install();
    conflicting.args(["--hook-type", "pre-commit", "--hook-type", "commit-msg"]);
    cmd_snapshot!(context, conflicting, @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: Git setting `hook.prek-managed-commit-msg.event` in `file:[HOME]/xdg/git/personal.config` already uses a hook name reserved by prek.
    ");
    assert_eq!(fs_err::read_to_string(&parent)?, original);
    cmd_snapshot!(context, install().arg("--hook-type=pre-push"), @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: Git setting `hook.prek-managed-pre-push.event` in `file:[HOME]/xdg/git/config` already uses a hook name reserved by prek.
    ");
    install()
        .args(["--hook-type=pre-commit", "--hook-type=post-merge"])
        .assert()
        .success();
    cmd_snapshot!(context, isolated(context.git().command())
        .args(["config", "--file"])
        .arg(&parent)
        .args(["--get", "hook.prek-managed-pre-commit.event"]), @"
    success: true
    exit_code: 0
    ----- stdout -----
    pre-commit

    ----- stderr -----
    ");
    assert_eq!(
        fs_err::read_dir(&git_dir)?.count(),
        2,
        "only the global config and personal.config should exist"
    );
    let user = home.join(".gitconfig");
    assert!(!user.exists());
    let user_config = indoc! {"
        [user]
            name = Someone
    "};
    fs_err::write(&user, user_config)?;
    isolated(context.uninstall())
        .args(["--scope", "global", "--all"])
        .assert()
        .success();
    assert_eq!(fs_err::read_to_string(&parent)?, original);
    assert_eq!(fs_err::read_to_string(user)?, user_config);
    isolated(context.git().command())
        .args(["hook", "list", "pre-commit"])
        .assert()
        .code(1);
    isolated(context.git().command())
        .args(["hook", "run", "commit-msg"])
        .assert()
        .success();
    Ok(())
}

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

    hint: Run `prek install --scope repo` from `[TEMP_DIR]/` to include all projects in this checkout.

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
        .args(["--scope", "repo", "-t", "commit-msg", "-t", "commit-msg"])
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
    error: `pre-commit` is already registered in Git config. Run `prek uninstall --scope repo --hook-type pre-commit` before installing a shim.
    ");
}

/// A new worktree copies its source's private registrations. Each checkout
/// can then update or uninstall its copy and fall back to the repository hook.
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
    // The first private install in the main checkout must keep its migrated
    // core.worktree setting in the same file as the hook.
    install(
        main,
        &[
            "--scope",
            "worktree",
            "--hook-command",
            "sh launcher.sh main",
        ],
    );
    cmd_snapshot!(context, context.git().command()
        .args(["config", "--worktree", "--get", "core.worktree"]), @"
    success: true
    exit_code: 0
    ----- stdout -----
    [TEMP_DIR]/

    ----- stderr -----
    ");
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
    assert_snapshot!(take_calls()?, @"A post-checkout");
    checkout(&b);
    assert_snapshot!(take_calls()?, @"");
    assert_snapshot!(commit(&a)?, @"project");
    assert_snapshot!(commit(&b)?, @"project");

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
    assert_snapshot!(take_calls()?, @"
    A post-checkout
    repo post-checkout
    ");
    assert_snapshot!(commit(&a)?, @"
    project
    repo commit-msg
    ");
    assert_snapshot!(commit(&b)?, @"
    project
    repo commit-msg
    ");
    context
        .uninstall()
        .current_dir(&b)
        .arg("--hook-type=pre-commit")
        .assert()
        .success();
    assert_snapshot!(commit(&b)?, @"
    repo pre-commit
    repo commit-msg
    ");
    assert_snapshot!(commit(&a)?, @"
    project
    repo commit-msg
    ");

    assert_snapshot!(commit(main)?, @"
    main pre-commit
    repo commit-msg
    ");
    context
        .uninstall()
        .current_dir(&a)
        .args(["-t", "pre-commit"])
        .assert()
        .success();
    assert_snapshot!(commit(&a)?, @"
    repo pre-commit
    repo commit-msg
    ");
    context.uninstall().args(["--all"]).assert().success();
    checkout(&a);
    assert_snapshot!(take_calls()?, @"A post-checkout");
    assert_snapshot!(commit(main)?, @"main pre-commit");
    context
        .uninstall()
        .current_dir(&a)
        .args(["--all"])
        .assert()
        .success();
    checkout(&a);
    assert_snapshot!(take_calls()?, @"");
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
        cmd_snapshot!(context, private, @"
        success: false
        exit_code: 2
        ----- stdout -----

        ----- stderr -----
        error: Worktree-scoped hooks require Git 2.54 or later. To install for all worktrees, run `prek install --scope repo`.
        ");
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
    cmd_snapshot!(context, private, @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: Git already runs a shim at `[TEMP_DIR]/.git/hooks/commit-msg`. To register `commit-msg` for this worktree, first remove the existing shim with `prek uninstall --scope repo --hook-type commit-msg` in the checkout that owns it.
    ");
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
    assert_snapshot!(fs_err::read_to_string(context.home_dir().join("calls"))?, @"
    private
    shared
    ");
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
        indoc! {r#"
            [hook "dormant"]
                event = pre-push
                command = false
        "#},
    )?;
    cmd_snapshot!(context, context.install().current_dir(&checkout), @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: Enabling worktree configuration would activate existing settings in `[TEMP_DIR]/bare.git/config.worktree`. Review that file and enable `extensions.worktreeConfig` before retrying.
    ");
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
