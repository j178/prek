use anyhow::Result;
use assert_cmd::assert::OutputAssertExt;
use assert_fs::prelude::*;

use crate::common::{TestEnv, cmd_snapshot};

fn with_remote_fetch_error_filters(context: TestEnv) -> TestEnv {
    context.with_filters([
        (
            r"Command `[^`]*git(?:\.exe)? fetch origin --tags`",
            "Command `[GIT] fetch origin --tags`",
        ),
        (
            r"fatal: unable to access 'https://notexistentatallnevergonnahappen\.com/nonexistent/repo/':.*",
            r"fatal: unable to access 'https://notexistentatallnevergonnahappen.com/nonexistent/repo/': [error]",
        ),
    ])
}

/// Cloning and updating can use temporary worktrees, but trying the source
/// directory directly must still respect the user's ownership checks.
#[test]
fn trust_only_temporary_worktrees() -> Result<()> {
    let context = TestEnv::new();
    let hooks = context.create_hook_repo(
        "hooks",
        "- {id: check, name: Check, entry: git rev-parse --show-toplevel, language: system}",
    );
    let source = hooks.path().to_path_buf();
    let context = context
        .with_config(hooks.build_hook_config("check"))
        .init_git();
    let project = context.git().rev_parse("--show-toplevel")?;
    let env = [
        ("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1"),
        ("GIT_CONFIG_COUNT", "2"),
        ("GIT_CONFIG_KEY_0", "safe.directory"),
        ("GIT_CONFIG_VALUE_0", ""),
        ("GIT_CONFIG_KEY_1", "safe.directory"),
        ("GIT_CONFIG_VALUE_1", project.as_str()),
    ];

    // Older Git versions ignore either the simulated ownership or the command-scoped exception.
    let mut probe = context.git().command();
    probe.envs(env).args(["rev-parse", "--git-dir"]);
    if !probe.output()?.status.success() || probe.current_dir(&source).output()?.status.success() {
        return Ok(());
    }

    context.run().envs(env).assert().success();
    context.update().envs(env).assert().success();
    context
        .try_repo()
        .arg(source)
        .args(["--rev", "HEAD"])
        .envs(env)
        .assert()
        .code(2);
    Ok(())
}

