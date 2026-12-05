use std::path::Path;

use assert_cmd::assert::OutputAssertExt;
use indoc::{formatdoc, indoc};

use crate::common::{TestEnv, cmd_snapshot};

mod common;

/// A global hook discovers the committing repository or uses a pinned config.
/// A repository can disable the event or override its command with a narrower installation.
#[test]
fn global_hook_lifecycle() -> anyhow::Result<()> {
    let context = TestEnv::new();
    let outside = context.work_dir().path();
    let global = context.home_dir().join("gitconfig");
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
    assert_eq!(commit(&project)?, "project\n");
    assert_eq!(commit(&empty)?, "");

    context.write_file("personal hooks.toml", config("personal"));
    let pinned = [
        "install",
        "--scope",
        "global",
        "--config",
        "personal hooks.toml",
    ];
    manage(outside, &pinned);
    assert_eq!(commit(&project)?, "personal\n");

    let enabled = "hook.prek-managed-pre-commit.enabled";
    git(&project, &["config", "--local", enabled, "false"])
        .assert()
        .success();
    assert_eq!(commit(&project)?, "");
    assert_eq!(commit(&empty)?, "personal\n");
    manage(&project, &["install"]);
    assert_eq!(commit(&project)?, "");
    git(&project, &["config", "--local", "--unset", enabled])
        .assert()
        .success();
    assert_eq!(commit(&project)?, "project\n");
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
    assert_eq!(commit(&linked)?, "linked\n");
    manage(&linked, &["uninstall"]);
    manage(&project, &["uninstall"]);
    assert_eq!(commit(&linked)?, "personal\n");

    // A shim installed for an older Git client still owns its event.
    manage(&project, &["install", "--git-dir", ".git"]);
    assert_eq!(commit(&project)?, "project\n");
    fs_err::remove_file(context.child("personal hooks.toml"))?;
    cmd_snapshot!(context, git(&empty, &["hook", "run", "pre-commit"]), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    error: config file not found: `[TEMP_DIR]/personal hooks.toml`

    hint: Run `PREK_ALLOW_NO_CONFIG=1 git ...` to continue without a configuration this time.
    hint: Reinstall the hook with `--allow-missing-config` to skip prek whenever the configuration is missing.
    hint: Uninstall this hook with `prek uninstall --scope global --hook-type pre-commit`.
    ");
    prek(outside, &pinned)
        .args(["--hook-type", "pre-commit", "--allow-missing-config"])
        .assert()
        .success();
    assert_eq!(commit(&empty)?, "");
    manage(outside, &["uninstall", "--scope", "global", "--all"]);
    git(&empty, &["hook", "list", "pre-commit"])
        .assert()
        .code(1);
    assert_eq!(commit(&project)?, "project\n");
    Ok(())
}

/// If ~/.gitconfig appears after an XDG installation, uninstall must still clean
/// up the original file and preserve the user's own included hook definitions.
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
    let original = indoc! {"
        [include]
            path = personal.config
    "};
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
    install().assert().success();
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
