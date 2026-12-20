use assert_cmd::assert::OutputAssertExt;

use crate::common::TestEnv;

fn assert_blob(context: &TestEnv, revision: &str, expected: &str) {
    context
        .git()
        .command()
        .args(["show", revision])
        .assert()
        .success()
        .stdout(expected.to_owned());
}

const EOF_HOOK: &str = r"
repos:
  - repo: builtin
    hooks:
      - id: end-of-file-fixer
        files: ^doc\.txt$
        stage_fixed: true
";

/// The following hook sees the accepted fix in the index. A separate local edit
/// in the same file survives the commit without entering that index.
#[test]
fn partially_staged_file() {
    let config = format!(
        "{EOF_HOOK}{}",
        r#"
  - repo: local
    hooks:
      - id: inspect-index
        name: inspect index
        language: system
        entry: python3 -c 'import subprocess; assert subprocess.check_output(["git", "show", ":doc.txt"]).endswith(b"\n")'
        files: ^doc\.txt$
        priority: 0
"#
    );
    let context = TestEnv::new()
        .with_config(config)
        .with_file("doc.txt", "original\n")
        .init_git();
    context.git().commit("initial");
    context.install().assert().success();

    let staged = "first\n2\n3\n4\n5\n6\nlast";
    context.write_file("doc.txt", staged);
    context.git().add("doc.txt");
    // Selecting the same stage on the CLI does not grant permission to stage.
    context
        .run()
        .args(["end-of-file-fixer", "--stage", "pre-commit"])
        .assert()
        .failure();
    assert_blob(&context, ":doc.txt", staged);

    let working = staged.replace("first", "mine");
    context.write_file("doc.txt", &working);
    context.git().commit("include the fix");
    assert_blob(&context, "HEAD:doc.txt", &format!("{staged}\n"));
    context.git().run(["diff", "--cached", "--exit-code"]);
    assert_eq!(context.read("doc.txt"), format!("{working}\n"));
}

/// One invalid file must keep *all* of this formatter's changes out of the index.
#[test]
fn builtin_with_remaining_findings() {
    let context = TestEnv::new()
        .with_config(
            r"
repos:
  - repo: builtin
    hooks:
      - id: pretty-format-json
        args: [--autofix]
        stage_fixed: true
",
        )
        .with_file("a.json", "{\"v\":1}\n")
        .with_file("b.json", "{")
        .init_git();
    context.install().assert().success();
    context
        .git()
        .command()
        .args(["commit", "-m", "invalid"])
        .assert()
        .failure();
    assert_blob(&context, ":a.json", "{\"v\":1}\n");
    assert_eq!(context.read("a.json"), "{\n  \"v\": 1\n}\n");
}

/// Git's display settings must not break either patch: the hook fix goes into
/// the index, and the user's unstaged edit returns to the worktree.
#[test]
fn patches_ignore_diff_display_settings() {
    let context = TestEnv::new()
        .with_config(
            "repos: [{repo: builtin, hooks: [{id: trailing-whitespace, stage_fixed: true}]}]",
        )
        .with_file("doc.txt", "first\nmiddle  \nlast\n")
        .with_file("notes.txt", "first\nstaged\nlast\n")
        .init_git();
    context.git().run(["config", "diff.context", "0"]);
    context.git().run(["config", "diff.noprefix", "true"]);
    context.install().assert().success();
    context.write_file("notes.txt", "first\nmine\nlast\n");

    context.git().commit("trim the middle line");
    assert_blob(&context, "HEAD:doc.txt", "first\nmiddle\nlast\n");
    assert_blob(&context, "HEAD:notes.txt", "first\nstaged\nlast\n");
    assert_eq!(context.read("notes.txt"), "first\nmine\nlast\n");
}