/// Use same repo multiple times, with same or different revisions.
#[test]
fn same_repo() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: https://github.com/pre-commit/pre-commit-hooks
            rev: v5.0.0
            hooks:
              - id: trailing-whitespace
          - repo: https://github.com/pre-commit/pre-commit-hooks
            rev: v5.0.0
            hooks:
              - id: trailing-whitespace
          - repo: https://github.com/pre-commit/pre-commit-hooks
            rev: v4.6.0
            hooks:
              - id: trailing-whitespace
    "})
        .with_files([
            ("file.txt", "Hello, world!\n"),
            ("valid.json", "{}"),
            ("invalid.json", "{}"),
            ("main.py", r#"print "abc"  "#),
        ])
        .init_git();

    cmd_snapshot!(context, context.run(), @r"
    success: false
    exit_code: 1
    ----- stdout -----
    trim trailing whitespace.................................................Failed
    - hook id: trailing-whitespace
    - description: trims trailing whitespace
    - exit code: 1
    - files were modified by this hook

      Fixing main.py
    trim trailing whitespace.................................................Passed
    trim trailing whitespace.................................................Passed

    ----- stderr -----
    ");
}

/// A local hook can read a shared config file alongside a project file.
#[test]
fn local_hook_path_placeholders() -> Result<()> {
    let context = TestEnv::new()
        .with_file("project.txt", "expected")
        .init_git();
    let shared = context.home_dir().child("shared rules");
    shared.child("rules.txt").write_str("expected")?;
    let config = shared.child(".pre-commit-config.yaml");
    config.write_str(indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: hook-repo-local
                name: local
                language: system
                entry: git -C "{hook_repo}" diff --no-index "{config_dir}/rules.txt" project.txt
                always_run: true
                pass_filenames: false
    "#})?;

    cmd_snapshot!(context, context.run().arg("-c").arg(config.path()), @r#"
    success: true
    exit_code: 0
    ----- stdout -----
    local....................................................................Passed

    ----- stderr -----
    "#);
    Ok(())
}

/// Configured args locate both the shared rules and the pinned checkout using the upstream entry.
#[test]
fn remote_hook_path_placeholders() -> Result<()> {
    let context = TestEnv::new().init_git();
    let hook_repo = context
        .create_hook_repo(
            "hook-repo-placeholder",
            indoc::indoc! {r"
            - id: hook-repo-remote
              name: remote
              language: system
              entry: git diff --no-index
              always_run: true
              pass_filenames: false
        "},
        )
        .with_file("upstream.txt", "expected")
        .build();

    let shared = context.home_dir().child("shared rules");
    shared.child("rules.txt").write_str("expected")?;
    let config = shared.child(".pre-commit-config.yaml");
    config.write_str(&indoc::formatdoc! {r"
        repos:
          - repo: '{}'
            rev: v1.0.0
            hooks:
              - id: hook-repo-remote
                args: ['{{hook_repo}}/upstream.txt', '{{config_dir}}/rules.txt']
    ", hook_repo})?;

    cmd_snapshot!(context, context.run().arg("-c").arg(config.path()), @r#"
    success: true
    exit_code: 0
    ----- stdout -----
    remote...................................................................Passed

    ----- stderr -----
    "#);
    Ok(())
}

/// Initialize a repo that does not exist.
#[test]
fn init_nonexistent_repo() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: https://notexistentatallnevergonnahappen.com/nonexistent/repo
            rev: v1.0.0
            hooks:
              - id: nonexistent
                name: nonexistent
        "})
        .init_git();

    let context = with_remote_fetch_error_filters(context);

    cmd_snapshot!(context, context.run(), @r#"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: Failed to init hooks
      caused by: Failed to clone repo `https://notexistentatallnevergonnahappen.com/nonexistent/repo`
      caused by: Command `[GIT] fetch origin --tags` exited with an error:

    [status]
    exit status: 128

    [stderr]
    fatal: unable to access 'https://notexistentatallnevergonnahappen.com/nonexistent/repo/': [error]
    "#);
}

#[test]
fn skipped_remote_repo_is_not_cloned() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: builtin
            hooks:
              - id: end-of-file-fixer

          - repo: https://notexistentatallnevergonnahappen.com/nonexistent/repo
            rev: v1.0.0
            hooks:
              - id: ruff-check
        "})
        .init_git();

    cmd_snapshot!(context,
        context.run().arg("--all-files").arg("--skip").arg("ruff-check"),
        @r"
    success: true
    exit_code: 0
    ----- stdout -----
    fix end of files.........................................................Passed

    ----- stderr -----
    "
    );
}

#[test]
fn skipped_same_key_remote_repo_entry_is_not_initialized() {
    let context = TestEnv::new().init_git();
    let hook_repo = context
        .create_hook_repo(
            "duplicate-key-hook",
            indoc::indoc! {r"
        - id: test-hook
          name: Test Hook
          entry: echo ok
          language: system
          always_run: true
    "},
        )
        .build();

    context.write_config(indoc::formatdoc! {r"
        repos:
          - repo: {repo}
            rev: v1.0.0
            hooks:
              - id: missing-hook

          - repo: {repo}
            rev: v1.0.0
            hooks:
              - id: test-hook
    ", repo = hook_repo});
    context.git().add(".");

    context
        .run()
        .arg("--all-files")
        .arg("--skip")
        .arg("missing-hook")
        .assert()
        .success();
}

#[test]
fn required_group_excluded_remote_repo_is_not_cloned() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: builtin
            hooks:
              - id: end-of-file-fixer
                groups: [ci, fast]

          - repo: https://notexistentatallnevergonnahappen.com/nonexistent/repo
            rev: v1.0.0
            hooks:
              - id: ruff-check
                groups: [ci]
        "})
        .init_git();

    cmd_snapshot!(context,
        context
            .run()
            .arg("--all-files")
            .arg("--require-group")
            .arg("ci")
            .arg("--require-group")
            .arg("fast"),
        @r"
    success: true
    exit_code: 0
    ----- stdout -----
    fix end of files.........................................................Passed

    ----- stderr -----
    "
    );
}

#[test]
fn unmatched_skip_does_not_suppress_remote_clone() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: builtin
            hooks:
              - id: end-of-file-fixer

          - repo: https://notexistentatallnevergonnahappen.com/nonexistent/repo
            rev: v1.0.0
            hooks:
              - id: ruff-check
        "})
        .init_git();

    let context = with_remote_fetch_error_filters(context);

    cmd_snapshot!(
        context,
        context.run().arg("--all-files").arg("--skip").arg("other-hook"),
        @r#"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: Failed to init hooks
      caused by: Failed to clone repo `https://notexistentatallnevergonnahappen.com/nonexistent/repo`
      caused by: Command `[GIT] fetch origin --tags` exited with an error:

    [status]
    exit status: 128

    [stderr]
    fatal: unable to access 'https://notexistentatallnevergonnahappen.com/nonexistent/repo/': [error]
    "#
    );
}

/// Test reusing hook environments only when dependencies are exactly same. (ignore order)
#[test]
fn reuse_env() -> Result<()> {
    let context = TestEnv::new()
        .with_file(
            "local_pkg/setup.py",
            indoc::indoc! {r#"
        from setuptools import setup

        setup(
            name="local-pkg",
            version="0.1.0",
            py_modules=["local_pkg"],
        )
    "#},
        )
        .with_file(
            "local_pkg/local_pkg.py",
            "def hello():\n     print('hello')\n",
        )
        .init_git();
    let pkg_dir = context.child("local_pkg");

    let dependency = serde_json::to_string(&std::path::absolute(pkg_dir.path())?)?;
    context.write_config(indoc::formatdoc! {r#"
    repos:
      - repo: local
        hooks:
          - id: reuse-env
            name: reuse-env
            language: python
            entry: python -c "import local_pkg; local_pkg.hello()"
            pass_filenames: false
            additional_dependencies: [{dependency}]
            verbose: true
    "#});
    context.git().add(".");

    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    reuse-env................................................................Passed
    - hook id: reuse-env
    - duration: [TIME]

      hello

    ----- stderr -----
    ");

    // Remove dependencies, so the environment should not be reused.
    context.write_config(indoc::indoc! {r#"
    repos:
      - repo: local
        hooks:
          - id: reuse-env
            name: reuse-env
            language: python
            entry: python -c "print('ok')"
            pass_filenames: false
            verbose: true
    "#});
    context.git().add(".");

    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    reuse-env................................................................Passed
    - hook id: reuse-env
    - duration: [TIME]

      ok

    ----- stderr -----
    ");

    // There should be two hook environments.
    assert_eq!(context.home_dir().child("hooks").read_dir()?.count(), 2);

    Ok(())
}
