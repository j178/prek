# Cookbook

Short recipes for setup patterns that go beyond the default project-local workflow.

## Enable a Global Hook with Git Config

On Git 2.54 or later, run this command once, from any directory, to enable prek across your repositories:

```bash
prek install --scope global
```

When you commit, prek discovers the configuration in that repository. If the repository has no configuration, the commit proceeds. Use `--hook-type` to register another event, for example `prek install --scope global --hook-type pre-push`.

> [!WARNING]
>
> **Only enable discovery for repositories you trust**
>
> A repository you commit to can run the hooks in its configuration with your user permissions. If you work with untrusted repositories, choose a fixed configuration you control. See the [Security Guide](<https://prek.j178.dev/0.6.1/security/index.md>).

To run the same checks everywhere, pass your configuration file at install time:

```bash
prek install --scope global --config ~/.config/prek/global-hooks.toml
```

prek records the absolute path and reads the file each time the hook runs. You can edit it without reinstalling. For example, to run gitleaks:

```toml
[[repos]]
repo = "https://github.com/gitleaks/gitleaks"
rev = "v8.24.2"
hooks = [{ id = "gitleaks" }]
```

A repository or worktree installation takes precedence for the same event, including an executable prek or pre-commit shim. To see which hooks Git will run in the current checkout, use `git hook list --show-scope pre-commit`.

### Disable a global hook in one repository

prek names its configured hooks `prek-managed-<event>`. The following command disables prek's `pre-commit` hook in one repository and its linked worktrees.

```bash
git config --local hook.prek-managed-pre-commit.enabled false
```

Git honors this setting even after `prek install --scope repo`. Other hooks for the same event still run. Remove the override to inherit the setting again.

```bash
git config --local --unset hook.prek-managed-pre-commit.enabled
```

### Remove a global config-based hook

```bash
prek uninstall --scope global --hook-type pre-commit
prek uninstall --scope global --all
```

The first command removes the global pre-commit registration. The second removes all global events installed by prek. If you previously registered a hook manually, remove its section by name, for example `git config --global --remove-section hook.prek-pre-commit`.

## More recipes

- [Run an existing project linter or formatter](<https://prek.j178.dev/0.6.1/local-hooks/index.md>)
- [Run hooks in continuous integration](<https://prek.j178.dev/0.6.1/ci/index.md>)
- [Migrate while preserving an existing Git hook](<https://prek.j178.dev/0.6.1/migration/index.md#keep-the-existing-hook-during-rollout>)