/// A custom indent is written verbatim. It is harmless for a scalar, but can
/// make a formatted array invalid JSON. Only the first fix belongs in a commit.
#[test]
fn custom_json_indent() {
    let context = TestEnv::new()
        .with_config(
            r"
repos:
  - repo: builtin
    hooks:
      - id: pretty-format-json
        args: [--autofix, --indent=.]
        stage_fixed: true
",
        )
        .with_file("scalar.json", "1")
        .init_git();
    context.install().assert().success();
    context.git().commit("format scalar");
    assert_blob(&context, "HEAD:scalar.json", "1\n");

    context.write_file("array.json", "[1]");
    context.git().add("array.json");
    context
        .git()
        .command()
        .args(["commit", "-m", "format array"])
        .assert()
        .failure();
    assert_blob(&context, ":array.json", "[1]");
    assert_eq!(context.read("array.json"), "[\n.1\n]\n");
}

/// Some fixes expose further matches. Stage a fixed point, but never apply the
/// next edit while verifying the first one.
#[test]
fn verify_written_files_without_rewriting_them() {
    let markdown_dots = "[--chars=., --markdown-linebreak-ext=txt]";
    for (id, args, input, fixed, can_commit) in [
        (
            "replace-pattern",
            "['(?i)foo', 'foo']",
            "FOO foo\n",
            "foo foo\n",
            true,
        ),
        ("replace-pattern", "['a', 'aa']", "a\n", "aa\n", false),
        (
            "trailing-whitespace",
            markdown_dots,
            "note...\n",
            "note\n",
            true,
        ),
        // Removing the final dot exposes a Markdown hard break. A second pass
        // would preserve its two spaces and remove the dot before them.
        (
            "trailing-whitespace",
            markdown_dots,
            "note.  .\n",
            "note.  \n",
            false,
        ),
    ] {
        let config = format!(
            r"
repos:
  - repo: builtin
    hooks:
      - id: {id}
        args: {args}
        files: ^doc\.txt$
        stage_fixed: true
",
        );
        let context = TestEnv::new()
            .with_config(config)
            .with_file("doc.txt", input)
            .init_git();
        context.install().assert().success();

        let commit = context
            .git()
            .command()
            .args(["commit", "-m", "fix"])
            .assert();
        if can_commit {
            commit.success();
            assert_blob(&context, "HEAD:doc.txt", fixed);
        } else {
            commit.failure();
            assert_blob(&context, ":doc.txt", input);
        }
        assert_eq!(context.read("doc.txt"), fixed);
    }
}

