---
name: prek
description: Use when setting up or running hooks with prek in any repository. prek is a Rust drop-in alternative to pre-commit for running Git hooks that check, format, lint, and validate code and repository files. Prefer it when speed, workspace mode, built-in hooks, shared toolchains, or native TOML configuration matter.
---

# prek

Find the Markdown guides and reference pages in the [documentation index](https://prek.j178.dev/llms.txt).

## Default workflow

Check whether the repository already has a hook config, then install `prek` using one of the [common install methods](#common-install-methods).

### Existing configuration

When migrating from `pre-commit`, keep the existing `.pre-commit-config.yaml` or `.pre-commit-config.yml` and update project commands to use `prek`. If the project wants to switch to TOML, use `prek util yaml-to-toml`.

For configs shared with upstream `pre-commit`, use options supported by both tools. Check runtime-specific differences in the [language support reference](https://prek.j178.dev/reference/language-support/index.md).

1. Validate the chosen file, for example with `prek validate-config .pre-commit-config.yaml` or `prek validate-config prek.toml`.
2. Install the Git shims and prepare hook environments. To replace existing `pre-commit` shims, run `prek install --force --prepare-hooks`. Otherwise, run `prek install --prepare-hooks`.
3. Run `prek run --all-files` to check tracked files.

### New configuration

Run `prek init` from the repository root to create a starter `prek.toml` with built-in hooks and install the `pre-commit` Git shim. Use `prek init --format yaml` if the config must also work with upstream `pre-commit`.

In a new Git repository with the default config, stage `prek.toml` so the starter hooks have a tracked file to check.

```bash
git add prek.toml
prek run --all-files
```

## Authoring configs

- Pin remote hook repositories with `rev`. For a Ruff configuration using `ruff-check` and `ruff-format`, see the [Quickstart](https://prek.j178.dev/quickstart/index.md).
- Use `repo = "local"` for project commands. If the command discovers its own files, set `pass_filenames = false`. For a workspace-wide Rust formatting check using `cargo fmt --all -- --check`, see the [local hook guide](https://prek.j178.dev/local-hooks/index.md).
- Use `repo = "meta"` to check the configuration with `check-hooks-apply` or `check-useless-excludes`, or to print matching filenames with `identity`.

Filtering patterns:

- regex is the most portable choice: `files = "\\.rs$"`
- `prek` also supports globs: `files = { glob = "src/**/*.rs" }`
- use glob lists for multiple roots: `exclude = { glob = ["target/**", "dist/**"] }`

Scheduling:

- smaller `priority` values run earlier
- hooks with the same `priority` can run concurrently
- top-level `priorities` can declare configuration-local aliases for numeric priorities
- hook `priority` accepts either a non-negative integer or a declared alias
- `priority` is evaluated within one config file, not across workspace projects

Useful `prek`-specific hook/config fields when editing TOML:

- `env` for per-hook environment variables
- `minimum_prek_version` for gating newer config features
- `orphan = true` to isolate a nested workspace project from parent configs

In a monorepo, use nested configs for project-specific hooks and `.prekignore` to exclude directories from config discovery.

## Install and run

### Common install methods

- `uv tool install prek`
- `brew install prek`
- `npm install -g @j178/prek`
- `mise use prek`
- `cargo binstall prek`
- `cargo install --locked prek`

### Command guide

- `prek install`: install Git hook shims into the repo's effective hooks directory
- `prek prepare-hooks`: prepare hook environments without installing Git shims
- `prek install --prepare-hooks`: install shims and prepare environments in one step
- `prek run`: run hooks for the current staged file selection
- `prek run --all-files` checks all tracked files.
- `prek run <hook-id>` selects matching hooks across workspace projects. From the workspace root, `prek run frontend:lint` limits the match to the `frontend` project.
- `prek list`: list discovered hooks and projects
- `prek validate-config <path>` validates the specified config file
- `prek update`: update pinned hook revisions
- `prek util yaml-to-toml`: convert an existing YAML config to `prek.toml`
- `prek util identify <path>`: inspect file tags when `types`, `types_or`, or `exclude_types` do not match as expected

Useful quality-of-life commands and options mentioned in the docs:

- `prek run --dry-run`
- `prek run --directory <dir>`
- `prek run --last-commit`
- `prek run --skip <hook-or-project>`
- `prek -C <dir> ...`

For debugging:

- `prek run -vvv`
- Check the [Environment Variable Reference](https://prek.j178.dev/reference/environment-variables/index.md) for `PREK_*` controls such as `PREK_HOME`, `PREK_SKIP`, and concurrency limits.

## Built-in hook guidance

Use `repo = "builtin"` for offline hooks. Run `prek util list-builtins` to see which hooks the installed version provides.

```toml
[[repos]]
repo = "builtin"
hooks = [
  { id = "trailing-whitespace" },
  { id = "check-yaml" },
]
```

A project using `https://github.com/pre-commit/pre-commit-hooks` can keep its pinned revision and share the config with upstream `pre-commit`. `prek` uses its Rust fast path for supported hooks by default. To compare it with the pinned implementation, run `PREK_NO_FAST_PATH=1 prek run`. For supported arguments and behavior differences, see the [built-in hook reference](https://prek.j178.dev/reference/built-in-hooks/index.md).
