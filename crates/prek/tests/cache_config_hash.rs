mod common;

use assert_cmd::assert::OutputAssertExt;

use crate::common::{TestEnv, cmd_snapshot};

/// Match the existing prek-action key relative to the invocation directory, even
/// when run arguments change directory or silence normal output.
#[test]
fn standalone_config() {
    let context = TestEnv::new()
        .with_config("repos: [{repo: ./missing, rev: v1.0.0, hooks: [{id: example}]}]")
        .with_files([
            ("src/ignored/prek.toml", "repos = []\n"),
            (".prekignore", "src/ignored/\n"),
        ])
        .init_git();

    cmd_snapshot!(context, context.command().args([
        "cache", "config-hash", "--cd", "src", "--all-files", "-qq",
    ]), @"
    success: true
    exit_code: 0
    ----- stdout -----
    12679624feff6b0fe068e3aad34e2dc4a8f29c58340fff142a99779f654c3645

    ----- stderr -----
    ");
}

/// Cargo selects the package table first. The Python config straddles a project
/// table, so hashing a source range would miss a revision or include the version.
#[test]
fn manifest_sections() {
    let package = "[package.metadata.prek]\nrepos = []\n";
    let workspace = "[workspace.metadata.prek]\nrepos = []\nfail_fast = true\n";
    let context = TestEnv::new()
        .with_file("app/Cargo.toml", package)
        .init_git();

    let hash = |version: &str, rev: &str| {
        context.write_file(
            "pyproject.toml",
            indoc::formatdoc! {r#"
                [tool]
                prek.fail_fast = true

                [project]
                version = "{version}"

                [[tool.prek.repos]]
                repo = "./missing"
                rev = "{rev}"
                hooks = [{{ id = "example" }}]
            "#},
        );
        context
            .command()
            .args(["cache", "config-hash"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone()
    };

    let initial = hash("1.0", "v1.0.0");
    context.write_file("app/Cargo.toml", format!("{package}{workspace}"));
    assert_eq!(initial, hash("1.1", "v1.0.0"));

    let updated = hash("1.1", "v2.0.0");
    assert_ne!(initial, updated);

    context.write_file("app/Cargo.toml", workspace);
    assert_ne!(updated, hash("1.1", "v2.0.0"));
}