/// Only a nonzero result with an eligible fix gets a retry. That retry must
/// both succeed and leave the worktree alone.
#[test]
fn external_formatter_exit_protocol() {
    let cases = [
        ("zero", true, "x"),
        ("one", true, "xx"),
        ("bad", false, "xx"),
        ("changes-again", false, "xx"),
        #[cfg(unix)]
        ("signal", false, "x"),
    ];
    for (input, success, runs) in cases {
        let context = TestEnv::new()
            .with_config(
                r"
repos:
  - repo: local
    hooks:
      - id: format
        name: format
        language: system
        entry: python3 format.py
        files: ^doc\.txt$
        stage_fixed: true
",
            )
            .with_file("doc.txt", input)
            .with_file(
                "format.py",
                indoc::indoc! {r"
            from pathlib import Path
            import sys

            with Path('.git/runs').open('a') as f:
                f.write('x')
            path = Path(sys.argv[1])
            before = path.read_bytes()
            if not before.endswith(b'\n'):
                path.write_bytes(before + b'\n')
                if before == b'signal':
                    import os, signal
                    os.kill(os.getpid(), signal.SIGTERM)
                sys.exit(before != b'zero')
            if before == b'changes-again\n':
                path.write_bytes(b'another edit\n')
            sys.exit(before == b'bad\n')
        "},
            )
            .init_git();
        context.install().assert().success();
        let commit = context
            .git()
            .command()
            .args(["commit", "-m", "format"])
            .assert();
        if success {
            commit.success();
            assert_blob(&context, "HEAD:doc.txt", &format!("{input}\n"));
        } else {
            commit.failure();
            assert_blob(&context, ":doc.txt", input);
        }
        assert_eq!(context.read(".git/runs"), runs);
    }
}

/// A hook that stages its own edit leaves a clean worktree. Its index change
/// still blocks the commit, even when the hook exits successfully.
#[test]
fn hook_changes_the_index_itself() {
    let context = TestEnv::new()
        .with_config(
            r#"
repos:
  - repo: local
    hooks:
      - id: self-stage
        name: self-stage
        language: system
        entry: >-
          python3 -c 'from pathlib import Path; import subprocess;
          Path("doc.txt").write_bytes(b"fixed\n");
          subprocess.run(["git", "add", "doc.txt"], check=True)'
        files: ^doc\.txt$
        stage_fixed: true
"#,
        )
        .with_file("doc.txt", "original\n")
        .init_git();
    context.install().assert().success();
    context
        .git()
        .command()
        .args(["commit", "-m", "self-staged"])
        .assert()
        .failure();
    assert_blob(&context, ":doc.txt", "fixed\n");
}

/// Once a hook leaves unstaged edits, later fixes stay in the worktree for
/// review, whether or not they touch the same file.
#[test]
fn earlier_unaccepted_change() {
    for (earlier_path, expected_worktree) in
        [("doc.txt", "review me\n"), ("other.txt", "original\n")]
    {
        let config = format!(
            r#"
repos:
  - repo: local
    hooks:
      - id: change
        name: change
        language: system
        entry: python3 -c 'from pathlib import Path; Path("{earlier_path}").write_bytes(b"review me")'
        priority: 0
  - repo: builtin
    hooks:
      - id: end-of-file-fixer
        files: ^doc\.txt$
        stage_fixed: true
        priority: 0
"#
        );
        let context = TestEnv::new()
            .with_config(config)
            .with_file("doc.txt", "original")
            .with_file("other.txt", "other")
            .init_git();
        context.install().assert().success();

        context
            .git()
            .command()
            .args(["commit", "-m", "review"])
            .assert()
            .failure();
        assert_blob(&context, ":doc.txt", "original");
        assert_blob(&context, ":other.txt", "other");
        assert_eq!(context.read("doc.txt"), expected_worktree);
    }
}

/// A command that takes no filenames can stage its matching files in each
/// project, but rewriting an additional tracked file disqualifies the whole patch.
#[test]
fn external_without_filenames() {
    let context = TestEnv::new()
        .with_workspace(["left", "right"], indoc::indoc! {r#"
            repos:
              - repo: local
                hooks:
                  - id: format
                    name: format
                    language: system
                    entry: python3 -c 'import sys; from pathlib import Path; assert len(sys.argv) == 1; [p.write_bytes(b"fixed\0") for p in Path(".").glob("*.bin")]'
                    files: ^input
                    pass_filenames: false
                    stage_fixed: true
        "#})
        .with_file("left/input[1].bin", "left\0")
        .with_file("right/input[1].bin", "right\0")
        .init_git();
    context.install().assert().success();

    context.git().commit("fix both projects");
    assert_blob(&context, "HEAD:left/input[1].bin", "fixed\0");
    assert_blob(&context, "HEAD:right/input[1].bin", "fixed\0");

    context.write_file("left/input[1].bin", "changed\0");
    context.write_file("left/other.bin", "outside\0");
    context.git().add(".");
    context
        .git()
        .command()
        .args(["commit", "-m", "overbroad"])
        .assert()
        .failure();
    assert_blob(&context, ":left/input[1].bin", "changed\0");
    assert_blob(&context, ":left/other.bin", "outside\0");
    assert_eq!(context.read("left/other.bin"), "fixed\0");
}

/// Right stages its fix while left's formatter is still running. Neither
/// project should mistake the other's worktree or index changes for its own.
#[test]
fn sibling_can_stage_while_formatter_runs() {
    let context = TestEnv::new()
        .with_workspace(
            ["left", "right"],
            indoc::indoc! {r"
                repos:
                  - repo: local
                    hooks:
                      - id: format
                        name: format
                        language: system
                        entry: python3 ../format.py
                        files: ^input$
                        stage_fixed: true
            "},
        )
        .with_file("left/input", "left")
        .with_file("right/input", "right")
        .with_file(
            "format.py",
            indoc::indoc! {r"
                from pathlib import Path
                import subprocess
                import time

                Path('input').write_bytes(b'fixed')
                deadline = time.monotonic() + 10
                while True:
                    if Path.cwd().name == 'left':
                        other = subprocess.check_output(['git', 'show', ':right/input'], cwd='..')
                    else:
                        other = Path('../left/input').read_bytes()
                    if other == b'fixed':
                        break
                    if time.monotonic() >= deadline:
                        raise SystemExit('timed out waiting for the sibling formatter')
                    time.sleep(0.02)
            "},
        )
        .init_git();
    context.install().assert().success();

    context
        .git()
        .command()
        .args(["commit", "-m", "fix both projects"])
        .env("PREK_CONCURRENT_HOOKS", "2")
        .env_remove("PREK_NO_CONCURRENCY")
        .assert()
        .success();
    assert_blob(&context, "HEAD:left/input", "fixed");
    assert_blob(&context, "HEAD:right/input", "fixed");
}

/// A pathspec commit uses a second index. Falling back must not leave a
/// reverse staged diff or accidentally complete that commit.
#[test]
fn temporary_index() {
    let context = TestEnv::new()
        .with_config(EOF_HOOK)
        .with_file("doc.txt", "first\n")
        .init_git();
    context.git().commit("initial");
    context.install().assert().success();
    context.write_file("doc.txt", "second");
    context
        .git()
        .command()
        .args(["commit", "--only", "-m", "partial", "--", "doc.txt"])
        .assert()
        .failure();
    assert_blob(&context, "HEAD:doc.txt", "first\n");
    context.git().run(["diff", "--cached", "--exit-code"]);
}

/// Git replaces an index by name even if the old inode was shared.
#[test]
fn hard_linked_alternate_index() -> anyhow::Result<()> {
    let context = TestEnv::new()
        .with_config(EOF_HOOK)
        .with_file("doc.txt", "original")
        .init_git();
    let alternate = context.child(".git/alternate");
    fs_err::create_dir(alternate.path())?;
    let index = alternate.join("index");
    fs_err::hard_link(context.child(".git/index").path(), &index)?;

    context
        .command()
        .args(["hook-impl", "--hook-type", "pre-commit"])
        .env("GIT_INDEX_FILE", &index)
        .assert()
        .failure();

    assert_eq!(context.read("doc.txt"), "original\n");
    context
        .git()
        .command()
        .env("GIT_INDEX_FILE", &index)
        .args(["show", ":doc.txt"])
        .assert()
        .success()
        .stdout("original");
    Ok(())
}

/// Resolving a conflict to HEAD leaves the path in `MERGE_MSG` but not in the
/// staged diff. The fixer may run on that path, but must not stage its edits.
#[test]
fn merge_resolution_identical_to_head() {
    let context = TestEnv::new()
        .with_config(EOF_HOOK)
        .with_file("doc.txt", "base")
        .init_git();
    let git = context.git();
    git.commit("base").run(["checkout", "-b", "topic"]);
    context.write_file("doc.txt", "topic");
    git.add("doc.txt")
        .commit("topic")
        .run(["checkout", "master"]);
    context.write_file("doc.txt", "ours");
    git.add("doc.txt").commit("ours");

    git.command().args(["merge", "topic"]).assert().failure();
    context.write_file("doc.txt", "ours");
    git.add("doc.txt").run(["diff", "--cached", "--exit-code"]);
    context.install().assert().success();

    git.command()
        .args(["commit", "-m", "resolved"])
        .assert()
        .failure();
    assert_blob(&context, ":doc.txt", "ours");
    assert_eq!(context.read("doc.txt"), "ours\n");
}
