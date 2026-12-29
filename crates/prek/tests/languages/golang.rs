#[cfg(feature = "ci")]
use assert_fs::assert::PathAssert;
#[cfg(feature = "ci")]
use assert_fs::fixture::PathChild;

use crate::common::{TestEnv, cmd_snapshot};

// CI provides Go 1.24. Minor versions and aliases should reuse the downloaded Go 1.23.
#[cfg(feature = "ci")]
fn check_language_versions(context: &TestEnv) -> anyhow::Result<()> {
    context.write_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - id: golang
                name: golang
                language: golang
                entry: go version
                language_version: '1.24'
                pass_filenames: false
                always_run: true
              - id: golang
                name: golang
                language: golang
                entry: go version
                language_version: go1.24
                always_run: true
                pass_filenames: false
              - id: golang
                name: golang
                language: golang
                entry: go version
                language_version: '1.23'
                always_run: true
                pass_filenames: false
              - id: golang
                name: golang
                language: golang
                entry: go version
                language_version: go1.23
                always_run: true
                pass_filenames: false
              - id: golang
                name: golang
                language: golang
                entry: go version
                language_version: go1.23
                always_run: true
                pass_filenames: false
              - id: golang
                name: golang
                language: golang
                entry: go version
                language_version: '<1.25'
                always_run: true
                pass_filenames: false
    "});
    context.git().add(".");

    cmd_snapshot!(context, context.run().arg("-v"), @r#"
    success: true
    exit_code: 0
    ----- stdout -----
    golang...................................................................Passed
    - hook id: golang
    - duration: [TIME]

      go version go1.24.X [OS]/[ARCH]
    golang...................................................................Passed
    - hook id: golang
    - duration: [TIME]

      go version go1.24.X [OS]/[ARCH]
    golang...................................................................Passed
    - hook id: golang
    - duration: [TIME]

      go version go1.23.X [OS]/[ARCH]
    golang...................................................................Passed
    - hook id: golang
    - duration: [TIME]

      go version go1.23.X [OS]/[ARCH]
    golang...................................................................Passed
    - hook id: golang
    - duration: [TIME]

      go version go1.23.X [OS]/[ARCH]
    golang...................................................................Passed
    - hook id: golang
    - duration: [TIME]

      go version go1.24.X [OS]/[ARCH]

    ----- stderr -----
    "#);

    let go_dir = context.home_dir().child("tools").child("go");
    let installed_versions = go_dir
        .read_dir()?
        .flatten()
        .filter_map(|d| {
            let filename = d.file_name().to_string_lossy().into_owned();
            if filename.starts_with('.') {
                None
            } else {
                Some(filename)
            }
        })
        .collect::<Vec<_>>();

    assert_eq!(installed_versions, ["1.23.11"]);

    Ok(())
}

/// Install and run a remote hook with the system Go toolchain.
#[test]
fn remote_hook() {
    let context = TestEnv::new().init_git();

    context.write_config(indoc::indoc! {r"
        repos:
          - repo: https://github.com/prek-ci/golang-hooks
            rev: v1.0
            hooks:
              - id: echo
                verbose: true
        "});
    context.git().add(".");

    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    echo.....................................................................Passed
    - hook id: echo
    - duration: [TIME]

      .pre-commit-config.yaml

    ----- stderr -----
    ");
}

/// Install both a pinned module and a remote hook with one managed Go toolchain.
#[test]
fn managed_hooks() -> anyhow::Result<()> {
    let context = TestEnv::new()
        .with_filter(
            r"go version (go1\.\d{1,2})\.\d{1,2} ([\w]+/[\w]+)",
            "go version $1.X [OS]/[ARCH]",
        )
        .init_git();

    #[cfg(feature = "ci")]
    context
        .home_dir()
        .child("tools/go")
        .assert(predicates::path::missing());

    context.write_config(indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: golang
                name: golang
                language: golang
                entry: hello prek
                additional_dependencies: ["golang.org/x/example/hello@v0.0.0-20250915201037-7f05d217867b"]
                always_run: true
                verbose: true
                language_version: '1.23.11'
                pass_filenames: false
    "#});
    context.git().add(".");

    cmd_snapshot!(context, context.run(), @"
    success: true
    exit_code: 0
    ----- stdout -----
    golang...................................................................Passed
    - hook id: golang
    - duration: [TIME]

      Hello, prek!

    ----- stderr -----
    ");

    // A separate test would download and unpack a second Go distribution.
    #[cfg(feature = "ci")]
    check_language_versions(&context)?;

    context.write_config(indoc::indoc! {r"
        repos:
          - repo: https://github.com/prek-ci/golang-hooks
            rev: v1.0
            hooks:
              - id: echo
                verbose: true
                language_version: '1.23.11'
        "});
    context.git().add(".");

    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    echo.....................................................................Passed
    - hook id: echo
    - duration: [TIME]

      .pre-commit-config.yaml

    ----- stderr -----
    ");

    Ok(())
}

/// Fix <https://github.com/j178/prek/issues/901>
#[test]
fn local_additional_deps() {
    let context = TestEnv::new().init_git();
    let hook_repo = context
        .create_hook_repo(
            "go-hook",
            indoc::indoc! {r"
                - id: go-hook
                  name: go-hook
                  entry: cmd
                  language: golang
                  additional_dependencies: [ ./cmd ]
            "},
        )
        .with_file(
            "go.mod",
            indoc::indoc! {r"
                module example.com/go-hook
            "},
        )
        .with_file(
            "main.go",
            indoc::indoc! {r#"
                package main

                func main() {
                    println("Hello, World!")
                }
            "#},
        )
        .with_file(
            "cmd/main.go",
            indoc::indoc! {r#"
                package main

                func main() {
                    println("Hello, Utility!")
                }
            "#},
        )
        .build();

    context.write_config(indoc::formatdoc! {r"
        repos:
          - repo: {hook_repo}
            rev: v1.0.0
            hooks:
              - id: go-hook
                verbose: true
   "});
    context.git().add(".");

    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    go-hook..................................................................Passed
    - hook id: go-hook
    - duration: [TIME]

      Hello, Utility!

    ----- stderr -----
    ");
}

/// Ensure `go.mod` metadata (go/toolchain directives) is used to constrain
/// the Go version for remote hooks.
#[test]
fn remote_go_mod_metadata_sets_language_version() {
    let context = TestEnv::new().init_git();
    let hook_repo = context
        .create_hook_repo(
            "go-hook",
            indoc::indoc! {r"
                - id: echo
                  name: echo
                  entry: echo
                  language: golang
                  verbose: true
            "},
        )
        .with_file(
            "go.mod",
            indoc::indoc! {r"
                module example.com/go-hook

                go 2.100 // unrealistic version to ensure the downloading fails
            "},
        )
        .build();
    context.write_config(indoc::formatdoc! {r"
      repos:
        - repo: {hook_repo}
          rev: v1.0.0
          hooks:
            - id: echo
              verbose: true
      "});
    context.git().add(".");

    cmd_snapshot!(context, context.run(), @"
    success: false
    exit_code: 2
    ----- stdout -----

    ----- stderr -----
    error: Failed to install hook `echo`
      caused by: Failed to install go
      caused by: Failed to resolve go version `>= 2.100.0`
      caused by: Version `>= 2.100.0` not found on remote
    ");
}
