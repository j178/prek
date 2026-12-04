use std::env::consts::EXE_EXTENSION;

use assert_cmd::assert::OutputAssertExt;
use prek_consts::env_vars::EnvVars;

use crate::common::{TestEnv, cmd_snapshot};

#[test]
fn local_hook() -> anyhow::Result<()> {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - id: hello
                name: hello
                language: haskell
                entry: hello
                always_run: true
                verbose: true
                pass_filenames: false
    "})
        .with_file(
            "hello.cabal",
            indoc::indoc! {r"
            cabal-version:       3.0
            name:                hello
            version:             0.1.0.0
            build-type:          Simple

            executable hello
              main-is:             Main.hs
              default-language:    GHC2021
              build-depends:       base >= 4.19 && < 5
        "},
        )
        .with_file(
            "Main.hs",
            indoc::indoc! {r#"
            module Main where
            main :: IO ()
            main = putStrLn "Hello Haskell!"
        "#},
        )
        .init_git();

    cmd_snapshot!(context, context.run().env(EnvVars::PREK_INTERNAL__SKIP_CABAL_UPDATE, "1"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    hello....................................................................Passed
    - hook id: hello
    - duration: [TIME]

      Hello Haskell!

    ----- stderr -----
    ");

    // The cached hook must contain the executable itself, independent of Cabal's store.
    let hook_dir = fs_err::read_dir(context.home_dir().join("hooks"))?
        .next()
        .transpose()?
        .ok_or_else(|| anyhow::anyhow!("Missing installed hello hook"))?;
    let bin = hook_dir
        .path()
        .join("bin/hello")
        .with_extension(EXE_EXTENSION);
    assert!(fs_err::symlink_metadata(&bin)?.is_file());

    // A healthy cached hook can run again.
    cmd_snapshot!(context, context.run().env(EnvVars::PREK_INTERNAL__SKIP_CABAL_UPDATE, "1"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    hello....................................................................Passed
    - hook id: hello
    - duration: [TIME]

      Hello Haskell!

    ----- stderr -----
    ");

    // A missing executable or dangling link in the cache should trigger a reinstall.
    fs_err::remove_file(&bin)?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(bin.with_file_name("missing"), &bin)?;
    context
        .run()
        .env(EnvVars::PREK_INTERNAL__SKIP_CABAL_UPDATE, "1")
        .assert()
        .success();

    Ok(())
}

#[test]
fn library_and_executable_share_name() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - id: hello
                name: hello
                language: haskell
                entry: hello
                always_run: true
                verbose: true
                pass_filenames: false
    "})
        .with_file(
            "hello.cabal",
            indoc::indoc! {r"
            cabal-version:       3.0
            name:                hello
            version:             0.1.0.0
            build-type:          Simple

            library
              exposed-modules:     Hello
              hs-source-dirs:      src
              default-language:    GHC2021
              build-depends:       base >= 4.19 && < 5

            executable hello
              main-is:             Main.hs
              hs-source-dirs:      app
              default-language:    GHC2021
              build-depends:       base >= 4.19 && < 5, hello
        "},
        )
        .with_file(
            "src/Hello.hs",
            indoc::indoc! {r#"
            module Hello (hello) where
            hello :: String
            hello = "Hello, World!"
        "#},
        )
        .with_file(
            "app/Main.hs",
            indoc::indoc! {r#"
            module Main where
            main :: IO ()
            main = putStrLn "Hello from exe"
        "#},
        )
        .init_git();

    cmd_snapshot!(context, context.run().env(EnvVars::PREK_INTERNAL__SKIP_CABAL_UPDATE, "1"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    hello....................................................................Passed
    - hook id: hello
    - duration: [TIME]

      Hello from exe

    ----- stderr -----
    ");
}

#[test]
fn additional_dependencies() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: hello
                name: hello
                language: haskell
                entry: hello
                additional_dependencies: ["hello"]
                always_run: true
                verbose: true
                pass_filenames: false
    "#})
        .init_git();

    cmd_snapshot!(context, context.run().env(EnvVars::PREK_INTERNAL__SKIP_CABAL_UPDATE, "1"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    hello....................................................................Passed
    - hook id: hello
    - duration: [TIME]

      Hello, World!

    ----- stderr -----
    ");
}

#[test]
fn remote_hook() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: https://github.com/prek-ci/haskell-hooks
            rev: v1.0.0
            hooks:
              - id: hello
                always_run: true
                verbose: true
    "})
        .init_git();

    cmd_snapshot!(context, context.run().env(EnvVars::PREK_INTERNAL__SKIP_CABAL_UPDATE, "1"), @"
    success: true
    exit_code: 0
    ----- stdout -----
    hello....................................................................Passed
    - hook id: hello
    - duration: [TIME]

      This is a remote haskell hook

    ----- stderr -----
    ");
}
