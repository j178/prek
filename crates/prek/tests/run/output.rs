use anyhow::{Context, Result};
use assert_cmd::assert::OutputAssertExt;
use assert_fs::prelude::*;
use insta::assert_snapshot;
use predicates::prelude::predicate;
use prek_consts::PRE_COMMIT_CONFIG_YAML;
use prek_consts::env_vars::EnvVars;

use crate::common::{TestEnv, bind_filters, cmd_snapshot, run_report_snapshot, snapshot};

/// The next hook must see the previous group's final report, while hook log
/// files remain deferred until execution ends.
#[test]
fn non_tty_reports_completed_priority_groups() -> Result<()> {
    let context = TestEnv::new()
        .with_file("file.txt", "original\n")
        .with_file(
            "check_output.py",
            indoc::indoc! {r"
                from pathlib import Path

                output = Path('.git/stdout').read_text()
                assert output.endswith('- files were modified by this hook\n'), output
                assert not Path('.git/hook.log').exists()
            "},
        )
        .with_config(indoc::indoc! {r#"
            repos:
              - repo: local
                hooks:
                  - id: modify
                    name: Modifies File
                    language: system
                    entry: python3 -c "from pathlib import Path; Path('file.txt').write_text('changed\n'); print('logged output')"
                    always_run: true
                    pass_filenames: false
                    log_file: .git/hook.log
                  - id: check-output
                    name: Checks Previous Report
                    language: system
                    entry: python3 check_output.py
                    always_run: true
                    pass_filenames: false
        "#})
        .init_git();

    context
        .run()
        .args(["--all-files", "--color=never"])
        .stdout(std::fs::File::create(context.child(".git/stdout"))?)
        .assert()
        .code(1)
        .stderr("");

    snapshot!(context, context.read(".git/stdout"), @"
    Modifies File............................................................Failed
    - hook id: modify
    - files were modified by this hook
    Checks Previous Report...................................................Passed
    ");
    assert_eq!(context.read(".git/hook.log"), "logged output");
    Ok(())
}

#[test]
fn run_preserves_stdout_stderr_order() {
    let context = TestEnv::new()
        .with_file(
            "output.py",
            indoc::indoc! {r#"
            import os

            os.write(2, b"__PREK_STDERR_1__\n")
            os.write(1, b"__PREK_STDOUT_1__\n")
            os.write(2, b"__PREK_STDERR_2__\n")
            os.write(1, b"__PREK_STDOUT_2__\n")
        "#},
        )
        .init_git();

    context.write_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - id: output-order
                name: output-order
                language: system
                entry: python3 output.py
                always_run: true
                pass_filenames: false
                verbose: true
    "});
    context.git().add(".");

    cmd_snapshot!(context, context.run().args(["--all-files", "--color=never"]), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    output-order.............................................................Passed
    - hook id: output-order
    - duration: [TIME]

      __PREK_STDERR_1__
      __PREK_STDOUT_1__
      __PREK_STDERR_2__
      __PREK_STDOUT_2__

    ----- stderr -----
    ");
}

#[test]
fn hook_details_include_first_description_line() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: quiet-failure
                name: Check project policy
                description: |-
                  Checks that the project follows its policy.
                  Additional details are not printed.
                language: system
                entry: python3 -c 'raise SystemExit(1)'
                always_run: true
                pass_filenames: false
              - id: verbose-success
                name: Verbose success
                description: This description is printed before the hook output.
                language: system
                entry: python3 -c 'print("specific output")'
                always_run: true
                pass_filenames: false
                verbose: true
    "#})
        .init_git();

    cmd_snapshot!(context, context.run(), @r"
    success: false
    exit_code: 1
    ----- stdout -----
    Check project policy.....................................................Failed
    - hook id: quiet-failure
    - description: Checks that the project follows its policy
    - exit code: 1
    Verbose success..........................................................Passed
    - hook id: verbose-success
    - description: This description is printed before the hook output
    - duration: [TIME]

      specific output

    ----- stderr -----
    ");
}

#[test]
fn run_displays_aliases_for_repeated_hook_ids() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - id: repeated
                alias: repeated-format
                name: Repeated hook
                language: system
                entry: git diff --quiet
                always_run: true
                pass_filenames: false
                verbose: true
              - id: repeated
                alias: repeated-lint
                name: Repeated hook
                language: system
                entry: git diff --quiet
                always_run: true
                pass_filenames: false
                verbose: true
    "})
        .init_git();

    cmd_snapshot!(context, context.run().arg("repeated"), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    Repeated hook............................................................Passed
    - hook id: repeated
    - hook alias: repeated-format
    - duration: [TIME]
    Repeated hook............................................................Passed
    - hook id: repeated
    - hook alias: repeated-lint
    - duration: [TIME]

    ----- stderr -----
    ");
}

/// Test the output format for a hook with a CJK name.
#[test]
fn cjk_hook_name() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - id: trailing-whitespace
                name: 去除行尾空格
                language: system
                entry: python3 -V
              - id: end-of-file-fixer
                name: fix end of files
                language: system
                entry: python3 -V
    "})
        .init_git();

    cmd_snapshot!(context, context.run(), @r#"
    success: true
    exit_code: 0
    ----- stdout -----
    去除行尾空格.............................................................Passed
    fix end of files.........................................................Passed

    ----- stderr -----
    "#);
}

#[test]
fn hide_status_config_precedence() {
    let config = indoc::indoc! {r#"
        [[repos]]
        repo = "local"
        hooks = [
            { id = "pass", name = "Passing Hook", language = "system", entry = "echo passed output", always_run = true, pass_filenames = false, verbose = true },
            { id = "fail", name = "Failing Hook", language = "fail", entry = "failed output", always_run = true, pass_filenames = false },
        ]
    "#};
    let context = TestEnv::new()
        .with_file("prek.toml", config)
        .with_filter(r"Usage: prek\.exe\b", "Usage: prek")
        .init_git();
    context.write_user_config("hide_status = ['passed']");

    cmd_snapshot!(context, context.run(), @r#"
    success: false
    exit_code: 1
    ----- stdout -----
    Failing Hook.............................................................Failed
    - hook id: fail
    - exit code: 1

      failed output

    ----- stderr -----
    "#);

    context.write_file("prek.toml", format!("hide_status = ['failed']\n{config}"));
    context.git().add(".");
    cmd_snapshot!(context, context.run(), @r#"
    success: false
    exit_code: 1
    ----- stdout -----
    Passing Hook.............................................................Passed
    - hook id: pass
    - duration: [TIME]

      passed output

    ----- stderr -----
    "#);
    cmd_snapshot!(context, context.run().args(["--hide-status", "passed"]), @r#"
    success: false
    exit_code: 1
    ----- stdout -----
    Failing Hook.............................................................Failed
    - hook id: fail
    - exit code: 1

      failed output

    ----- stderr -----
    "#);
    cmd_snapshot!(context, context.run().arg("--no-hide-status"), @r#"
    success: false
    exit_code: 1
    ----- stdout -----
    Passing Hook.............................................................Passed
    - hook id: pass
    - duration: [TIME]

      passed output
    Failing Hook.............................................................Failed
    - hook id: fail
    - exit code: 1

      failed output

    ----- stderr -----
    "#);

    context.write_file("prek.toml", format!("hide_status = []\n{config}"));
    context.git().add(".");
    cmd_snapshot!(context, context.run(), @r#"
    success: false
    exit_code: 1
    ----- stdout -----
    Passing Hook.............................................................Passed
    - hook id: pass
    - duration: [TIME]

      passed output
    Failing Hook.............................................................Failed
    - hook id: fail
    - exit code: 1

      failed output

    ----- stderr -----
    "#);

    cmd_snapshot!(context, context.run().args(["--hide-status", "failed", "--no-hide-status"]), @r#"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: the argument '--hide-status <STATUS>' cannot be used with '--no-hide-status'

    Usage: prek run --hide-status <STATUS> [HOOK|PROJECT]...

    For more information, try '--help'.
    "#);
}

#[test]
fn hide_status_filters_hook_reports() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: pass
                name: Passing Hook
                language: system
                entry: python3 -c "print('passed output')"
                always_run: true
                verbose: true
              - id: fail
                name: Failing Hook
                language: system
                entry: python3 -c "import sys; print('failed output'); sys.exit(1)"
                always_run: true
              - id: skip
                name: Skipped Hook
                language: system
                entry: echo
                files: \.py$
    "#})
        .init_git();

    cmd_snapshot!(context, context.run().arg("--skip").arg("pass").arg("--hide-status").arg("passed,skipped"), @r#"
    success: false
    exit_code: 1
    ----- stdout -----
    Failing Hook.............................................................Failed
    - hook id: fail
    - exit code: 1

      failed output

    ----- stderr -----
    "#);

    cmd_snapshot!(context, context.run().arg("--hide-status").arg("failed"), @r#"
    success: false
    exit_code: 1
    ----- stdout -----
    Passing Hook.............................................................Passed
    - hook id: pass
    - duration: [TIME]

      passed output
    Skipped Hook.........................................(no files to check)Skipped

    ----- stderr -----
    "#);
}

#[test]
fn hide_status_uses_final_display_status() {
    let context = TestEnv::new().with_file("file.txt", "hello\n").init_git();

    context.write_config(indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: modify
                name: Modifies File
                language: system
                entry: python3 -c "from pathlib import Path; p = Path('file.txt'); p.write_text(p.read_text() + 'changed')"
                always_run: true
    "#});
    context.git().add(".");

    cmd_snapshot!(context, context.run().arg("--hide-status").arg("passed"), @r#"
    success: false
    exit_code: 1
    ----- stdout -----
    Modifies File............................................................Failed
    - hook id: modify
    - files were modified by this hook

    ----- stderr -----
    "#);
}

#[test]
fn hidden_failed_status_still_writes_log_file() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: fail
                name: Failing Hook
                language: system
                entry: python3 -c "import sys; print('logged output'); sys.exit(1)"
                always_run: true
                log_file: hook.log
    "#})
        .init_git();

    context
        .run()
        .arg("--hide-status")
        .arg("failed")
        .assert()
        .failure();

    assert_eq!(context.read("hook.log"), "logged output");
}

/// Test hook `log_file` option.
#[test]
fn log_file() -> Result<()> {
    let context = TestEnv::new()
        .with_file(
            "config/.pre-commit-config.yaml",
            indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: trailing-whitespace
                name: trailing-whitespace
                language: system
                entry: python3 -c 'import sys; sys.stdout.buffer.write(b"\x1b[2Kraw\xff"); exit(1)'
                always_run: true
                log_file: log.txt
        "#},
        )
        .init_git();
    let config_dir = context.child("config");
    let config_file = config_dir.child(PRE_COMMIT_CONFIG_YAML);
    context.git().add(".");

    cmd_snapshot!(context, context.run().arg("-c").arg(config_file.path()), @r#"
    success: false
    exit_code: 1
    ----- stdout -----
    trailing-whitespace......................................................Failed
    - hook id: trailing-whitespace
    - exit code: 1

    ----- stderr -----
    "#);

    let log = fs_err::read(config_dir.join("log.txt"))?;
    assert_eq!(log, b"\x1b[2Kraw\xff");

    Ok(())
}

/// Run hooks that would echo color.
#[test]
#[cfg(not(windows))]
fn color() {
    let script = indoc::indoc! {r"
      import sys
      if sys.stdout.isatty():
          print('\033[1;32mHello, world!\033[0m')
      else:
          print('Hello, world!')
      sys.stdout.flush()
  "};
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
      repos:
        - repo: local
          hooks:
            - id: color
              name: color
              language: python
              entry: python ./color.py
              verbose: true
              pass_filenames: false
      "})
        .with_file("color.py", script)
        .init_git();

    // Run default. In integration tests, we don't have a TTY.
    // So this prints without color.
    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    color....................................................................Passed
    - hook id: color
    - duration: [TIME]

      Hello, world!

    ----- stderr -----
    ");

    // Force color output
    cmd_snapshot!(context, context.run().arg("--color=always"), @r#"
    success: true
    exit_code: 0
    ----- stdout -----
    color[32m....................................................................[39m[32;7mPassed[0m
    [2m- hook id: color[0m
    [2m- duration: [TIME][0m

      [1;32mHello, world![0m

    ----- stderr -----
    "#);
}

#[test]
#[cfg(not(windows))]
fn tty_output_preserves_color_without_replaying_terminal_controls() {
    let script = indoc::indoc! {r"
      import sys

      sys.stdout.write('discarded\r')
      sys.stdout.write('\033[2K')
      sys.stdout.write('\033[1;32mgreen\033[0m\n')
      sys.stdout.write('\033[1A\033[1B')
      sys.stdout.write('\033]0;title\007plain\n')
      sys.stdout.flush()
  "};
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
      repos:
        - repo: local
          hooks:
            - id: terminal-output
              name: terminal-output
              language: python
              entry: python ./terminal_output.py
              verbose: true
              pass_filenames: false
      "})
        .with_file("terminal_output.py", script)
        .init_git();

    cmd_snapshot!(context,
        context.run().arg("--color=always"),
        @r#"
    success: true
    exit_code: 0
    ----- stdout -----
    terminal-output[32m..........................................................[39m[32;7mPassed[0m
    [2m- hook id: terminal-output[0m
    [2m- duration: [TIME][0m

      [1;32mgreen[0m
      plain

    ----- stderr -----
    "#
    );
}

#[test]
fn show_diff_on_failure() {
    let config = indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: modify
                name: modify
                language: python
                entry: python -c "import sys; open('file.txt', 'a').write('Added line\n')"
                pass_filenames: false
    "#};
    // Only the complete line matches the snapshot filter, so a truncated patch fails the test.
    let long_line = "café".repeat(4096);
    let context = TestEnv::new()
        .with_filter(r"index \w{7}\.\.\w{7} \d{6}", "index [OLD]..[NEW] 100644")
        .with_config(config)
        .with_file("file.txt", format!("{long_line}\n"))
        .with_filter(long_line, "[LONG LINE]")
        .init_git();

    // A separate JSON export must not interfere with the streamed CI diff.
    cmd_snapshot!(context, context.run().env(EnvVars::CI, "1").arg("--show-diff-on-failure").arg("-v").arg("--export-json=.git/report.json"), @"
    success: false
    exit_code: 1
    ----- stdout -----
    modify...................................................................Failed
    - hook id: modify
    - duration: [TIME]
    - files were modified by this hook

    hint: Some hooks made changes to the files.
    If you are seeing this message in CI, reproduce locally with: `prek run --all-files`
    To run prek as part of Git workflow, use `prek install` to set up Git shims.

    All changes made by hooks:
    diff --git a/file.txt b/file.txt
    index [OLD]..[NEW] 100644
    --- a/file.txt
    +++ b/file.txt
    @@ -1 +1,2 @@
     [LONG LINE]
    +Added line

    ----- stderr -----
    ");

    // The streamed diff bypasses the usual stdout writer. A file-only run
    // must still stay silent even if CI always passes --show-diff-on-failure.
    cmd_snapshot!(context, context.run().args(["--all-files", "--show-diff-on-failure", "--export-json=.git/report.json", "-qq"]), @"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    ");

    context.write_file("file.txt", "Original line\n");
    context.git().add(".");
    // When failed in non-CI environment
    cmd_snapshot!(context, context.run().env_remove(EnvVars::CI).arg("--show-diff-on-failure").arg("-v"), @r"
    success: false
    exit_code: 1
    ----- stdout -----
    modify...................................................................Failed
    - hook id: modify
    - duration: [TIME]
    - files were modified by this hook
    All changes made by hooks:
    diff --git a/file.txt b/file.txt
    index [OLD]..[NEW] 100644
    --- a/file.txt
    +++ b/file.txt
    @@ -1 +1,2 @@
     Original line
    +Added line

    ----- stderr -----
    ");

    // Run in the `app` subproject.
    let app = context.child("app");
    context.write_file("app/file.txt", "Original line\n");
    context.write_file("app/.pre-commit-config.yaml", config);

    context.git_at(&app).add(".");

    cmd_snapshot!(context, context.run().env_remove(EnvVars::CI).current_dir(&app).arg("--show-diff-on-failure"), @r"
    success: false
    exit_code: 1
    ----- stdout -----
    modify...................................................................Failed
    - hook id: modify
    - files were modified by this hook
    All changes made by hooks:
    diff --git a/app/file.txt b/app/file.txt
    index [OLD]..[NEW] 100644
    --- a/app/file.txt
    +++ b/app/file.txt
    @@ -1 +1,2 @@
     Original line
    +Added line

    ----- stderr -----
    ");

    context.git().add(".");

    // Run in the root
    // Since we add a new subproject, use `--refresh` to find that.
    cmd_snapshot!(context, context.run().env_remove(EnvVars::CI).arg("--show-diff-on-failure").arg("--refresh"), @r#"
    success: false
    exit_code: 1
    ----- stdout -----
    × app
      modify.................................................................Failed
      - hook id: modify
      - files were modified by this hook
    × <workspace>
      modify.................................................................Failed
      - hook id: modify
      - files were modified by this hook
    All changes made by hooks:
    diff --git a/app/file.txt b/app/file.txt
    index [OLD]..[NEW] 100644
    --- a/app/file.txt
    +++ b/app/file.txt
    @@ -1,2 +1,3 @@
     Original line
     Added line
    +Added line
    diff --git a/file.txt b/file.txt
    index [OLD]..[NEW] 100644
    --- a/file.txt
    +++ b/file.txt
    @@ -1,2 +1,3 @@
     Original line
     Added line
    +Added line

    ----- stderr -----
    "#);
}

/// When a later hook restores the file, CI reports the empty diff and the run still fails.
#[test]
fn show_diff_on_failure_reverted_changes() {
    let context = TestEnv::new()
        .with_file("file.txt", "original\n")
        .with_config(indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: edit
                name: edit
                language: system
                entry: python3 -c "open('file.txt', 'a').write('changed')"
              - id: restore
                name: restore
                language: system
                entry: git restore --
        "#})
        .init_git();

    cmd_snapshot!(context, context.run().env(EnvVars::CI, "1").arg("--show-diff-on-failure"), @"
    success: false
    exit_code: 1
    ----- stdout -----
    edit.....................................................................Failed
    - hook id: edit
    - files were modified by this hook
    restore..................................................................Failed
    - hook id: restore
    - files were modified by this hook
    Hooks made changes, but the final diff is empty; later hooks may have reverted them.

    ----- stderr -----
    ");
}

/// Both quiet levels should suppress stash messages even when a hook fails.
#[test]
fn run_quiet() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - id: success
                name: success
                entry: echo
                language: system
              - id: fail
                name: fail
                entry: fail
                language: fail
    "})
        .with_file("file.txt", "staged\n")
        .init_git()
        .with_file("file.txt", "unstaged\n");

    // Run with `--quiet`, only print failed hooks.
    cmd_snapshot!(context, context.run().arg("--quiet"), @"
    success: false
    exit_code: 1
    ----- stdout -----
    fail.....................................................................Failed
    - hook id: fail
    - exit code: 1

      fail

      .pre-commit-config.yaml
      file.txt

    ----- stderr -----
    ");

    // Run with `-qq`, do not print anything.
    cmd_snapshot!(context, context.run().arg("-qq"), @r"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    ");
}

/// Test `PREK_QUIET` environment variable.
#[test]
fn run_quiet_env() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - id: success
                name: success
                entry: echo
                language: system
              - id: fail
                name: fail
                entry: fail
                language: fail
    "})
        .init_git();

    // Run with `PREK_QUIET=1`, only print failed hooks.
    cmd_snapshot!(context, context.run().env(EnvVars::PREK_QUIET, "1"), @r"
    success: false
    exit_code: 1
    ----- stdout -----
    fail.....................................................................Failed
    - hook id: fail
    - exit code: 1

      fail

      .pre-commit-config.yaml

    ----- stderr -----
    ");

    // Run with `PREK_QUIET=2`, does not print anything (silent mode).
    cmd_snapshot!(context, context.run().env(EnvVars::PREK_QUIET, "2"), @r"
    success: false
    exit_code: 1
    ----- stdout -----

    ----- stderr -----
    ");
}

/// Test `prek run --log-file <file>` flag.
#[test]
fn run_log_file() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - id: fail
                name: fail
                entry: fail
                language: fail
    "})
        .init_git();

    // Run with `--no-log-file`, no `prek.log` is created.
    cmd_snapshot!(context, context.run().arg("--no-log-file"), @r"
    success: false
    exit_code: 1
    ----- stdout -----
    fail.....................................................................Failed
    - hook id: fail
    - exit code: 1

      fail

      .pre-commit-config.yaml

    ----- stderr -----
    ");
    context
        .home_dir()
        .child("prek.log")
        .assert(predicate::path::missing());

    // Write log to `log`.
    cmd_snapshot!(context, context.run().arg("--log-file").arg("log"), @r"
    success: false
    exit_code: 1
    ----- stdout -----
    fail.....................................................................Failed
    - hook id: fail
    - exit code: 1

      fail

      .pre-commit-config.yaml

    ----- stderr -----
    ");
    context.child("log").assert(predicate::path::exists());
}

/// Test `prek --version` outputs version info.
#[test]
fn version_info() {
    // skip if not built in the git repository
    if option_env!("PREK_COMMIT_HASH").is_none() {
        return;
    }
    let context = TestEnv::new().with_filter(
        r"prek \d+\.\d+\.\d+(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?(\+\d+)? \(\w{9} [\d\-T:\.]+\)",
        "prek [CURRENT_VERSION] ([COMMIT] [DATE])",
    );
    cmd_snapshot!(context, context.command().arg("--version"), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    prek [CURRENT_VERSION] ([COMMIT] [DATE])

    ----- stderr -----
    ");
}

/// Exporting a failed run keeps the concise terminal report and its exit code.
#[test]
fn concise_hook_reports() -> Result<()> {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
            repos:
              - repo: local
                hooks:
                  - id: policy
                    name: Check policy
                    language: fail
                    entry: Update the policy
                    pass_filenames: false
                  - id: docs
                    name: Check docs
                    language: system
                    entry: echo
                    files: \.md$
        "})
        .init_git();

    cmd_snapshot!(context, context.run().args(["--output-format", "concise", "--export-json", "report.json"]), @"
    success: false
    exit_code: 1
    ----- stdout -----
    Failed Check policy
    - hook id: policy
    - exit code: 1

      Update the policy
    Skipped Check docs (no files to check)

    ----- stderr -----
    ");
    let report = run_report_snapshot(context.read("report.json"), &["reason"])?;
    assert_snapshot!(report, @r#"
    run: {"exit_code":1,"stage":"pre-commit","file_selection":"default","dry_run":false,"input_file_count":1,"changes_reverted":false}
    summary: {"passed":0,"failed":1,"fixed":0,"skipped":1,"dry_run":0,"not_run":0}
    {"project":".","id":"policy","status":"failed"}
    {"project":".","id":"docs","status":"skipped","reason":"no-files"}
    "#);
    Ok(())
}

/// Pipes already hide progress. Give stderr a terminal to verify that concise
/// output keeps the final hook result without drawing any progress rows.
#[cfg(unix)]
#[test]
fn concise_disables_terminal_progress() -> Result<()> {
    use rustix::fs::{Mode, OFlags};
    use rustix::pty::OpenptFlags;

    let context = TestEnv::new()
        .with_config("repos: [{repo: builtin, hooks: [{id: check-json}]}]")
        .with_file("sample.json", "{}\n")
        .init_git();
    let pty = rustix::pty::openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
    rustix::pty::grantpt(&pty)?;
    rustix::pty::unlockpt(&pty)?;
    let terminal = rustix::fs::open(
        rustix::pty::ptsname(&pty, Vec::new())?,
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    // Keep the child end open until the check. macOS discards unread bytes
    // when the last handle is closed.
    let mut run = context.run();
    run.arg("--output-format=concise")
        .env("TERM", "xterm-256color")
        .stderr(terminal);
    cmd_snapshot!(context, run, @"
    success: true
    exit_code: 0
    ----- stdout -----
    Passed check json

    ----- stderr -----
    ");
    assert_eq!(rustix::io::ioctl_fionread(&pty)?, 0);
    Ok(())
}

/// Export paths follow --cd even when hooks run at the workspace root. The
/// previous report remains a valid hook input until the run has finished.
#[test]
fn export_json_with_cd_and_silent_output() -> Result<()> {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
            repos:
              - repo: builtin
                hooks:
                  - id: check-json
        "})
        .with_file("nested/report.json", "{}\n")
        .init_git();

    cmd_snapshot!(context, context.run().args(["--cd", "nested", "--export-json", "report.json", "--output-format=concise", "-qq"]), @"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    ");
    context
        .child("report.json")
        .assert(predicate::path::missing());
    let report = run_report_snapshot(context.read("nested/report.json"), &["filename_count"])?;
    assert_snapshot!(report, @r#"
    run: {"exit_code":0,"stage":"pre-commit","file_selection":"default","dry_run":false,"input_file_count":2,"changes_reverted":false}
    summary: {"passed":1,"failed":0,"fixed":0,"skipped":0,"dry_run":0,"not_run":0}
    {"project":".","id":"check-json","status":"passed","filename_count":1}
    "#);
    Ok(())
}

/// A fatal error leaves the last complete file intact. A failed export must
/// also fail the command, even if all hooks succeeded.
#[test]
fn export_json_errors() {
    let context = TestEnv::new()
        // The OS error and the name of the temporary file vary across runs.
        .with_filter(
            r"(?m)^  caused by: .* \(os error [23]\).*",
            "  caused by: [MISSING DIRECTORY]",
        )
        .with_config(indoc::indoc! {r"
            repos:
              - repo: builtin
                hooks:
                  - id: check-json
        "})
        .with_file("report.json", "{}\n")
        .init_git();
    cmd_snapshot!(context, context.run().args(["--export-json=report.json", "--config=missing.yaml"]), @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: failed to open file `[TEMP_DIR]/missing.yaml`: No such file or directory (os error 2)
    ");
    assert_eq!(context.read("report.json"), "{}\n");
    cmd_snapshot!(context, context.run().args(["--export-json=missing/report.json", "-qq"]), @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: Failed to export JSON report to `[TEMP_DIR]/missing/report.json`
      caused by: [MISSING DIRECTORY]
    ");
}

const REPORT_FILTERS: [(&str, &str); 2] = [
    (
        r#""prek_version": "[^"]+""#,
        r#""prek_version": "[VERSION]""#,
    ),
    (
        r#""(duration_secs|start_offset_secs)": [\d.e+-]+"#,
        r#""$1": [TIME]"#,
    ),
];

/// The export includes hidden hook output, with invalid UTF-8 and terminal
/// styling handled independently of logging and the terminal color choice.
#[test]
fn json_isolates_hook_output_and_diagnostics() -> Result<()> {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
            repos:
              - repo: local
                hooks:
                  - id: noisy
                    name: Noisy hook
                    language: system
                    entry: python3 noisy.py
                    pass_filenames: false
                    log_file: .git/noisy.log
        "})
        .with_file(
            "noisy.py",
            indoc::indoc! {r#"
            import os
            os.write(1, b'{"status":"passed"}\n')
            os.write(2, b'\x1b[31merror\x1b[0m\xff\n')
            raise SystemExit(3)
        "#},
        )
        .init_git();
    context
        .command()
        .args([
            "--export-json=.git/report.json",
            "--color=always",
            "--hide-status=failed",
            "-vv",
        ])
        .assert()
        .code(1)
        .stdout("");
    // The default path filters would rewrite JSON escapes such as \n.
    bind_filters(REPORT_FILTERS, || {
        assert_snapshot!(context.read(".git/report.json"), @r#"
        {
          "schema_version": 1,
          "prek_version": "[VERSION]",
          "run": {
            "exit_code": 1,
            "duration_secs": [TIME],
            "stage": "pre-commit",
            "file_selection": "default",
            "dry_run": false,
            "input_file_count": 2,
            "changes_reverted": false
          },
          "summary": {
            "passed": 0,
            "failed": 1,
            "fixed": 0,
            "skipped": 0,
            "dry_run": 0,
            "not_run": 0
          },
          "hooks": [
            {
              "project": ".",
              "id": "noisy",
              "name": "Noisy hook",
              "alias": null,
              "repo": "local",
              "rev": null,
              "language": "system",
              "implementation": "language",
              "groups": [],
              "priority": null,
              "status": "failed",
              "exit_code": 3,
              "start_offset_secs": [TIME],
              "duration_secs": [TIME],
              "filename_count": 0,
              "modification_scope": null,
              "written_files": null,
              "output": "{\"status\":\"passed\"}\nerror�\n"
            }
          ]
        }
        "#);
    });
    assert!(fs_err::read(context.child(".git/noisy.log"))?.ends_with(b"\x1b[0m\xff"));
    Ok(())
}

/// Exporting to stdout appends JSON after the complete text and diff. With
/// -qq even a failing run with a streamed patch must yield one JSON document.
#[test]
fn export_json_stdout_preserves_text_and_diff() -> Result<()> {
    let context = TestEnv::new()
        .with_config("repos: [{repo: builtin, hooks: [{id: trailing-whitespace}]}]")
        .with_file("sample.txt", "sample   \n")
        .init_git();
    let run = |args: &[&str]| {
        context.write_file("sample.txt", "sample   \n");
        context
            .run()
            .args([
                "--all-files",
                "--output-format=concise",
                "--show-diff-on-failure",
                "--skip=missing",
            ])
            .args(args)
            .assert()
            .code(1)
    };
    let plain = run(&[]);
    let exported = run(&["--export-json", "-"]);
    assert_eq!(plain.get_output().stderr, exported.get_output().stderr);
    let json = exported
        .get_output()
        .stdout
        .strip_prefix(plain.get_output().stdout.as_slice())
        .context("JSON must follow the same hook report and diff")?;
    let report = run_report_snapshot(json, &["written_files"])?;
    assert_snapshot!(report, @r#"
    run: {"exit_code":1,"stage":"pre-commit","file_selection":"all","dry_run":false,"input_file_count":2,"changes_reverted":false}
    summary: {"passed":0,"failed":1,"fixed":0,"skipped":0,"dry_run":0,"not_run":0}
    {"project":".","id":"trailing-whitespace","status":"failed","written_files":["sample.txt"]}
    "#);

    let silent = run(&["-qq", "--export-json", "-"]);
    let silent_report = run_report_snapshot(&silent.get_output().stdout, &["written_files"])?;
    assert_eq!(silent_report, report);
    context.child("-").assert(predicate::path::missing());
    Ok(())
}

/// Use ./- for a file named dash. The dry-run report and selector warning
/// still use their usual terminal streams.
#[test]
fn json_dry_run() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
            repos:
              - repo: builtin
                hooks:
                  - id: trailing-whitespace
                  - id: check-json
        "})
        .with_file("sample.txt", "sample   \n")
        .with_filters(REPORT_FILTERS)
        .init_git();
    cmd_snapshot!(context, context.run().args(["--export-json", "./-", "--dry-run", "--skip=missing", "--files=sample.txt"]), @"
    success: true
    exit_code: 0
    ----- stdout -----
    trim trailing whitespace................................................Dry Run
    check json...........................................(no files to check)Skipped

    ----- stderr -----
    warning: selector `--skip=missing` did not match any hooks
    ");
    snapshot!(context, context.read("-"), @r#"
    {
      "schema_version": 1,
      "prek_version": "[VERSION]",
      "run": {
        "exit_code": 0,
        "duration_secs": [TIME],
        "stage": "pre-commit",
        "file_selection": "explicit",
        "dry_run": true,
        "input_file_count": 1,
        "changes_reverted": false
      },
      "summary": {
        "passed": 0,
        "failed": 0,
        "fixed": 0,
        "skipped": 1,
        "dry_run": 1,
        "not_run": 0
      },
      "hooks": [
        {
          "project": ".",
          "id": "trailing-whitespace",
          "name": "trim trailing whitespace",
          "alias": null,
          "repo": "builtin",
          "rev": null,
          "language": "system",
          "implementation": "builtin",
          "groups": [],
          "priority": null,
          "status": "dry-run",
          "filename_count": 1
        },
        {
          "project": ".",
          "id": "check-json",
          "name": "check json",
          "alias": null,
          "repo": "builtin",
          "rev": null,
          "language": "system",
          "implementation": "builtin",
          "groups": [],
          "priority": null,
          "status": "skipped",
          "reason": "no-files"
        }
      ]
    }
    "#);
    assert_eq!(context.read("sample.txt"), "sample   \n");
}

/// The selected plan includes duplicate IDs, explicit skips and hooks that
/// fail-fast never reached. Only the builtin that ran can report a write.
#[test]
fn json_reports_selected_hooks_after_fail_fast() -> Result<()> {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
            repos:
              - repo: builtin
                hooks:
                  - id: trailing-whitespace
                    alias: first
                    files: ^sample\.txt$
                  - id: trailing-whitespace
                    alias: second
                  - id: check-json
        "})
        .with_file("sample.txt", "sample   \n")
        .init_git();

    let fields = ["alias", "reason", "modification_scope", "written_files"];
    cmd_snapshot!(context, context.run().args(["--export-json=.git/report.json", "--fail-fast", "--skip", "check-json", "--all-files", "-q"]), @"
    success: false
    exit_code: 1
    ----- stdout -----
    trim trailing whitespace.................................................Failed
    - hook id: trailing-whitespace
    - hook alias: first
    - description: Trims trailing whitespace
    - exit code: 1
    - files were modified by this hook

      Fixing sample.txt

    ----- stderr -----
    ");
    let report = run_report_snapshot(context.read(".git/report.json"), &fields)?;
    assert_snapshot!(report, @r#"
    run: {"exit_code":1,"stage":"pre-commit","file_selection":"all","dry_run":false,"input_file_count":2,"changes_reverted":false}
    summary: {"passed":0,"failed":1,"fixed":0,"skipped":1,"dry_run":0,"not_run":1}
    {"project":".","id":"trailing-whitespace","alias":"first","status":"failed","modification_scope":"hook","written_files":["sample.txt"]}
    {"project":".","id":"trailing-whitespace","alias":"second","status":"not-run","reason":"fail-fast"}
    {"project":".","id":"check-json","alias":null,"status":"skipped","reason":"explicit"}
    "#);

    // After the fix, both instances run and can confirm an empty write set.
    cmd_snapshot!(context, context.run().args(["--export-json=.git/report.json", "--all-files", "-q"]), @"
    success: true
    exit_code: 0
    ----- stdout -----

    ----- stderr -----
    ");
    let report = run_report_snapshot(context.read(".git/report.json"), &fields)?;
    assert_snapshot!(report, @r#"
    run: {"exit_code":0,"stage":"pre-commit","file_selection":"all","dry_run":false,"input_file_count":2,"changes_reverted":false}
    summary: {"passed":2,"failed":0,"fixed":0,"skipped":1,"dry_run":0,"not_run":0}
    {"project":".","id":"trailing-whitespace","alias":"first","status":"passed","modification_scope":null,"written_files":[]}
    {"project":".","id":"trailing-whitespace","alias":"second","status":"passed","modification_scope":null,"written_files":[]}
    {"project":".","id":"check-json","alias":null,"status":"skipped","reason":"no-files"}
    "#);
    Ok(())
}

/// Both successful and failed early returns produce an empty report.
#[test]
fn json_early_returns() -> Result<()> {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
            repos:
              - repo: builtin
                hooks:
                  - id: check-json
                    stages: [pre-commit]
        "})
        .init_git();
    let run = |selector: &str, code: i32| {
        let output = context
            .run()
            .args(["-qq", "--export-json=-", selector])
            .assert()
            .code(code);
        run_report_snapshot(&output.get_output().stdout, &[])
    };
    assert_snapshot!(run("--stage=post-commit", 0)?, @r#"
    run: {"exit_code":0,"stage":"post-commit","file_selection":"default","dry_run":false,"input_file_count":0,"changes_reverted":false}
    summary: {"passed":0,"failed":0,"fixed":0,"skipped":0,"dry_run":0,"not_run":0}
    "#);
    assert_snapshot!(run("unknown", 1)?, @r#"
    run: {"exit_code":1,"stage":null,"file_selection":"default","dry_run":false,"input_file_count":0,"changes_reverted":false}
    summary: {"passed":0,"failed":0,"fixed":0,"skipped":0,"dry_run":0,"not_run":0}
    "#);
    Ok(())
}
