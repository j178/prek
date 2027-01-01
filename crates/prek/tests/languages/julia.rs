use assert_cmd::assert::OutputAssertExt;

use crate::common::{TestEnv, cmd_snapshot};

#[test]
fn local_hook() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: julia-test
                name: julia-test
                language: julia
                entry: -e 'println("Hello from Julia!")'
                always_run: true
                verbose: true
                pass_filenames: false
    "#})
        .init_git();

    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    julia-test...............................................................Passed
    - hook id: julia-test
    - duration: [TIME]

      Hello from Julia!

    ----- stderr -----
    ");

    // A standalone script should work without downloading a package registry.
    assert!(!context.home_dir().join("cache/julia/registries").exists());

    // Run again to check `health_check` works correctly.
    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    julia-test...............................................................Passed
    - hook id: julia-test
    - duration: [TIME]

      Hello from Julia!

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
              - id: julia-deps
                name: julia-deps
                language: julia
                entry: -e 'using Example; println("Example module loaded")'
                additional_dependencies: ["Example"]
                env:
                  JULIA_DEPOT_PATH: other-depot
                always_run: true
                verbose: true
                pass_filenames: false
    "#})
        .init_git();

    cmd_snapshot!(context, context.run(), @"
    success: true
    exit_code: 0
    ----- stdout -----
    julia-deps...............................................................Passed
    - hook id: julia-deps
    - duration: [TIME]

      Example module loaded

    ----- stderr -----
    ");

    // An active Julia environment still needs its packages after garbage collection.
    context.command().args(["cache", "gc"]).assert().success();
    let depot = context.home_dir().join("cache/julia");
    assert!(depot.join("packages/Example").is_dir());
}

#[test]
fn additional_dependencies_with_specifiers() {
    // An unrelated project with broken metadata must not affect a local hook.
    let context = TestEnv::new()
        .with_file("Project.toml", "[deps]\nExample = \"not a UUID\"")
        .with_file("Manifest.toml", "invalid manifest")
        .with_config(indoc::indoc! {r#"
        repos:
          - repo: local
            hooks:
              - id: julia-deps
                name: julia-deps
                language: julia
                entry: -e 'using Example, TOML; println(pkgversion(Example)); println(TOML.parsefile(Base.active_project())["deps"]["TOML"])'
                additional_dependencies:
                  - Example@0.5.3
                  - TOML=fa267f1f-6049-4f14-aa54-33bafae1ed76
                always_run: true
                verbose: true
                pass_filenames: false
    "#})
        .init_git();

    cmd_snapshot!(context, context.run(), @r#"
    success: true
    exit_code: 0
    ----- stdout -----
    julia-deps...............................................................Passed
    - hook id: julia-deps
    - duration: [TIME]

      0.5.3
      fa267f1f-6049-4f14-aa54-33bafae1ed76

    ----- stderr -----
    "#);
}

#[test]
fn project_toml() {
    let context = TestEnv::new();
    let config = context
        .create_hook_repo(
            "julia-hook",
            indoc::indoc! {r"
            - id: julia-project
              name: julia-project
              language: julia
              entry: hook.jl
        "},
        )
        .with_file(
            "hook.jl",
            r#"using Example; println("Example module loaded")"#,
        )
        .with_file(
            "Project.toml",
            indoc::indoc! {r#"
            [deps]
            Example = "7876af07-990d-54b4-ab0e-23690620f79a"
        "#},
        )
        .build_hook_config("julia-project");
    let context = context.with_config(config).init_git();

    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    julia-project............................................................Passed
    - hook id: julia-project
    - duration: [TIME]

      Example module loaded

    ----- stderr -----
    ");
}

#[test]
fn script_file() {
    let context = TestEnv::new()
        .with_file("my_script.jl", r#"println("Hello from script file!")"#)
        .init_git();

    context.write_config(indoc::indoc! {r"
        repos:
          - repo: local
            hooks:
              - id: julia-script
                name: julia-script
                language: julia
                entry: my_script.jl
                always_run: true
                verbose: true
                pass_filenames: false
    "});

    context.git().add(".");

    cmd_snapshot!(context, context.run(), @r"
    success: true
    exit_code: 0
    ----- stdout -----
    julia-script.............................................................Passed
    - hook id: julia-script
    - duration: [TIME]

      Hello from script file!

    ----- stderr -----
    ");
}

#[test]
fn remote_hook() {
    let context = TestEnv::new()
        .with_config(indoc::indoc! {r"
        repos:
          - repo: https://github.com/prek-ci/julia-hooks
            rev: v1.0.0
            hooks:
              - id: hello
                always_run: true
                verbose: true
    "})
        .init_git();

    cmd_snapshot!(context, context.run(), @"
    success: true
    exit_code: 0
    ----- stdout -----
    hello....................................................................Passed
    - hook id: hello
    - duration: [TIME]

      This is a remote julia hook
      Args: hello

    ----- stderr -----
    ");
}
