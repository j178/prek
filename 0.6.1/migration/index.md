# Migrating from Other Hook Tools

Move one hook at a time when replacing an existing setup. Keep the old hook available until the equivalent `prek` hook has run successfully on the whole repository and in CI.

## From pre-commit

Start with the two-step path in the [Quickstart](<https://prek.j178.dev/0.6.1/quickstart/index.md#already-using-pre-commit>). The [Compatibility](<https://prek.j178.dev/0.6.1/compatibility/index.md>) and [Differences](<https://prek.j178.dev/0.6.1/diff/index.md>) pages cover the cases worth checking when a repository depends on less common behavior.

## From lint-staged or Husky

A lint-staged command usually becomes a [`repo = "local"`](<https://prek.j178.dev/0.6.1/local-hooks/index.md>) hook. For example, this hook runs the project's ESLint installation and lets `prek` append matching filenames:

```toml
[[repos]]
repo = "local"

[[repos.hooks]]
id = "eslint"
name = "eslint"
language = "system"
entry = "npm exec -- eslint"
files = "\\.[cm]?[jt]sx?$"
pass_filenames = true
```

```yaml
repos:
  - repo: local
    hooks:
      - id: eslint
        name: eslint
        language: system
        entry: npm exec -- eslint
        files: '\.[cm]?[jt]sx?$'
        pass_filenames: true
```

The project must install its Node dependencies before this hook runs. Map the rest of the setup as follows:

| Existing concept | prek equivalent |
| --- | --- |
| lint-staged file glob | `files`, `types`, `types_or`, and `exclude` |
| Filenames appended to a command | `pass_filenames = true`, which is the default |
| Command discovers its own files | `pass_filenames = false` |
| Shell pipeline or expansion | Prefer a direct command; otherwise set `shell` explicitly |
| Husky hook script | A Git stage plus `prek install` |

If a Husky script also performs unrelated work, keep that work in a project script and call the script from a local hook. You can then run the same script outside Git.

## From Lefthook

Translate each Lefthook command into a local hook:

| Lefthook concept | prek equivalent |
| --- | --- |
| Hook name such as `pre-commit` or `pre-push` | Hook `stages` and an installed Git hook |
| `commands.<name>.run` | Local hook `entry` and `args` |
| `{staged_files}` | The default `pass_filenames = true` behavior |
| `glob` and `exclude` | `files`, `types`, and `exclude` |
| Parallel command groups | Hooks with the same `priority` |

Installing a Git hook and making a check eligible for that stage are separate choices. For example:

```toml
default_install_hook_types = ["pre-commit", "pre-push"]

[[repos]]
repo = "local"

[[repos.hooks]]
id = "tests"
name = "tests"
language = "system"
entry = "cargo test"
pass_filenames = false
stages = ["pre-push"]
```

Give independent hooks the same explicit [`priority`](<https://prek.j178.dev/0.6.1/reference/configuration/index.md#priority>) only after checking that they do not modify the same files or contend for shared state.

## Keep the existing hook during rollout

From the main checkout, run `prek install`. On Git 2.54 or later, a new registration leaves a custom directory hook in place. Git runs prek first and the custom script afterwards. Remove the custom script when you have moved its checks into prek.

On older Git versions, or when installing shims explicitly, prek moves an existing custom script to `<hook-name>.legacy`. The shim runs the legacy script before prek. After verifying that its checks have been migrated, use `prek install --scope repo --force` to remove the legacy copy. Uninstalling a shim while migration mode is active restores the original script.

## Migration checklist

1. Put each existing check in a local or remote hook.
2. Confirm file filtering and whether the command accepts filenames.
3. Configure every Git stage that the old tool handled.
4. Stage the config and run `prek run --all-files`.
5. Add the same command to [CI](<https://prek.j178.dev/0.6.1/ci/index.md>).
6. Install the Git hooks with `prek install`.
7. Remove the old tool and dependencies only after local and CI runs agree.
