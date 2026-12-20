#[cfg(unix)]
use crate::common::{TestEnv, cmd_snapshot};
#[cfg(unix)]
#[cfg(unix)]
#[test]
fn multiline_entry_without_shell_uses_argv_semantics() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
    repos:
      - repo: local
        hooks:
          - id: no-shell
            name: no-shell
            language: system
            entry: |
              echo first
              echo second
            pass_filenames: false
            verbose: true
    "})
        .init_git();

    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    no-shell.................................................................Passed
    - hook id: no-shell
    - duration: [TIME]

      first echo second

    ----- stderr -----
    ");
}

#[cfg(unix)]
#[test]
fn shell_runs_multiline_entry_as_one_script() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
    repos:
      - repo: local
        hooks:
          - id: shell-script
            name: shell-script
            language: system
            entry: |
              echo first
              echo second
            shell: sh
            pass_filenames: false
            verbose: true
    "})
        .init_git();

    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    shell-script.............................................................Passed
    - hook id: shell-script
    - duration: [TIME]

      first
      second

    ----- stderr -----
    ");
}

/// The shell receives the expanded config path as one argument, followed by matching filenames.
#[cfg(unix)]
#[test]
fn shell_entry_receives_hook_args_before_filenames() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r#"
    repos:
      - repo: local
        hooks:
          - id: shell-args
            name: shell-args
            language: system
            files: ^a\.txt$
            entry: |
              value=$(cat "$1")
              shift
              printf 'args:'
              printf ' <%s>' "$value" "$@"
              printf '\n'
            shell: sh
            args: ["{config_dir}/hook message.txt"]
            verbose: true
    "#})
        .with_files([("a.txt", "a"), ("hook message.txt", "configured")])
        .init_git();

    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    shell-args...............................................................Passed
    - hook id: shell-args
    - duration: [TIME]

      args: <configured> <a.txt>

    ----- stderr -----
    ");
}
