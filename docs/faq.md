# FAQ

## Why did no hook run?

`prek run` checks staged files by default. If nothing relevant is staged, or all
staged files are excluded by the hook's filters, there is nothing to run. Try:

```bash
prek run --all-files --dry-run
```

Also check the hook's `stages`, file filters, and any `PREK_SKIP` or `SKIP`
value. See [Debugging](debugging.md#a-hook-is-skipped-or-receives-no-files) for
the full checklist.

## Why is the first run slower?

The first run may clone hook repositories, select toolchains, and prepare
isolated environments. Later runs reuse those results from `PREK_HOME`. CI jobs
with an empty filesystem pay this setup cost again unless they restore a
compatible cache.

## Why did a formatter change files but fail the commit?

This prevents Git from committing changes you have not reviewed. Inspect the
formatter's changes, stage the intended result, then commit again:

```bash
git diff
git add path/to/file
git commit
```

The next run checks the newly staged content. See
[When a hook modifies files](running-hooks.md#when-a-hook-modifies-files).

## Why must a changed config be staged?

For a normal staged-file run, prek temporarily hides unstaged changes so hooks
see the exact content that Git would commit. A staged source file paired with an
unstaged config would mix two snapshots, so prek asks you to stage new or
changed config files first.

## How do I skip one hook temporarily?

Set a comma-separated selector list for that command:

```bash
PREK_SKIP=ruff git commit -m "Update generated files"
```

Use this only when the repository's policy allows it. Prefer a selective skip
over `git commit --no-verify`, which bypasses the entire Git hook chain.

## I updated `.prekignore`, why didn't discovery change?

Workspace discovery is cached. If you edited `.prekignore`, run the command with `--refresh` to force a fresh project discovery so the changes are picked up. For example:

```bash
prek run --refresh
```

## What does `prek install --prepare-hooks` do?

It installs the Git hooks that invoke prek and prepares the environments for the tools in your
prek configuration. Without `--prepare-hooks`, prek prepares those environments on the first run.
The older spelling `--install-hooks` remains an alias.

`prek install` selects Git events using `--hook-type` or `default_install_hook_types`, defaulting
to `pre-commit`. A hook's `stages` setting determines when that tool can run.

## How does prek install Git hooks?

On Git 2.54 or later, `prek install` registers new hooks in Git config.
Git runs these before scripts in its hooks directory, including scripts installed by other tools.
Run `git hook list --show-scope pre-commit` to see what Git will run for a given event.
Older Git clients only run directory hooks.

On older Git versions, prek installs scripts (shims) in the effective hooks directory.
If an event already has a prek or pre-commit shim, reinstalling updates the shim in place,
even after upgrading Git. This preserves the order of custom `.legacy` hooks, which run before
prek. To move an event to Git config, run `prek uninstall -t <event>` followed by
`prek install -t <event>` on Git 2.54 or later. Uninstalling the shim restores the legacy script.

`prek uninstall --all` removes the hooks managed by prek, including installations that use a
different mechanism for each event.

To enable prek across repositories on Git 2.54 or later, run `prek install --scope global`.
By default it uses the committing repository's configuration and skips repositories without
one. Pass `--config` to use one fixed configuration everywhere.
See [Enable a Global Hook with Git Config](cookbook.md#enable-a-global-hook-with-git-config).

## How do I install hooks for one worktree?

In a linked worktree, `prek install` defaults to worktree scope. In the main checkout, it
defaults to repository scope. Use `--scope` to choose explicitly from either checkout.

```console
$ prek install --scope repo -t pre-commit
$ prek install --scope worktree -t pre-commit
$ prek uninstall --scope worktree -t pre-commit
```

The first command shares a hook across the repository. The second overrides that event in the
current checkout. The third removes the override so the shared hook runs again.
`prek uninstall` uses the same default scope as `prek install` and `--all` applies to that scope.

!!! note "New worktrees inherit a copy of the source worktree's hooks"

    `git worktree add` copies the source worktree's `config.worktree`, including any
    hooks installed with `prek install --scope worktree`. Later changes apply to each
    copy independently. To fall back to a repository or global hook, run
    `prek uninstall --scope worktree --hook-type pre-commit` in the new worktree.

Private installations require Git 2.54 or later. On older Git versions, use
`prek install --scope repo` from a linked worktree to install a repository shim. Git uses each
checkout's effective hooks directory to find shims. On supported Git versions, migrate any existing
shared shim for the same event before installing a private hook.

## How does `core.hooksPath` affect installation?

`core.hooksPath` controls directory hooks. Git runs configured hooks even when this setting
points to `/dev/null`. When managing shims, prek honors repository-local and worktree-local
`core.hooksPath` settings. For global or system settings it refuses to modify the shared
directory. In shim mode, `prek install --force` writes to the repository's default hooks directory.

Use `prek install --git-dir <GIT_DIR>` to install shims explicitly in `<GIT_DIR>/hooks`,
including when preparing a Git template.

## How do I use hooks from private repositories?

prek supports cloning hooks from private repositories that require authentication.
prek first clones with interactive terminal prompts disabled so non-interactive runs do
not hang. If a clone fails with an authentication error and prek is not running in CI,
it retries with terminal prompts enabled so Git can ask for credentials. In CI,
interactive prompts remain disabled, so you still need to configure credentials via
credential helpers, environment variables, or SSH.

### Option 1: Credential helpers (recommended)

If you use GitHub CLI, Git Credential Manager, macOS Keychain, or similar tools,
authentication often works automatically with no extra configuration:

```shell
# GitHub CLI users: configure git to use gh for credentials
gh auth setup-git

# Download configured hook repositories and prepare their environments
prek prepare-hooks
```

Other credential helpers that work out of the box:

- **macOS**: Keychain (`credential.helper=osxkeychain`)
- **Windows**: Git Credential Manager (`credential.helper=manager`)
- **Linux**: GNOME Keyring, KWallet, or `credential.helper=store` when storing credentials in plaintext is acceptable

You can also use `GIT_ASKPASS` to point to a custom credential program:

```shell
export GIT_ASKPASS=/path/to/credential-script
```

### Option 2: SSH URLs

Use SSH URLs in your project configuration instead of HTTPS:

=== "prek.toml"

    ```toml
    [[repos]]
    repo = "git@github.com:myorg/private-hooks.git"
    rev = "v1.0.0"
    hooks = [
      { id = "my-hook" }
    ]
    ```

=== ".pre-commit-config.yaml"

    ```yaml
    repos:
      - repo: git@github.com:myorg/private-hooks.git
        rev: v1.0.0
        hooks:
          - id: my-hook
    ```

This works automatically if you have SSH keys configured with an agent.

### Option 3: URL rewriting with tokens (for CI)

In CI environments without credential helpers, use environment variables to
rewrite HTTPS URLs to include credentials:

```shell
# GitHub Actions example
export GIT_CONFIG_COUNT=1
export GIT_CONFIG_KEY_0="url.https://oauth2:${GITHUB_TOKEN}@github.com/.insteadOf"
export GIT_CONFIG_VALUE_0="https://github.com/"

# Or using GIT_CONFIG_PARAMETERS (more compact)
export GIT_CONFIG_PARAMETERS="'url.https://oauth2:${GITHUB_TOKEN}@github.com/.insteadOf=https://github.com/'"
```

> **Security note:** Be careful with tokens in environment variables. Ensure your
> CI system masks secrets in logs.

## How is `prek` pronounced?

Like "wreck", but with a "p" sound instead of the "w" at the beginning.
The name comes from saying "pre-commit" and stopping right after the hard "k"
sound; it can also be read as short for "pre-check".
