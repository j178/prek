# Changelog

## 0.6.2

Released on 2026-12-21.

### Highlights

#### Faster JSON validation and formatting

We replaced the separate parsers behind `check-json`, `check-jsonc`, `check-json5`, and `pretty-format-json` with a single new parser, `prek-json`. The rewrite makes these built-in hooks faster on large files. They also handle invalid input more consistently and report errors more precisely. For example, `check-json` pinpoints trailing commas, and `pretty-format-json --autofix` reports duplicate keys without rewriting the file.

On a 5.7 MB array of JSON objects, `check-json` took **19% less time** and `pretty-format-json` took **61% less time** than in 0.6.1. Peak memory use for the formatting check fell from **82 MiB to 18 MiB**. These are medians from 30 CLI runs on an already formatted file. Small files saw little change. ([\#3185](<https://github.com/j178/prek/pull/3185>), [\#3186](<https://github.com/j178/prek/pull/3186>), [\#3187](<https://github.com/j178/prek/pull/3187>), [\#3189](<https://github.com/j178/prek/pull/3189>), [\#3200](<https://github.com/j178/prek/pull/3200>), [\#3201](<https://github.com/j178/prek/pull/3201>))

### Enhancements

- `prek validate-config` now catches unknown hook IDs and invalid hook settings. By default, it skips remote revisions that aren't cached. Use `prek validate-config --full` to fetch missing revisions and check every hook without installing or running it. ([\#3144](<https://github.com/j178/prek/pull/3144>))
- prek can now better infer which Python version a hook needs, even when the requirement comes from a dependency. ([\#2396](<https://github.com/j178/prek/pull/2396>))
- Use `types = ["just"]` to match justfiles and `.just` modules. ([\#3183](<https://github.com/j178/prek/pull/3183>))

### Bug fixes

- prek now ignores your project's manifest when installing local Julia, Dart, and Haskell hooks. ([\#3190](<https://github.com/j178/prek/pull/3190>))
- prek now sets `safe.directory` for Git commands it runs in its own temporary worktrees. ([\#3198](<https://github.com/j178/prek/pull/3198>))
- On Linux, prek can now download `uv` from PyPI and its mirrors even when the wheel lists its platform tags in a different order. ([\#3151](<https://github.com/j178/prek/pull/3151>))
- Remote Node.js hooks install correctly with npm versions older than 7.18.0. ([\#3179](<https://github.com/j178/prek/pull/3179>))

### Other changes

- Document when [Rust hooks](<https://prek.j178.dev/reference/language-support/#rust>) can run the wrong binary in a Cargo workspace. ([\#3192](<https://github.com/j178/prek/pull/3192>))
- Release archives, PyPI and npm packages, and Docker images now include `THIRD_PARTY_NOTICES` alongside `LICENSE`. ([\#3204](<https://github.com/j178/prek/pull/3204>))
- Thank you to [Gwyneth Peña-Siguenza](<https://github.com/madebygps>) for sponsoring prek! ([\#3172](<https://github.com/j178/prek/pull/3172>))

### Contributors

- @nikosavola
- @j178

## 0.6.1

Released on 2026-12-07.

### Highlights

On Git 2.54 or later, prek registers new hooks directly in Git config. The `--scope` option controls where a hook runs. ([\#3126](<https://github.com/j178/prek/pull/3126>))

- `prek install --scope worktree` installs a hook for one checkout. This is the default in a linked worktree, so a plain `prek install` there preserves the shared repository hook. Running `prek uninstall` in that worktree removes the override. ([\#3127](<https://github.com/j178/prek/pull/3127>))
- `prek install --scope repo` shares a hook across the repository's worktrees. This is the default in the main checkout. ([\#3127](<https://github.com/j178/prek/pull/3127>))
- `prek install --scope global` installs hooks across all your repositories. The default event is `pre-commit`. Add `--hook-type pre-push` to run checks before a push. The global hook uses each repository's configuration and skips repositories without one. Pass `--config <path>` to use one configuration everywhere. ([\#3128](<https://github.com/j178/prek/pull/3128>))

For a given event, the most specific prek registration takes precedence. Run `git hook list --show-scope pre-commit` to see which hooks apply in your checkout. ([\#3128](<https://github.com/j178/prek/pull/3128>))

### Enhancements

- Register new repository hooks in Git config on Git 2.54 or later so they can run alongside custom hook scripts. Reinstalling an existing prek or pre-commit shim updates it in place ([\#3126](<https://github.com/j178/prek/pull/3126>))
- Install shared hooks from a linked worktree with `prek install --scope repo`, including on Git versions before 2.54. The main checkout uses this scope by default ([\#3127](<https://github.com/j178/prek/pull/3127>))
- Opt out of prek's global `pre-commit` hook in one repository with `git config --local hook.prek-managed-pre-commit.enabled false` ([\#3128](<https://github.com/j178/prek/pull/3128>), [\#3129](<https://github.com/j178/prek/pull/3129>))
- Run the prebuilt Windows x64 and ARM64 binaries without a separate installation of the Visual C++ runtime ([\#3121](<https://github.com/j178/prek/pull/3121>))
- Check whether pinned hook commits are still reachable during `prek update` on Git versions before 2.45 ([\#3138](<https://github.com/j178/prek/pull/3138>))

### Performance

- Avoid sorting all available versions when choosing a managed toolchain for a hook ([\#3125](<https://github.com/j178/prek/pull/3125>))

### Bug fixes

- Report unreachable commit pins with `prek update --check` and `prek update --exit-code` even when the pin has no `# frozen:` comment ([\#3135](<https://github.com/j178/prek/pull/3135>))
- Repair stale `# frozen:` comments for SHA-256 commit pins with `prek update --freeze` ([\#3137](<https://github.com/j178/prek/pull/3137>))
- Skip Node.js prereleases unless the hook explicitly requests one, including when reusing a cached toolchain or hook environment ([\#3123](<https://github.com/j178/prek/pull/3123>))
- Keep Haskell hook executables runnable when their cached environment is restored on another machine ([\#3122](<https://github.com/j178/prek/pull/3122>))

### Documentation

- Clarify how to set up a new repository or migrate an existing pre-commit configuration with the `prek` agent skill ([\#3134](<https://github.com/j178/prek/pull/3134>), [\#3136](<https://github.com/j178/prek/pull/3136>))

### Other changes

- Prefer the hybrid post-quantum key exchange `X25519MLKEM768` for HTTPS downloads made by prek (rustls 0.23.48) ([\#3120](<https://github.com/j178/prek/pull/3120>))

### Contributors

- @shaanmajid
- @j178

## 0.6.0

Released on 2026-12-01.

### Breaking changes

Most users can upgrade to 0.6 without changing their configuration or scripts. The two CLI changes below align prek's exit codes with `pre-commit`.

- If you pass hook names and `--hook-stage` to `prek run`, it now exits with status `1` when none of those hooks matches the requested stage. To run every hook configured for a stage, omit the hook names. ([\#3105](<https://github.com/j178/prek/pull/3105>))
- `prek update` and `prek autoupdate` now validate every `--repo` argument before updating any revisions. A single unknown repository makes the command exit with status `1`. Use the `repo` value as written in your config. ([\#3106](<https://github.com/j178/prek/pull/3106>))
- When `SSL_CERT_FILE` or `SSL_CERT_DIR` is non-empty, prek's HTTP client (`reqwest`) trusts only the CA certificates loaded from those paths, even if it finds none. If you used these variables to add a private CA, include the public roots you need in the same trust bundle. To use the system trust store, unset both variables and set `PREK_SYSTEM_CERTS=true`. `PREK_NATIVE_TLS` remains a deprecated alias. ([\#2964](<https://github.com/j178/prek/pull/2964>))

### Highlights

#### Faster repeat checks with `prek update`

`prek update` now reuses Git objects from earlier checks while still looking for new upstream tags. In our GitHub benchmark, repeat runs of `prek update --check` took **62–74% less time** with a warm cache. Median time fell from 2.20 s to 0.84 s for `pre-commit/pre-commit-hooks` and from 3.04 s to 0.80 s for `crate-ci/typos`. ([\#3080](<https://github.com/j178/prek/pull/3080>))

#### Configure hooks in `pyproject.toml` or `Cargo.toml`

Keep your hooks in the manifest you already use. Put the same settings you would use in `prek.toml` under `[tool.prek]` in `pyproject.toml`, or under `[package.metadata.prek]` or `[workspace.metadata.prek]` in `Cargo.toml`. A standalone hook configuration in the same directory still takes precedence. ([\#3093](<https://github.com/j178/prek/pull/3093>))

#### Include formatter fixes in the same commit

Set `stage_fixed = true` on a formatter to let the installed Git `pre-commit` hook include verified fixes to matching staged files in the same commit. This saves a second round of `git add` and `git commit`. Manual `prek run` invocations still leave fixes in the working tree for review. ([\#3085](<https://github.com/j178/prek/pull/3085>))

```toml
# pyproject.toml
[[tool.prek.repos]]
repo = "builtin"
hooks = [{ id = "end-of-file-fixer", stage_fixed = true }]
```

### Enhancements

- Allow pre-commit hooks to stage verified fixes ([\#3085](<https://github.com/j178/prek/pull/3085>))
- Load hook configuration from pyproject.toml and Cargo.toml ([\#3093](<https://github.com/j178/prek/pull/3093>))
- Restore prebuilt packages for RISC-V Linux ([\#3087](<https://github.com/j178/prek/pull/3087>))
- Skip the full history walk for new pre-push refs ([\#3035](<https://github.com/j178/prek/pull/3035>))
- Support `{config_dir}` in hook entries and arguments ([\#3089](<https://github.com/j178/prek/pull/3089>))

### Performance

- Extract toolchain archives with synchronous tar and ZIP readers ([\#3094](<https://github.com/j178/prek/pull/3094>))
- Keep small packs when fetching hook repositories ([\#3076](<https://github.com/j178/prek/pull/3076>))
- Read pre-push diff bases from git rev-list ([\#3090](<https://github.com/j178/prek/pull/3090>))
- Reuse Git objects across hook update checks ([\#3080](<https://github.com/j178/prek/pull/3080>))
- Reuse cached Git objects when fetching another hook revision ([\#3078](<https://github.com/j178/prek/pull/3078>))
- Reuse installed hook environments across try-repo runs ([\#3082](<https://github.com/j178/prek/pull/3082>))
- Reuse the installed hook manifest during update checks ([\#3083](<https://github.com/j178/prek/pull/3083>))
- Skip tag discovery when fetching hook repositories ([\#3075](<https://github.com/j178/prek/pull/3075>))

### Contributors

- @j178
- @eshattow
- @patrick-immometrica

## 0.5.12

Released on 2026-11-26.

### Enhancements

- Explain empty final diffs after hook changes ([\#3057](<https://github.com/j178/prek/pull/3057>))
- Replace pre-commit shims during installation ([\#3054](<https://github.com/j178/prek/pull/3054>))

### Performance

- Skip unnecessary content reads during file identification ([\#3049](<https://github.com/j178/prek/pull/3049>))

### Bug fixes

- Fix post-merge squash status environment variable ([\#3053](<https://github.com/j178/prek/pull/3053>))
- Protect running hooks from cache cleanup ([\#3068](<https://github.com/j178/prek/pull/3068>))
- Skip binary and BOM-marked UTF-16/32 files in text fixers ([\#3058](<https://github.com/j178/prek/pull/3058>))
- Select Haskell package executables explicitly ([\#3067](<https://github.com/j178/prek/pull/3067>))
- Skip unreleased `mise` versions ([\#3071](<https://github.com/j178/prek/pull/3071>))

### Documentation

- Add sponsor recognition to README and website ([\#3051](<https://github.com/j178/prek/pull/3051>))

### Contributors

- @tianhaogutum
- @j178
- @YvanY0
- @flying-sheep

## 0.5.11

Released on 2026-11-16.

### Enhancements

- Add `prek install --hook-command` to customize how Git hooks launch prek ([\#3002](<https://github.com/j178/prek/pull/3002>))
- Bundle the `py.typed` marker in wheels ([\#3011](<https://github.com/j178/prek/pull/3011>))
- Match installer glibc requirements to release builds ([\#3024](<https://github.com/j178/prek/pull/3024>))
- Stream completed hook groups without progress output ([\#3004](<https://github.com/j178/prek/pull/3004>))
- Support NUL-separated file lists with `--files0-from` ([\#3013](<https://github.com/j178/prek/pull/3013>))

### Performance

- Infer hook effects to skip unnecessary Git diffs ([\#3014](<https://github.com/j178/prek/pull/3014>))
- Automatically group read-only hooks ([\#3020](<https://github.com/j178/prek/pull/3020>))
- Cache file contents across read-only builtin hooks ([\#3021](<https://github.com/j178/prek/pull/3021>))

### Bug fixes

- Preserve number precision in `pretty-format-json` ([\#3033](<https://github.com/j178/prek/pull/3033>))
- Quote installed hook arguments for the shell ([\#3034](<https://github.com/j178/prek/pull/3034>))

### Contributors

- @j178
- @patrick-immometrica
- @MaicoTimmerman
- @tisonkun

## 0.5.10

Released on 2026-11-04.

### Enhancements

- Add a builtin `replace-pattern` hook ([\#2981](<https://github.com/j178/prek/pull/2981>))

### Bug fixes

- Avoid downloading Node prereleases by default ([\#2995](<https://github.com/j178/prek/pull/2995>))
- Keep file checks out of rayon's recursive frames ([\#2999](<https://github.com/j178/prek/pull/2999>))
- Skip Node releases without a compatible archive ([\#2996](<https://github.com/j178/prek/pull/2996>))

### Documentation

- Add equivalent prek.toml examples throughout the documentation ([\#2979](<https://github.com/j178/prek/pull/2979>))

### Contributors

- @connorbrinton
- @j178

## 0.5.9

Released on 2026-10-30.

### Enhancements

- Add `normalize-indentation` builtin hook ([\#2967](<https://github.com/j178/prek/pull/2967>))
- Allow overriding the uv install version ([\#2923](<https://github.com/j178/prek/pull/2923>))
- Embed dependency metadata in release binaries ([\#2976](<https://github.com/j178/prek/pull/2976>))
- Select musl Bun builds when glibc is unavailable ([\#2972](<https://github.com/j178/prek/pull/2972>))

### Performance

- Improve workspace discovery performance ([\#2936](<https://github.com/j178/prek/pull/2936>))

### Bug fixes

- Preserve clean-filtered files during stashing ([\#2915](<https://github.com/j178/prek/pull/2915>))

### Contributors

- @j178
- @tchernobog

## 0.5.7

Released on 2026-10-21.

### Enhancements

- Support system Rust toolchains without rustup ([\#2887](<https://github.com/j178/prek/pull/2887>))

### Performance

- Use blocking file checks for CPU-heavy builtin hooks ([\#2910](<https://github.com/j178/prek/pull/2910>))

### Other changes

- Update CA root crates and uv for the eMudhra intermediate CA compromise ([\#2919](<https://github.com/j178/prek/pull/2919>))

### Contributors

- @shaanmajid
- @j178

## 0.5.6

Released on 2026-10-19.

### Enhancements

- Add builtin hook `check-commit-trailers` ([\#2885](<https://github.com/j178/prek/pull/2885>))
- Add builtin hook `check-signed-commit` ([\#2725](<https://github.com/j178/prek/pull/2725>))

### Performance

- Enable PGO for native release builds ([\#2890](<https://github.com/j178/prek/pull/2890>))
- Reduce hook process launches with balanced batches ([\#2907](<https://github.com/j178/prek/pull/2907>))
- Resolve hook commands before batching ([\#2840](<https://github.com/j178/prek/pull/2840>))

### Bug fixes

- Accept UTF-8 BOM in `check-json` ([\#2879](<https://github.com/j178/prek/pull/2879>))
- Preserve unquoted dotted revisions in `prek update` ([\#2853](<https://github.com/j178/prek/pull/2853>))

### Documentation

- Document standalone installer options ([\#2859](<https://github.com/j178/prek/pull/2859>))
- Update benchmarks for prek 0.5.5 ([\#2786](<https://github.com/j178/prek/pull/2786>))

### Other changes

- Enable ICF for release builds ([\#2891](<https://github.com/j178/prek/pull/2891>))
- Update uv to 0.13.0 ([\#2856](<https://github.com/j178/prek/pull/2856>))

### Contributors

- @ebuildy
- @j178
- @shaanmajid

## 0.5.5

Released on 2026-10-05.

### Enhancements

- Add Nushell completion generation ([\#2785](<https://github.com/j178/prek/pull/2785>))
- Add `ppc64le` wheel and binary builds ([\#2809](<https://github.com/j178/prek/pull/2809>))

### Performance

- Avoid JSON imports when querying Python interpreters ([\#2790](<https://github.com/j178/prek/pull/2790>))
- Avoid duplicate diffs after hooks rewrite files ([\#2815](<https://github.com/j178/prek/pull/2815>))
- Batch file reads in shebang checks ([\#2793](<https://github.com/j178/prek/pull/2793>))
- Check cached hook environments concurrently ([\#2797](<https://github.com/j178/prek/pull/2797>))
- Overlap Git discovery with worktree status checks ([\#2821](<https://github.com/j178/prek/pull/2821>))
- Query staged additions only for case conflicts ([\#2802](<https://github.com/j178/prek/pull/2802>))
- Reduce worker overhead in XML and pygrep checks ([\#2789](<https://github.com/j178/prek/pull/2789>))
- Reuse Git worktree state during hook startup ([\#2787](<https://github.com/j178/prek/pull/2787>))
- Reuse intent-to-add paths when saving unstaged changes ([\#2788](<https://github.com/j178/prek/pull/2788>))
- Run Git queries concurrently for case-conflict checks ([\#2792](<https://github.com/j178/prek/pull/2792>))
- Share Bun and Deno version queries across environments ([\#2795](<https://github.com/j178/prek/pull/2795>))
- Share Lua runtime probes across hook environments ([\#2796](<https://github.com/j178/prek/pull/2796>))
- Share Ruby version queries across hook environments ([\#2794](<https://github.com/j178/prek/pull/2794>))
- Share mise version queries across hook environments ([\#2798](<https://github.com/j178/prek/pull/2798>))
- Skip site initialization in Python interpreter probes ([\#2822](<https://github.com/j178/prek/pull/2822>))
- Skip untracked files in destroyed symlink checks ([\#2799](<https://github.com/j178/prek/pull/2799>))
- Skip unused file input for always-run hooks ([\#2813](<https://github.com/j178/prek/pull/2813>))

### Bug fixes

- Preserve staged and unstaged changes on conflicted stash restore ([\#2803](<https://github.com/j178/prek/pull/2803>))
- Default missing `core.fileMode` in shebang checks ([\#2832](<https://github.com/j178/prek/pull/2832>))
- Match protected branch patterns from the start ([\#2829](<https://github.com/j178/prek/pull/2829>))
- Normalize explicit paths in shebang index checks ([\#2831](<https://github.com/j178/prek/pull/2831>))
- Preserve empty `trailing-whitespace` character sets ([\#2830](<https://github.com/j178/prek/pull/2830>))
- Reject empty files in `check-json` ([\#2826](<https://github.com/j178/prek/pull/2826>))
- Reject trailing data in `check-json` ([\#2828](<https://github.com/j178/prek/pull/2828>))
- Round up file sizes in `check-added-large-files` ([\#2827](<https://github.com/j178/prek/pull/2827>))

### Documentation

- Redesign the prek badge and refresh logo details ([\#2818](<https://github.com/j178/prek/pull/2818>))

### Contributors

- @imphil
- @j178

## 0.5.4

Released on 2026-09-28.

### Highlights

#### Faster builtin hooks

In our end-to-end benchmark, prek is about 38% faster than 0.5.3, with some builtin hooks up to 273% faster (`check-yaml`: 273%, `check-json`: 80%, `check-merge-conflict`: 71%).

### Enhancements

- Add `include_deleted` to allow hooks to include deleted files ([\#2733](<https://github.com/j178/prek/pull/2733>))
- Add `--check` and simplify `end-of-file-fixer` ([\#2764](<https://github.com/j178/prek/pull/2764>))
- Add `--check` to `file-contents-sorter` ([\#2765](<https://github.com/j178/prek/pull/2765>))
- Add `--check` to `requirements-txt-fixer` ([\#2766](<https://github.com/j178/prek/pull/2766>))
- Add `--check` to `trailing-whitespace` ([\#2763](<https://github.com/j178/prek/pull/2763>))
- Expose and document `prek util generate-shell-completion` ([\#2727](<https://github.com/j178/prek/pull/2727>))
- Support `hide_status` in project and user configuration ([\#2760](<https://github.com/j178/prek/pull/2760>))
- Support look-around regex in builtin pattern hooks ([\#2732](<https://github.com/j178/prek/pull/2732>))

### Performance

- Cache the resolved Git executable on macOS ([\#2726](<https://github.com/j178/prek/pull/2726>))
- Combine and cache Git repository path queries ([\#2724](<https://github.com/j178/prek/pull/2724>))
- Optimize common builtin hook execution ([\#2768](<https://github.com/j178/prek/pull/2768>))
- Optimize scanning in `mixed-line-ending` and `trailing-whitespace` ([\#2769](<https://github.com/j178/prek/pull/2769>))
- Scan `check-merge-conflict` files in fixed-size blocks ([\#2781](<https://github.com/j178/prek/pull/2781>))
- Use SIMD UTF-8 validation in `check-json`, `check-toml`, and `check-yaml` ([\#2770](<https://github.com/j178/prek/pull/2770>))

### Bug fixes

- Retry transient rename failures on Windows ([\#2756](<https://github.com/j178/prek/pull/2756>))
- Use PATH to resolve prek in completion scripts ([\#2719](<https://github.com/j178/prek/pull/2719>))

### Documentation

- Clarify the flow and scope of usage guides ([\#2710](<https://github.com/j178/prek/pull/2710>))
- Reorganize usage guides and reference documentation ([\#2709](<https://github.com/j178/prek/pull/2709>))

### Other changes

- Sync latest identify tags ([\#2762](<https://github.com/j178/prek/pull/2762>))

### Contributors

- @github-actions
- @j178

## 0.5.3

Released on 2026-09-13.

### Enhancements

- Add PEP 740 attestations for PyPI releases ([\#2705](<https://github.com/j178/prek/pull/2705>))
- Add a `check-jsonc` builtin hook ([\#2682](<https://github.com/j178/prek/pull/2682>))
- Allow disabling automatic uv installation ([\#2702](<https://github.com/j178/prek/pull/2702>))

### Bug fixes

- Fix Julia additional dependency specifiers ([\#2703](<https://github.com/j178/prek/pull/2703>))
- Update `granit-parser` to fix YAML flow indentation ([\#2707](<https://github.com/j178/prek/pull/2707>))

### Contributors

- @clbarnes
- @j178
- @tisonkun

## 0.5.2

Released on 2026-09-03.

### Enhancements

- Allow unknown tags by default in `check-yaml` ([\#2678](<https://github.com/j178/prek/pull/2678>))

### Contributors

- @j178

## 0.5.1

Released on 2026-09-01.

### Enhancements

- Add `--hide-status <passed|failed|skipped>` for hook reports ([\#2644](<https://github.com/j178/prek/pull/2644>))
- Add `prek init` for repository setup ([\#2636](<https://github.com/j178/prek/pull/2636>))
- Apply hook `env` during environment creation ([\#2650](<https://github.com/j178/prek/pull/2650>))
- Disable error snippets in `check-yaml` diagnostics ([\#2664](<https://github.com/j178/prek/pull/2664>))
- Show hooks excluded by skip selectors ([\#2645](<https://github.com/j178/prek/pull/2645>))
- Support Pixi for Conda environments ([\#2667](<https://github.com/j178/prek/pull/2667>))
- Support `cargo-binstall` for Rust CLI dependencies ([\#2658](<https://github.com/j178/prek/pull/2658>))
- Warn about unused keys in user settings ([\#2665](<https://github.com/j178/prek/pull/2665>))

### Bug fixes

- Reject unsupported YAML tags in check-yaml ([\#2656](<https://github.com/j178/prek/pull/2656>))

### Documentation

- Clarify local hook documentation ([\#2640](<https://github.com/j178/prek/pull/2640>))
- Clarify pre-commit command compatibility ([\#2635](<https://github.com/j178/prek/pull/2635>))
- Document automatic PR fixes with autofix.ci ([\#2643](<https://github.com/j178/prek/pull/2643>))
- Document check-yaml unsafe support ([\#2632](<https://github.com/j178/prek/pull/2632>))
- Improve setup and workflow documentation ([\#2637](<https://github.com/j178/prek/pull/2637>))

### Other changes

- Drop low-usage release targets ([\#2651](<https://github.com/j178/prek/pull/2651>))
- Generate a prek manifest JSON schema ([\#2648](<https://github.com/j178/prek/pull/2648>))

### Contributors

- @j178

## 0.5.0

Released on 2026-08-27.

### Highlights

#### Choose where hook toolchains come from

`language_version` now accepts a source `preference` alongside the version `request`, letting you control where prek looks for a compatible toolchain when it creates a hook environment. Use `managed` (the default) or `system` to choose which source prek tries first while still allowing fallback and downloads. Use `only-managed` or `only-system` to require one source.

For example, this local Ruff hook requires a Python 3.12 toolchain managed by prek:

```yaml
repos:
  - repo: local
    hooks:
      - id: ruff
        name: ruff
        language: python
        entry: ruff check
        additional_dependencies: [ruff]
        language_version:
          request: "3.12"
          preference: only-managed
```

With `only-managed`, prek reuses a compatible toolchain from its managed store or downloads one when needed. It never falls back to Python from `PATH`, an OS package manager, or a version manager, so toolchain selection does not depend on the developer or CI machine's external environment.

Existing scalar values such as `language_version: "3.12"` continue to work. See [toolchain management and `language_version`](<https://prek.j178.dev/0.5.0/languages/#toolchain-management-and-language_version>) for the full source-selection behavior. ([\#2613](<https://github.com/j178/prek/pull/2613>))

### Breaking changes

The breaking changes in this release are mostly small cleanups, and most users should not be affected.

- Group names can no longer start with `@`. This prefix is now reserved for special group selectors such as the new `@ungrouped` selector. ([\#2617](<https://github.com/j178/prek/pull/2617>))
- `PREK_MAX_CONCURRENCY` has been removed. Use `PREK_CONCURRENT_HOOKS` and `PREK_CONCURRENT_BATCHES` to control hook and per-hook batch concurrency separately. ([\#2620](<https://github.com/j178/prek/pull/2620>))
- The top-level `prek init-template-dir` command has been removed. Use `prek util init-template-dir`, or `prek init-templatedir` for drop-in compatibility with `pre-commit`. ([\#2623](<https://github.com/j178/prek/pull/2623>))
- `prek auto-update` has been removed. Use `prek update`, or `prek autoupdate` for drop-in compatibility with `pre-commit`. ([\#2619](<https://github.com/j178/prek/pull/2619>))

### Enhancements

- Add configurable toolchain source preferences ([\#2613](<https://github.com/j178/prek/pull/2613>))
- Allow explicit `language: python` to opt out of fast-path hooks ([\#2608](<https://github.com/j178/prek/pull/2608>))
- Group `run` and `update` options in CLI help ([\#2629](<https://github.com/j178/prek/pull/2629>))
- Preserve terminal theme contrast for status labels ([\#2592](<https://github.com/j178/prek/pull/2592>))
- Add `@ungrouped` group selector ([\#2617](<https://github.com/j178/prek/pull/2617>))
- Retry uv installation with static musl binary ([\#2600](<https://github.com/j178/prek/pull/2600>))
- Support `{hook_repo}` placeholder in hook `entry` ([\#2602](<https://github.com/j178/prek/pull/2602>))

### Bug fixes

- Expose the git work tree to hooks running outside the git root ([\#2579](<https://github.com/j178/prek/pull/2579>))
- Isolate local hook environment installation ([\#2615](<https://github.com/j178/prek/pull/2615>))
- Preserve hook config deserialization error locations ([\#2573](<https://github.com/j178/prek/pull/2573>))
- Resolve hook log files from their config directory ([\#2580](<https://github.com/j178/prek/pull/2580>))
- Track explicit config paths as absolute paths ([\#2574](<https://github.com/j178/prek/pull/2574>))

### Documentation

- Document prek run architecture ([\#2630](<https://github.com/j178/prek/pull/2630>))
- Publish versioned documentation ([\#2626](<https://github.com/j178/prek/pull/2626>))

### Contributors

- @jeromeheissler
- @gurgeous
- @j178

## 0.4.14

Released on 2026-08-17.

### Enhancements

- Support check-yaml unsafe mode ([\#2546](<https://github.com/j178/prek/pull/2546>))

### Performance

- Reuse allocations in common filters ([\#2548](<https://github.com/j178/prek/pull/2548>))

### Bug fixes

- Accept non-finite floats in check-yaml ([\#2545](<https://github.com/j178/prek/pull/2545>))
- Allow comment-heavy YAML in check-yaml ([\#2554](<https://github.com/j178/prek/pull/2554>))
- Sanitize captured terminal output before replay ([\#2552](<https://github.com/j178/prek/pull/2552>))

### Contributors

- @j178

## 0.4.13

Released on 2026-08-10.

### Highlights

#### Manage hook tools with mise

The new `language: mise` support lets hooks install tools using [`mise`](<https://mise.jdx.dev/>) in an isolated environment:

```yaml
repos:
  - repo: local
    hooks:
      - id: golangci-lint
        name: golangci-lint
        language: mise
        additional_dependencies: ["aqua:golangci/golangci-lint@2"]
        entry: golangci-lint run --fast-only ./...
        pass_filenames: false
```

#### Run commands in hook environments

The new `prek exec` subcommand can run an explicit command in a configured hook's prepared environment. For example, the hook above makes its managed binary available to this command:

```console
$ prek exec golangci-lint -- golangci-lint --version
```

### Enhancements

- Add `mise` language support ([\#2540](<https://github.com/j178/prek/pull/2540>))
- Add `deny-filename-pattern` and `require-filename-pattern` hooks ([\#2488](<https://github.com/j178/prek/pull/2488>))
- Add `prek exec` for running commands in a hook environment ([\#2478](<https://github.com/j178/prek/pull/2478>))
- Add `yaml-language-server:` comment to YAML sample config ([\#2486](<https://github.com/j178/prek/pull/2486>))
- Make `prek cache size` output terminal-aware ([\#2508](<https://github.com/j178/prek/pull/2508>))
- Match file regexes against path bytes ([\#2541](<https://github.com/j178/prek/pull/2541>))
- Show hook aliases in run output ([\#2497](<https://github.com/j178/prek/pull/2497>))
- Show hook descriptions in run output ([\#2490](<https://github.com/j178/prek/pull/2490>))

### Performance

- Avoid env cache scans for skipped hooks ([\#2502](<https://github.com/j178/prek/pull/2502>))
- Cache Node version queries ([\#2500](<https://github.com/j178/prek/pull/2500>))

### Bug fixes

- Fix Node hook installation with npm 11 ([\#2487](<https://github.com/j178/prek/pull/2487>))
- Isolate dependency installs from inherited Git repository state ([\#2506](<https://github.com/j178/prek/pull/2506>))

### Documentation

- Document combined group filtering ([\#2495](<https://github.com/j178/prek/pull/2495>))
- Explain what prek does in README ([\#2507](<https://github.com/j178/prek/pull/2507>))
- Refresh "Why prek" highlights ([\#2474](<https://github.com/j178/prek/pull/2474>))

### Contributors

- @will-wright-eng
- @Repiteo
- @j178

## 0.4.12

Released on 2026-08-03.

### Enhancements

- Add `--require-group` for hook group intersections ([\#2472](<https://github.com/j178/prek/pull/2472>))
- Align fast-path and builtin pre-commit hooks ([\#2433](<https://github.com/j178/prek/pull/2433>))
- Do not shuffle file list for verbose output ([\#2431](<https://github.com/j178/prek/pull/2431>))
- Improve top-level command descriptions ([\#2429](<https://github.com/j178/prek/pull/2429>))
- Install `uv` from Astral CDN and drop source racing ([\#2455](<https://github.com/j178/prek/pull/2455>))
- Make `prek install --force` bypass external hooks paths ([\#2437](<https://github.com/j178/prek/pull/2437>))
- Show builtin hook flags in verbose list output ([\#2427](<https://github.com/j178/prek/pull/2427>))
- Verify uv release archive checksums ([\#2456](<https://github.com/j178/prek/pull/2456>))

### Performance

- Precompute file tags in parallel ([\#2440](<https://github.com/j178/prek/pull/2440>))
- Skip diffs after known hook modifications ([\#2447](<https://github.com/j178/prek/pull/2447>))
- Skip worktree diffs for read-only languages ([\#2432](<https://github.com/j178/prek/pull/2432>))
- Track builtin hook file changes directly ([\#2404](<https://github.com/j178/prek/pull/2404>))

### Bug fixes

- Use full object IDs in diff snapshots ([\#2448](<https://github.com/j178/prek/pull/2448>))

### Documentation

- Add a multi-repository configuration example ([\#2434](<https://github.com/j178/prek/pull/2434>))
- Rewrite benchmark documentation ([\#2469](<https://github.com/j178/prek/pull/2469>))

### Contributors

- @j178
- @BitWeaverDev
- @allanlewis

## 0.4.11

Released on 2026-07-25.

### Highlights

- This release adds two new builtin hooks, `deny-pattern` and `require-pattern`, as native alternatives for `pygrep` use cases. `deny-pattern` fails when a configured pattern is found, while `require-pattern` ensures every selected file contains a match. By matching natively without spawning a Python subprocess, they run over 4x faster than `pygrep` in benchmarks. Note that they use [Rust `regex` syntax](<https://docs.rs/regex/latest/regex/#syntax>), which does not support look-around features such as negative lookbehind.
- `prek run` now supports `--glob <PATTERN>` to run hooks on tracked files matching a glob. It can be repeated or combined with `--files` and `--directory`.
- Hook priorities now support reusable aliases:

  ```toml
  [priorities]
  checks = 10

  [[repos]]
  repo = "builtin"
  hooks = [
    { id = "check-json", priority = "checks" },
    { id = "check-yaml", priority = "checks" },
  ]
  ```

  This makes parallel scheduling easier to read and maintain.

### Enhancements

- Add `deny-pattern` and `require-pattern` builtin hooks ([\#2359](<https://github.com/j178/prek/pull/2359>))
- Support `--glob` patterns in `prek run` ([\#2381](<https://github.com/j178/prek/pull/2381>))
- Support reusable aliases for hook priorities ([\#2331](<https://github.com/j178/prek/pull/2331>))
- Implement `requirements-txt-fixer` as a builtin hook ([\#2390](<https://github.com/j178/prek/pull/2390>))
- Improve user-facing warnings and errors ([\#2380](<https://github.com/j178/prek/pull/2380>))
- Install Node hooks through git url ([\#2394](<https://github.com/j178/prek/pull/2394>))

### Performance

- Reduce blocking-pool overhead in file hooks ([\#2384](<https://github.com/j178/prek/pull/2384>))
- Speed up mixed-line-ending scans with memchr2 ([\#2391](<https://github.com/j178/prek/pull/2391>))

### Bug fixes

- Honor filenames in builtin hook entry and args ([\#2389](<https://github.com/j178/prek/pull/2389>))
- Match identify tags across filename parts ([\#2399](<https://github.com/j178/prek/pull/2399>))
- Preserve hook output order with a shared pipe ([\#2385](<https://github.com/j178/prek/pull/2385>))
- Preserve system download policy when applying metadata ([\#2395](<https://github.com/j178/prek/pull/2395>))

### Contributors

- @j178
- @chrisoro

## 0.4.10

Released on 2026-07-16.

### Enhancements

- Add PHP language support ([\#2314](<https://github.com/j178/prek/pull/2314>))
- Add freeze option to update settings ([\#2323](<https://github.com/j178/prek/pull/2323>))
- Add tag filters to update configuration ([\#2354](<https://github.com/j178/prek/pull/2354>))
- Identify 'mts' and 'cts' as TypeScript files ([\#2209](<https://github.com/j178/prek/pull/2209>))
- Publish Alpine Docker images ([\#2352](<https://github.com/j178/prek/pull/2352>))
- Support builtin and meta in try-repo ([\#2350](<https://github.com/j178/prek/pull/2350>))

### Bug fixes

- Fix Python discovery order ([\#2348](<https://github.com/j178/prek/pull/2348>))
- Fix Windows progress rendering ([\#2328](<https://github.com/j178/prek/pull/2328>))
- Preserve configured repo values for updates ([\#2324](<https://github.com/j178/prek/pull/2324>))
- Scope synthetic `GIT_WORK_TREE` to git commands ([\#2356](<https://github.com/j178/prek/pull/2356>))

### Documentation

- Expand common workflows guide ([\#2351](<https://github.com/j178/prek/pull/2351>))

### Contributors

- @j178

## 0.4.9

Released on 2026-07-11.

Note: This release changes the repository identity schema stored in cached hook environments. Existing hook environments will be invalidated, and prek will reinstall them automatically when needed.

### Enhancements

- Preserve additional dependency order ([\#2311](<https://github.com/j178/prek/pull/2311>))
- Remove parallel Ruby gem installation ([\#2307](<https://github.com/j178/prek/pull/2307>))
- Warn for missing update repositories ([\#2316](<https://github.com/j178/prek/pull/2316>))

### Bug fixes

- Fix mixed workspace selectors ([\#2306](<https://github.com/j178/prek/pull/2306>))
- Fix try-repo local path resolution ([\#2310](<https://github.com/j178/prek/pull/2310>))
- Use resolved gem executable ([\#2308](<https://github.com/j178/prek/pull/2308>))
- Validate complete XML documents in check-xml ([\#2312](<https://github.com/j178/prek/pull/2312>))

### Contributors

- @j178

## 0.4.8

Released on 2026-07-04.

### Enhancements

- Add default\_env configuration ([\#2288](<https://github.com/j178/prek/pull/2288>))
- Rename `auto-update` to `update` ([\#2286](<https://github.com/j178/prek/pull/2286>))

### Bug fixes

- Fix progress collapse ordering ([\#2291](<https://github.com/j178/prek/pull/2291>))
- Fix progress insertion after collapsed rows ([\#2292](<https://github.com/j178/prek/pull/2292>))

### Contributors

- @j178

## 0.4.6

Released on 2026-07-01.

### Enhancements

- Verify managed toolchain downloads before installation ([\#2229](<https://github.com/j178/prek/pull/2229>))
- Add `PREK_DOCKER_NO_INIT` to opt-out Docker `--init` ([\#2242](<https://github.com/j178/prek/pull/2242>))
- Improve subprocess error messages ([\#2257](<https://github.com/j178/prek/pull/2257>))
- Split run concurrency knobs: `PREK_CONCURRENT_HOOKS` and `PREK_CONCURRENT_BATCHES` ([\#2276](<https://github.com/j178/prek/pull/2276>))

### Performance

- Avoid allocating markdown extensions per file ([\#2245](<https://github.com/j178/prek/pull/2245>))
- Avoid unchanged config tracking writes ([\#2247](<https://github.com/j178/prek/pull/2247>))
- Delay trailing whitespace output buffer ([\#2244](<https://github.com/j178/prek/pull/2244>))
- Prefilter VCS permalink lines ([\#2253](<https://github.com/j178/prek/pull/2253>))
- Skip unnecessary submodule updates during hook repo clone ([\#2255](<https://github.com/j178/prek/pull/2255>))

### Documentation

- Document `language_version` inferring for Python and Go ([\#2241](<https://github.com/j178/prek/pull/2241>))

### Other changes

- Refactor env var handling ([\#2277](<https://github.com/j178/prek/pull/2277>))
- Use `serde-saphyr` for YAML string quoting ([\#2228](<https://github.com/j178/prek/pull/2228>))

### Contributors

- @shaanmajid
- @j178

## 0.4.5

Released on 2026-06-15.

### ✨Highlights

0.4.5 completes `prek`'s pre-commit language coverage. With R, Conda, Perl, and coursier now supported, `prek` supports every language available in pre-commit, plus `prek`-only modern languages such as Bun and Deno.

This is full feature parity with pre-commit. The last major compatibility gap is closed, and `prek` is now on the path to 1.0.

### 💚 Sponsorship

If `prek` saves time for you or your team, please consider sponsoring the project on [GitHub Sponsors](<https://github.com/sponsors/j178>). It helps keep new features, performance work, and maintenance moving.

### Enhancements

- Add `Perl` language support ([\#2201](<https://github.com/j178/prek/pull/2201>))
- Add `R` language support ([\#2206](<https://github.com/j178/prek/pull/2206>))
- Add `Conda` language support ([\#2203](<https://github.com/j178/prek/pull/2203>))
- Add `coursier` language support ([\#2194](<https://github.com/j178/prek/pull/2194>))
- Add group filters to list ([\#2152](<https://github.com/j178/prek/pull/2152>))
- Remove legacy repo path support ([\#2150](<https://github.com/j178/prek/pull/2150>))
- Skip cloning fully filtered remote repos ([\#2151](<https://github.com/j178/prek/pull/2151>))

### Performance

- Avoid building JSON trees in syntax hooks ([\#2156](<https://github.com/j178/prek/pull/2156>))
- Scan mixed line endings without line vector ([\#2160](<https://github.com/j178/prek/pull/2160>))
- Skip file scan for always-run no-filename hooks ([\#2155](<https://github.com/j178/prek/pull/2155>))
- Use fixed buffer for EOF scan ([\#2163](<https://github.com/j178/prek/pull/2163>))
- Use fixed buffer for private key scan ([\#2164](<https://github.com/j178/prek/pull/2164>))

### Bug fixes

- Fix pretty-format-json CRLF handling ([\#2210](<https://github.com/j178/prek/pull/2210>))
- Handle missing blobs in diff snapshots ([\#2211](<https://github.com/j178/prek/pull/2211>))
- Ignore coursier channel from working repo ([\#2202](<https://github.com/j178/prek/pull/2202>))

### Contributors

- @j178

## 0.4.4

Released on 2026-06-04.

### Highlights

0.4.4 makes `prek run` easier to watch and easier to slice.

Hook stream output now shows a small live preview under the running hook in the progress UI. Long-running hooks no longer look stuck while they are producing logs, and failed hooks are easier to diagnose because recent output is already visible before the final result.

The new group selector lets a single config support different workflows. Tag hooks with `groups`, then select or exclude those groups at run time:

```yaml
repos:
  - repo: local
    hooks:
      - id: format
        name: Format Python
        language: system
        entry: ruff format
        groups: [format, ci]

      - id: lint
        name: Lint Python
        language: system
        entry: ruff check
        groups: [lint, ci]
```

```bash
prek run --all-files --group ci
prek run --all-files --no-group format
```

This is useful when local development, CI, slow validation, or project-specific checks need different hook sets without splitting the config.

### Enhancements

- Add hook group filters to `prek run` ([\#2141](<https://github.com/j178/prek/pull/2141>))
- Delay hook output preview rendering ([\#2140](<https://github.com/j178/prek/pull/2140>))
- Stream hook output in progress UI ([\#2136](<https://github.com/j178/prek/pull/2136>))

### Bug fixes

- Fix intent-to-add stash restore ([\#2143](<https://github.com/j178/prek/pull/2143>))

### Documentation

- Document hook stage file input ([\#2147](<https://github.com/j178/prek/pull/2147>))

### Contributors

- @j178

## 0.4.3

Released on 2026-05-27.

### Bug fixes

- Ignore stat-only hook rewrites ([\#2131](<https://github.com/j178/prek/pull/2131>))

### Sponsorship

If `prek` saves time for you or your team, please consider sponsoring the project on [GitHub Sponsors](<https://github.com/sponsors/j178>). It helps keep new features, performance work, and maintenance moving.

### Contributors

- @stevbev

## 0.4.2

Released on 2026-05-26.

### Highlights

0.4.2 is mainly about making `prek run` faster in large repos.

`prek` now does less `git diff` work. After hooks run, `prek` uses diff checks to detect files changed by hooks. If a hook modifies files, prek marks that hook as failed. That is important, but full diff snapshots can be slow in big repos, especially when they happen after every hook group.

We skip the expensive diff path in two common cases: built-in hooks that prek knows are read-only, and clean worktrees where a cheap dirty check is enough unless a hook actually changes files. In the right large-repo workload, skipping that work can make runs up to 10x faster.

Workspace mode is faster too. Hooks have historically been too serial. Priority-based concurrency helped, but it required users to choose good `priority` values. Now sibling projects at the same workspace depth run in parallel automatically. Their files do not overlap, so this is safe and needs no extra config. For multi-project workspaces, this can dramatically reduce total hook time.

### Sponsorship

If `prek` saves time for you or your team, please consider sponsoring the project on [GitHub Sponsors](<https://github.com/sponsors/j178>). It helps keep new features, performance work, and maintenance moving.

### Enhancements

- Run same-depth projects concurrently ([\#2110](<https://github.com/j178/prek/pull/2110>))
- Make rustup install profile configurable ([\#2111](<https://github.com/j178/prek/pull/2111>))
- Simplify hook progress folding ([\#2125](<https://github.com/j178/prek/pull/2125>))

### Performance

- Optimize diff checks for clean worktrees ([\#2109](<https://github.com/j178/prek/pull/2109>))
- Skip diff checks for read-only hooks ([\#2108](<https://github.com/j178/prek/pull/2108>))

### Contributors

- @j178
- @Carlomus

## 0.4.1

Released on 2026-05-20.

### Enhancements

- Fix pre-push range after rebase ([\#2089](<https://github.com/j178/prek/pull/2089>))
- Prefer extensions over loose filename tags ([\#2092](<https://github.com/j178/prek/pull/2092>))
- Skip installs for hooks that will not run ([\#2103](<https://github.com/j178/prek/pull/2103>))

### Performance

- Optimize meta hook file scans ([\#2106](<https://github.com/j178/prek/pull/2106>))
- Reduce run filtering allocations ([\#2090](<https://github.com/j178/prek/pull/2090>))

### Contributors

- @j178

## 0.4.0

Released on 2026-05-14.

### Breaking changes

These are narrow cleanup breaks in behavior that was either temporary or never worked correctly. Most users should not need to change anything.

- Generated hook scripts no longer preserve `-q`, `-v`, or `--no-progress` passed to `prek install`. This only affects users who expected those global flags to be baked into installed hooks. ([\#1966](<https://github.com/j178/prek/pull/1966>))
- `language_version` no longer accepts direct executable paths. Use `language_version: system` for a system toolchain, or use a supported version request instead. This path form did not work reliably before, so existing working configs should be unaffected. ([\#1831](<https://github.com/j178/prek/pull/1831>))

### Enhancements

- Expand tilde in `--config`, `--cd`, `--log-file` and `--git-dir` ([\#2063](<https://github.com/j178/prek/pull/2063>))
- Prevent auto-update cooldown downgrades ([\#2055](<https://github.com/j178/prek/pull/2055>))
- Use managed npm cache for node hooks ([\#2075](<https://github.com/j178/prek/pull/2075>))

### Bug fixes

- Fix npm config env overrides for node hooks ([\#2074](<https://github.com/j178/prek/pull/2074>))

### Documentation

- Add cookbook page for enabling Git 2.54 config-based global hooks ([\#2061](<https://github.com/j178/prek/pull/2061>))

### Contributors

- @j178

## 0.3.13

Released on 2026-05-06.

### Bug fixes

- Respect hook filters for message files ([\#2049](<https://github.com/j178/prek/pull/2049>))

### Documentation

- Add Godot Engine to users in README ([\#2047](<https://github.com/j178/prek/pull/2047>))

### Contributors

- @j178
- @Calinou

## 0.3.12

Released on 2026-05-05.

### Highlights

`auto_update.cooldown_days` is now available in both the user-level global config (`~/.config/prek/prek.toml` on Linux and macOS, or `$XDG_CONFIG_HOME/prek/prek.toml` when set; `%APPDATA%\prek\prek.toml` on Windows) and project config. Set a user default for `prek auto-update`, then override it per project when a repository needs a different update cadence.

```toml
[auto_update]
cooldown_days = 7
```

### Enhancements

- Add global auto-update cooldown config ([\#2041](<https://github.com/j178/prek/pull/2041>))
- Add project auto-update cooldown config ([\#2044](<https://github.com/j178/prek/pull/2044>))
- Support `language: dart` ([\#1146](<https://github.com/j178/prek/pull/1146>))

### Bug fixes

- Pass commit message file to workspace hooks ([\#2043](<https://github.com/j178/prek/pull/2043>))
- Preserve non-UTF8 filenames from git ([\#2023](<https://github.com/j178/prek/pull/2023>))
- ruby: put resolved Ruby's bin dir on `$PATH` for `gem` invocations ([\#2021](<https://github.com/j178/prek/pull/2021>))

### Documentation

- Update docs with the new logo and icon ([\#2025](<https://github.com/j178/prek/pull/2025>))
- Point schema docs to SchemaStore ([\#2039](<https://github.com/j178/prek/pull/2039>))

### Contributors

- @j178
- @xiaoyanli-lyft
- @Lutra-Fs

## 0.3.11

Released on 2026-04-27.

### Highlights

Hook entries now have an explicit `shell` option for shell snippets. Set `shell: sh`, `bash`, `pwsh`, `powershell`, or `cmd` when an entry should be evaluated by that shell; leaving it unset keeps prek's direct argv execution.

`prek auto-update` can now filter tag candidates before choosing an update. Both options take glob patterns: use `--include-tag` to only consider matching tag names, and `--exclude-tag` to skip matching tags such as moving tags or prereleases.

### Enhancements

- Add `auto-update --exclude-repo <repo>` to skip repos ([\#1983](<https://github.com/j178/prek/pull/1983>))
- Add `auto-update --exit-code` to exit with non-zero on updates ([\#2002](<https://github.com/j178/prek/pull/2002>))
- Add `auto-update --include-tag <pattern>`/`--exclude-tag <pattern>` to filter tags ([\#1984](<https://github.com/j178/prek/pull/1984>))
- Adds an explicit `shell` hook option for entries that should run as shell source ([\#2004](<https://github.com/j178/prek/pull/2004>))
- Make `--hook-dir` optional for hook-impl ([\#1989](<https://github.com/j178/prek/pull/1989>))
- Skip shim warning when `--script-version` is missing ([\#1990](<https://github.com/j178/prek/pull/1990>))

### Bug fixes

- Install Ruby executable in gem bin ([\#2017](<https://github.com/j178/prek/pull/2017>))
- Use dedicated Android npm package ([\#1982](<https://github.com/j178/prek/pull/1982>))
- Use stable repo keys without breaking cached clones ([\#1995](<https://github.com/j178/prek/pull/1995>))

### Documentation

- Explain prek name ([\#1980](<https://github.com/j178/prek/pull/1980>))
- Clarify `pass_filenames` concurrency docs ([\#1999](<https://github.com/j178/prek/pull/1999>))
- Reorganize documentation references ([\#2005](<https://github.com/j178/prek/pull/2005>))
- Clarify hook author manifest env docs ([\#1991](<https://github.com/j178/prek/pull/1991>))
- docs: add Sentry to users list ([\#1981](<https://github.com/j178/prek/pull/1981>))

### Contributors

- @j178

## 0.3.10

Released on 2026-04-21.

### Enhancements

- Disallow rev for non-remote repos in schema ([\#1964](<https://github.com/j178/prek/pull/1964>))
- Hide up-to-date output in non-verbose mode ([\#1942](<https://github.com/j178/prek/pull/1942>))
- Improve merge conflict marker detection ([\#1937](<https://github.com/j178/prek/pull/1937>))
- Keep finished hooks visible ([\#1967](<https://github.com/j178/prek/pull/1967>))
- Preserve frozen comment spacing in auto-update ([\#1945](<https://github.com/j178/prek/pull/1945>))
- Reimplement `@j178/prek` npm package ([\#1973](<https://github.com/j178/prek/pull/1973>))

### Bug fixes

- Prefer stable Rust toolchains ([\#1974](<https://github.com/j178/prek/pull/1974>))

### Documentation

- Add `SKILL.md` for prek ([\#1950](<https://github.com/j178/prek/pull/1950>))
- Document `gh skill install j178/prek prek` to install prek skill for agents ([\#1951](<https://github.com/j178/prek/pull/1951>))
- Improve compatibility and migration docs ([\#1940](<https://github.com/j178/prek/pull/1940>))

### Other changes

- Sync latest identify tags ([\#1947](<https://github.com/j178/prek/pull/1947>))

### Contributors

- @github-actions
- @renovate
- @j178

## 0.3.9

Released on 2026-04-13.

### Highlight

`prek auto-update` is now stricter about pinned revisions and more useful in CI. It now keeps `rev` and `# frozen:` comments in sync, can detect [impostor commits](<https://docs.zizmor.sh/audits/#impostor-commit>) when validating pinned SHAs, and lets you use `prek auto-update --check` to fail on both available updates and frozen-ref mismatches without rewriting the config.

Examples:

```console
$ prek auto-update
# updates revs and repairs stale `# frozen:` comments

$ prek auto-update --freeze
# writes frozen SHAs with matching `# frozen: <tag>` comments

$ prek auto-update --check
# exits non-zero when updates are available, a `# frozen:` comment is stale,
# or a pinned SHA does not belong to the fetched upstream refs
```

### Enhancements

- Check and sync frozen comments during auto-update ([\#1896](<https://github.com/j178/prek/pull/1896>))
- Handle impostor commits in auto-update ([\#1919](<https://github.com/j178/prek/pull/1919>))
- Add experimental `language: dotnet` support ([\#1871](<https://github.com/j178/prek/pull/1871>))
- Honor repo and worktree `core.hooksPath` ([\#1892](<https://github.com/j178/prek/pull/1892>))
- Add `prek run --no-fail-fast` to override config file ([\#1859](<https://github.com/j178/prek/pull/1859>))
- Add `forbid-new-submodules` as builtin hook ([\#1853](<https://github.com/j178/prek/pull/1853>))
- Clean stale patch files in `cache gc` ([\#1877](<https://github.com/j178/prek/pull/1877>))
- Display auto-update results by config entry ([\#1922](<https://github.com/j178/prek/pull/1922>))
- Restrict patch directory permissions ([\#1876](<https://github.com/j178/prek/pull/1876>))
- Show tag names in `auto-update --freeze` output ([\#1916](<https://github.com/j178/prek/pull/1916>))
- Use a bitset for hook stages ([\#1860](<https://github.com/j178/prek/pull/1860>))

### Bug fixes

- Canonicalize CWD and GIT\_ROOT paths ([\#1878](<https://github.com/j178/prek/pull/1878>))
- Ensure quotes are added for non-string revisions in `auto-update` ([\#1936](<https://github.com/j178/prek/pull/1936>))

### Documentation

- Update docs for case of hooks modifying files with a non-zero exit code ([\#1879](<https://github.com/j178/prek/pull/1879>))

### Contributors

- @RicardoVercetti
- @nathanjmcdougall
- @renovate
- @sadjow
- @j178

## 0.3.8

Released on 2026-03-23.

### Enhancements

- Add experimental `language: deno` support ([\#1516](<https://github.com/j178/prek/pull/1516>))
- Add `pretty-format-json` as builtin hook ([\#915](<https://github.com/j178/prek/pull/915>))
- Add `check-vcs-permalinks` as builtin hook ([\#1842](<https://github.com/j178/prek/pull/1842>))
- Add `check-illegal-windows-names` as builtin hook ([\#1841](<https://github.com/j178/prek/pull/1841>))
- Add `check-shebang-scripts-are-executable` builtin hook ([\#1847](<https://github.com/j178/prek/pull/1847>))
- Add `destroyed-symlinks` builtin hook ([\#1851](<https://github.com/j178/prek/pull/1851>))
- Add `file-contents-sorter` as builtin hook ([\#1846](<https://github.com/j178/prek/pull/1846>))
- Add `--all` flag to `prek uninstall` ([\#1817](<https://github.com/j178/prek/pull/1817>))
- Improve file pattern parse errors ([\#1829](<https://github.com/j178/prek/pull/1829>))
- Validate `uv` binary after download ([\#1825](<https://github.com/j178/prek/pull/1825>))

### Bug fixes

- Fix workspace-relative added file paths ([\#1852](<https://github.com/j178/prek/pull/1852>))
- Relax alias-anchor ratio check for check-yaml ([\#1839](<https://github.com/j178/prek/pull/1839>))

### Contributors

- @j178
- @shaanmajid
- @mvanhorn
- @feliblo
- @Tiryoh

## 0.3.7

Due to a release process failure, this version was republished as 0.3.8.

## 0.3.6

Released on 2026-03-16.

### Enhancements

- Allow selectors for hook ids containing colons ([\#1782](<https://github.com/j178/prek/pull/1782>))
- Rename `prek install-hooks` to `prek prepare-hooks` and `prek install --install-hooks` to `prek install --prepare-hooks` ([\#1766](<https://github.com/j178/prek/pull/1766>))
- Retry auth-failed repo clones with terminal prompts enabled ([\#1761](<https://github.com/j178/prek/pull/1761>))

### Performance

- Optimize `detect_private_key` by chunked reading and using aho-corasick ([\#1791](<https://github.com/j178/prek/pull/1791>))
- Optimize `fix_byte_order_marker` by shifting file contents in place ([\#1790](<https://github.com/j178/prek/pull/1790>))

### Bug fixes

- Align stage defaulting behavior with pre-commit ([\#1788](<https://github.com/j178/prek/pull/1788>))
- Make sure child output is drained in the PTY subprocess ([\#1768](<https://github.com/j178/prek/pull/1768>))
- fix(golang): use `GOTOOLCHAIN=local` when probing system go ([\#1797](<https://github.com/j178/prek/pull/1797>))

### Documentation

- Disambiguate “hook” terminology by renaming "Git hooks" to "Git shims" ([\#1776](<https://github.com/j178/prek/pull/1776>))
- Document compatibility with pre-commit ([\#1767](<https://github.com/j178/prek/pull/1767>))
- Update configuration.md with TOML 1.1 notes ([\#1764](<https://github.com/j178/prek/pull/1764>))

### Other changes

- Sync latest identify tags ([\#1798](<https://github.com/j178/prek/pull/1798>))

### Contributors

- @github-actions
- @j178
- @pcastellazzi
- @deadnews
- @copilot-swe-agent

## 0.3.5

Released on 2026-03-09.

### Enhancements

- Add automatic Ruby download support using rv binaries ([\#1668](<https://github.com/j178/prek/pull/1668>))
- Adjust open file limit on process startup ([\#1705](<https://github.com/j178/prek/pull/1705>))
- Allow parallel gem retry ([\#1732](<https://github.com/j178/prek/pull/1732>))
- Enable system-proxy feature on reqwest ([\#1738](<https://github.com/j178/prek/pull/1738>))
- Expose `--git-dir` to force hook installation target ([\#1723](<https://github.com/j178/prek/pull/1723>))
- Pass `--quiet`, `--verbose`, and `--no-progress` through `prek install` into generated hook scripts ([\#1753](<https://github.com/j178/prek/pull/1753>))
- Respect `core.sharedRepository` for hook permissions ([\#1755](<https://github.com/j178/prek/pull/1755>))
- Support legacy mode hook script ([\#1706](<https://github.com/j178/prek/pull/1706>))
- rust: support `cli:` git dependency 4th segment package disambiguation ([\#1747](<https://github.com/j178/prek/pull/1747>))

### Bug fixes

- Fix Python `__main__.py` entry ([\#1741](<https://github.com/j178/prek/pull/1741>))
- python: strip `UV_SYSTEM_PYTHON` from `uv venv` and `pip install` commands ([\#1756](<https://github.com/j178/prek/pull/1756>))

### Other changes

- Sync latest identify tags ([\#1733](<https://github.com/j178/prek/pull/1733>))

### Contributors

- @Dev-iL
- @tennox
- @shaanmajid
- @is-alnilam
- @github-actions
- @j178

## 0.3.4

Released on 2026-02-28.

### Enhancements

- Allow `pass_filenames` to accept a positive integer ([\#1698](<https://github.com/j178/prek/pull/1698>))
- Install and compile gems in parallel ([\#1674](<https://github.com/j178/prek/pull/1674>))
- Sync identify file-type mappings with pre-commit identify ([\#1660](<https://github.com/j178/prek/pull/1660>))
- Use `--locked` for Rust `cargo install` commands ([\#1661](<https://github.com/j178/prek/pull/1661>))
- Add `PREK_MAX_CONCURRENCY` environment variable for configuring maximum concurrency ([\#1697](<https://github.com/j178/prek/pull/1697>))
- Add `PREK_LOG_TRUNCATE_LIMIT` environment variable for configuring log truncation ([\#1679](<https://github.com/j178/prek/pull/1679>))
- Add support for `python -m prek` ([\#1686](<https://github.com/j178/prek/pull/1686>))

### Bug fixes

- Skip invalid Rust toolchains instead of failing ([\#1699](<https://github.com/j178/prek/pull/1699>))

### Performance

- Bitset-based TagSet refactor: precompute tag masks and speed up hook type filtering ([\#1665](<https://github.com/j178/prek/pull/1665>))

### Documentation

- Document `winget install j178.Prek` ([\#1670](<https://github.com/j178/prek/pull/1670>))

### Contributors

- @uplsh580
- @Svecco
- @dbast
- @drichardson
- @JP-Ellis
- @j178
- @is-alnilam
- @copilot-swe-agent

## 0.3.3

Released on 2026-02-15.

### Enhancements

- Read Python version specifier from hook repo `pyproject.toml` ([\#1596](<https://github.com/j178/prek/pull/1596>))
- Add `#:schema` directives to generated prek.toml ([\#1597](<https://github.com/j178/prek/pull/1597>))
- Add `prek util list-builtins` command ([\#1600](<https://github.com/j178/prek/pull/1600>))
- Expand install source detection to `mise`, `uv tool`, `pipx`, and `asdf` ([\#1605](<https://github.com/j178/prek/pull/1605>), [\#1607](<https://github.com/j178/prek/pull/1607>))
- Add progress bar to `cache clean` and show removal summary ([\#1616](<https://github.com/j178/prek/pull/1616>))
- Make `yaml-to-toml` CONFIG argument optional ([\#1593](<https://github.com/j178/prek/pull/1593>))
- `prek uninstall` removes legacy scripts too ([\#1622](<https://github.com/j178/prek/pull/1622>))

### Bug fixes

- Fix underflow when formatting summary output ([\#1626](<https://github.com/j178/prek/pull/1626>))
- Match `files/exclude` filter against relative path of nested project ([\#1624](<https://github.com/j178/prek/pull/1624>))
- Select `musllinux` wheel tag for uv on musl-based distros ([\#1628](<https://github.com/j178/prek/pull/1628>))

### Documentation

- Clarify `prek list` description ([\#1604](<https://github.com/j178/prek/pull/1604>))

### Contributors

- @ichoosetoaccept
- @shaanmajid
- @soraxas
- @9999years
- @j178

## 0.3.2

Released on 2026-02-06.

### Highlights

- **`prek.toml` is here!**

  You can now use `prek.toml` as an alternative to `.pre-commit-config.yaml` for configuring prek. `prek.toml` mirrors the structure of `.pre-commit-config.yaml`, but TOML is less error-prone. Your existing `.pre-commit-config.yaml` will continue to work, but for new users and new projects, `prek.toml` may make more sense. If you want to switch, run `prek util yaml-to-toml` to convert YAML configs to `prek.toml`. See [configuration docs](<https://prek.j178.dev/0.6.2/configuration/index.md>) for details.

  For example, this config:

  ```yaml
  repos:
    - repo: https://github.com/pre-commit/pre-commit-hooks
      rev: v6.0.0
      hooks:
        - id: check-yaml
  ```

  Can be written as `prek.toml` like this:

  ```toml
  [[repos]]
  repo = "https://github.com/pre-commit/pre-commit-hooks"
  rev = "v6.0.0"
  hooks = [ { id = "check-yaml" } ]
  ```
- **`serde-yaml` has been replaced with `serde-saphyr`**

  We replaced the long-deprecated `serde-yaml` crate with [`serde-saphyr`](<https://crates.io/crates/serde-saphyr>) for YAML parsing. It is written in safe Rust and has better error messages, performance, and security. This lets us provide precise location information for configuration parsing errors, which should make it easier to fix config issues.

  For example, this invalid config:

  ```yaml
  repos:
    - repo: https://github.com/crate-ci/typos
      hooks:
        - id: typos
  ```

  Before:

  ```console
  $ prek run
  error: Failed to parse `.pre-commit-config.yaml`
    caused by: Invalid remote repo: missing field `rev`
  ```

  Now:

  ```console
  $ prek run
  error: Failed to parse `.pre-commit-config.yaml`
  caused by: error: line 2 column 5: missing field `rev` at line 2, column 5
  --> <input>:2:5
    |
  1 | repos:
  2 |   - repo: https://github.com/crate-ci/typos
    |     ^ missing field `rev` at line 2, column 5
  3 |     hooks:
  4 |       - id: typos
    |
  ```
- **`prek util` subcommands**

  We added a new `prek util` top-level command for miscellaneous utilities that don't fit into other categories. The first two utilities are:

  - `prek util identify`: shows the identification tags of files that prek uses for file filtering, which can be useful for debugging and writing `types/types_or/exclude_types` filters.
  - `prek util yaml-to-toml`: converts `.pre-commit-config.yaml` to `prek.toml`.

  We also moved `prek init-template-dir` under `prek util` for better organization. The old `prek init-template-dir` command is still available (hidden) as an alias for backward compatibility.

### Enhancements

- Add `prek util identify` subcommand ([\#1554](<https://github.com/j178/prek/pull/1554>))
- Add `prek util yaml-to-toml` to convert `.pre-commit-config.yaml` to `prek.toml` ([\#1584](<https://github.com/j178/prek/pull/1584>))
- Detect install source for actionable upgrade hints ([\#1540](<https://github.com/j178/prek/pull/1540>))
- Detect prek installed by the standalone installer ([\#1545](<https://github.com/j178/prek/pull/1545>))
- Implement `serialize_yaml_scalar` using `serde-saphyr` ([\#1534](<https://github.com/j178/prek/pull/1534>))
- Improve max cli arguments length calculation ([\#1518](<https://github.com/j178/prek/pull/1518>))
- Move `identify` and `init-template-dir` under the `prek util` top-level command ([\#1574](<https://github.com/j178/prek/pull/1574>))
- Replace serde-yaml with serde-saphyr (again) ([\#1520](<https://github.com/j178/prek/pull/1520>))
- Show precise location for config parsing error ([\#1530](<https://github.com/j178/prek/pull/1530>))
- Support `Julia` language ([\#1519](<https://github.com/j178/prek/pull/1519>))
- Support `prek.toml` ([\#1271](<https://github.com/j178/prek/pull/1271>))
- Added `PREK_QUIET` environment variable support ([\#1513](<https://github.com/j178/prek/pull/1513>))
- Remove upper bound constraint of uv version ([\#1588](<https://github.com/j178/prek/pull/1588>))

### Bug fixes

- Do not make the child a session leader ([\#1586](<https://github.com/j178/prek/pull/1586>))
- Fix FilePattern schema to accept plain strings ([\#1564](<https://github.com/j178/prek/pull/1564>))
- Use semver fallback sort when tag timestamps are equal ([\#1579](<https://github.com/j178/prek/pull/1579>))

### Documentation

- Add `OpenClaw` to the list of users ([\#1517](<https://github.com/j178/prek/pull/1517>))
- Add `cachix/devenv`, `apache/lucene`, `copper-project/copper-rs` as projects using prek ([\#1531](<https://github.com/j178/prek/pull/1531>), [\#1514](<https://github.com/j178/prek/pull/1514>), [\#1569](<https://github.com/j178/prek/pull/1569>))
- Add document about authoring remote hooks ([\#1571](<https://github.com/j178/prek/pull/1571>))
- Add `llms.txt` generation for LLM-friendly documentation ([\#1553](<https://github.com/j178/prek/pull/1553>))
- Document using `--refresh` to pick up `.prekignore` changes ([\#1575](<https://github.com/j178/prek/pull/1575>))
- Fix PowerShell completion instruction syntax ([\#1568](<https://github.com/j178/prek/pull/1568>))
- Update quick start to use `prek.toml` ([\#1576](<https://github.com/j178/prek/pull/1576>))

### Other changes

- Include `prek.toml` in run hint for config filename ([\#1578](<https://github.com/j178/prek/pull/1578>))

### Contributors

- @fatelei
- @domenkozar
- @makeecat
- @fllesser
- @j178
- @copilot-swe-agent
- @oopscompiled
- @rmuir
- @shaanmajid

## 0.3.1

Released on 2026-01-31.

### Enhancements

- Add `language: swift` support ([\#1463](<https://github.com/j178/prek/pull/1463>))
- Add `language: haskell` support ([\#1484](<https://github.com/j178/prek/pull/1484>))
- Extract go version constraint from `go.mod` ([\#1457](<https://github.com/j178/prek/pull/1457>))
- Warn when config file exists but fails to parse ([\#1487](<https://github.com/j178/prek/pull/1487>))
- Add GitHub artifact attestations to release and build-docker workflow ([\#1494](<https://github.com/j178/prek/pull/1494>), [\#1497](<https://github.com/j178/prek/pull/1497>))
- Allow `GIT_CONFIG_PARAMETERS` for private repository authentication ([\#1472](<https://github.com/j178/prek/pull/1472>))
- Show progress bar when running builtin hooks ([\#1504](<https://github.com/j178/prek/pull/1504>))

### Bug fixes

- Cap ARG\_MAX at `1<<19` for safety ([\#1506](<https://github.com/j178/prek/pull/1506>))
- Don't check Python executable path in health check ([\#1496](<https://github.com/j178/prek/pull/1496>))

### Documentation

- Include `CocoIndex` as a project using prek ([\#1477](<https://github.com/j178/prek/pull/1477>))
- Add commands for artifact verification using GitHub Attestations ([\#1500](<https://github.com/j178/prek/pull/1500>))

### Contributors

- @halms
- @Haleshot
- @simono
- @tisonkun
- @fllesser
- @j178
- @shaanmajid

## 0.3.0

Released on 2026-01-22.

### Highlights

- `prek cache gc` (also available via `prek gc` for pre-commit compatibility) is finally here! You can now run `prek cache gc` to clean up unused repos, hook envs and tool versions from prek cache.
- `language: bun` is now supported, making it possible to write and run hooks with [Bun](<https://bun.sh/>).

### Enhancements

- Implement `prek cache gc` ([\#1410](<https://github.com/j178/prek/pull/1410>))

  - Bootstrap tracking configs from workspace cache ([\#1417](<https://github.com/j178/prek/pull/1417>))
  - Show total size `prek cache gc` removed ([\#1418](<https://github.com/j178/prek/pull/1418>))
  - Show accurate repo and hook details in `prek cache gc -v` ([\#1420](<https://github.com/j178/prek/pull/1420>))
  - `prek cache gc` remove specific unused tool versions ([\#1422](<https://github.com/j178/prek/pull/1422>))
  - Fix unused tool versions not removed in `prek cache gc` ([\#1436](<https://github.com/j178/prek/pull/1436>))
- Add `language: bun` support ([\#1411](<https://github.com/j178/prek/pull/1411>))

  - Use `git ls-remote --tags` to list bun versions ([\#1439](<https://github.com/j178/prek/pull/1439>))
- Accept `--stage` as an alias for `--hook-stage` in `prek run` ([\#1398](<https://github.com/j178/prek/pull/1398>))
- Expand `~` tilde in `PREK_HOME` ([\#1431](<https://github.com/j178/prek/pull/1431>))
- Support refs to trees ([\#1449](<https://github.com/j178/prek/pull/1449>))

### Bug fixes

- Avoid file lock warning for in-process contention ([\#1406](<https://github.com/j178/prek/pull/1406>))
- Resolve relative repo paths from config file directory ([\#1443](<https://github.com/j178/prek/pull/1443>))
- fix: use `split()` instead of `resolve(None)` for builtin hook argument parsing ([\#1415](<https://github.com/j178/prek/pull/1415>))

### Documentation

- Add `simple-icons` and `ast-grep` to the users of prek ([\#1403](<https://github.com/j178/prek/pull/1403>))
- Improve JSON schema for `repo` field ([\#1432](<https://github.com/j178/prek/pull/1432>))
- Improve JSON schema for builtin and meta hooks ([\#1427](<https://github.com/j178/prek/pull/1427>))
- Add pronunciation entry to FAQ ([\#1442](<https://github.com/j178/prek/pull/1442>))
- Add commitizen to the list of projects using prek ([\#1413](<https://github.com/j178/prek/pull/1413>))
- Move docs to zensical ([\#1421](<https://github.com/j178/prek/pull/1421>))

### Other Changes

- Refactor config layout ([\#1407](<https://github.com/j178/prek/pull/1407>))

### Contributors

- @shaanmajid
- @KevinGimbel
- @jtamagnan
- @jmeickle-theaiinstitute
- @YazdanRa
- @j178
- @mschoettle
- @tisonkun

## 0.2.30

Released on 2026-01-18.

### Enhancements

- Build binaries using minimal-size profile ([\#1376](<https://github.com/j178/prek/pull/1376>))
- Check for duplicate keys in `check-json5` builtin hook ([\#1387](<https://github.com/j178/prek/pull/1387>))
- Preserve quoting style in `auto-update` ([\#1379](<https://github.com/j178/prek/pull/1379>))
- Show warning if file lock acquiring blocks for long time ([\#1353](<https://github.com/j178/prek/pull/1353>))
- Singleflight Python health checks with cached interpreter info ([\#1381](<https://github.com/j178/prek/pull/1381>))

### Bug fixes

- Do not resolve entry for docker\_image ([\#1386](<https://github.com/j178/prek/pull/1386>))
- Fix command lookup on Windows ([\#1383](<https://github.com/j178/prek/pull/1383>))

### Documentation

- Document language support details ([\#1380](<https://github.com/j178/prek/pull/1380>))
- Document that `check-json5` now rejects duplicate keys ([\#1391](<https://github.com/j178/prek/pull/1391>))

### Contributors

- @j178

## 0.2.29

Released on 2026-01-16.

### Highlights

`files` / `exclude` now support globs (including glob lists), making config filters much easier to read and maintain than heavily-escaped regex.

Before (regex):

```yaml
files: "^(src/.*\\.rs$|crates/[^/]+/src/.*\\.rs$)"
```

After (glob list):

```yaml
files:
  glob:
    - src/**/*.rs
    - crates/**/src/**/*.rs
```

### Enhancements

- Add `check-json5` as builtin hooks ([\#1367](<https://github.com/j178/prek/pull/1367>))
- Add glob list support for file patterns (`files` and `exclude`) ([\#1197](<https://github.com/j178/prek/pull/1197>))

### Bug fixes

- Fix missing commit hash from version info ([\#1352](<https://github.com/j178/prek/pull/1352>))
- Remove git env vars from `uv pip install` subprocess ([\#1355](<https://github.com/j178/prek/pull/1355>))
- Set `TERM=dumb` under PTY to prevent capability-probe hangs ([\#1363](<https://github.com/j178/prek/pull/1363>))

### Documentation

- Add `home-assistant/core` to the users of prek ([\#1350](<https://github.com/j178/prek/pull/1350>))
- Document builtin hooks ([\#1370](<https://github.com/j178/prek/pull/1370>))
- Explain project configuration scope ([\#1373](<https://github.com/j178/prek/pull/1373>))

### Contributors

- @Goldziher
- @yihong0618
- @j178
- @shaanmajid
- @ulgens

## 0.2.28

Released on 2026-01-13.

### Enhancements

- Avoid running `git diff` for skipped hooks ([\#1335](<https://github.com/j178/prek/pull/1335>))
- More accurate command line length limit calculation ([\#1348](<https://github.com/j178/prek/pull/1348>))
- Raise platform command line length upper limit ([\#1347](<https://github.com/j178/prek/pull/1347>))
- Use `/bin/sh` in generated git hook scripts ([\#1333](<https://github.com/j178/prek/pull/1333>))

### Bug fixes

- Avoid rewriting if config is up-to-date ([\#1346](<https://github.com/j178/prek/pull/1346>))

### Documentation

- Add `ty` to the users of prek ([\#1342](<https://github.com/j178/prek/pull/1342>))
- Add `ruff` to the users of prek ([\#1334](<https://github.com/j178/prek/pull/1334>))
- Complete configuration document ([\#1338](<https://github.com/j178/prek/pull/1338>))
- Document UV environment variable inheritance in prek ([\#1339](<https://github.com/j178/prek/pull/1339>))

### Contributors

- @copilot-swe-agent
- @MatthewMckee4
- @yihong0618
- @j178

## 0.2.27

Released on 2026-01-07.

### Highlights

`python/cpython` is now [using](<https://github.com/j178/prek/pull/1308>) prek. That’s the highlight of this release!

### Enhancements

- Add hook-level `env` option to set environment variables for hooks (\#1279) ([\#1285](<https://github.com/j178/prek/pull/1285>))
- Support apple's `container` for docker language ([\#1306](<https://github.com/j178/prek/pull/1306>))
- Skip cookiecutter template directories like `{{cookiecutter.project_slug}}` during project discovery ([\#1316](<https://github.com/j178/prek/pull/1316>))
- Use global `CONCURRENCY` for repo clone ([\#1292](<https://github.com/j178/prek/pull/1292>))
- untar: disallow external symlinks ([\#1314](<https://github.com/j178/prek/pull/1314>))

### Bug fixes

- Exit with success if no hooks match the hook stage ([\#1317](<https://github.com/j178/prek/pull/1317>))
- Fix Go template string to detect rootless podman ([\#1302](<https://github.com/j178/prek/pull/1302>))
- Panic on overly long filenames instead of silently dropping files ([\#1287](<https://github.com/j178/prek/pull/1287>))

### Other changes

- Add `python/cpython` to users ([\#1308](<https://github.com/j178/prek/pull/1308>))
- Add `MoonshotAI/kimi-cli` to users ([\#1286](<https://github.com/j178/prek/pull/1286>))
- Drop powerpc64 wheels ([\#1319](<https://github.com/j178/prek/pull/1319>))

### Contributors

- @ulgens
- @loganaden
- @danielparks
- @branchv
- @j178
- @yihong0618
- @mocknen
- @copilot-swe-agent
- @ZhuoZhuoCrayon

## 0.2.25

Released on 2025-12-27.

### Performance

- Use `git cat-file -e` in check if a rev exists ([\#1277](<https://github.com/j178/prek/pull/1277>))

### Bug fixes

- Fix `priority` not applied for remote hooks ([\#1281](<https://github.com/j178/prek/pull/1281>))
- Report config file parsing error in `auto-update` ([\#1274](<https://github.com/j178/prek/pull/1274>))
- Unset `GIT_DIR` for auto-update ([\#1269](<https://github.com/j178/prek/pull/1269>))

### Contributors

- @j178
- @branchv

## 0.2.24

Released on 2025-12-23.

### Enhancements

- Build and publish docker image to `ghcr.io/j178/prek` ([\#1253](<https://github.com/j178/prek/pull/1253>))
- Support git urls for rust dependencies ([\#1256](<https://github.com/j178/prek/pull/1256>))

### Bug fixes

- Ensure running `uv pip install` inside the remote repo path ([\#1262](<https://github.com/j178/prek/pull/1262>))
- Fix `check-added-large-files` for traced files ([\#1260](<https://github.com/j178/prek/pull/1260>))
- Respect `GIT_DIR` set by git ([\#1258](<https://github.com/j178/prek/pull/1258>))

### Documentation

- Add docker integration docs ([\#1254](<https://github.com/j178/prek/pull/1254>))
- Clarify `priority` scope across repos ([\#1251](<https://github.com/j178/prek/pull/1251>))
- Improve documentation for configurations ([\#1247](<https://github.com/j178/prek/pull/1247>))
- Render changelog in document site ([\#1248](<https://github.com/j178/prek/pull/1248>))

### Contributors

- @j178
- @branchv

## 0.2.23

Released on 2025-12-20.

### Highlights

🚀 This release introduces priority-based parallel hook execution: prek can run multiple hooks in parallel when they share the same `priority`, which can be a huge speed-up for many configs. See configuration docs for [`priority`](<https://prek.j178.dev/configuration/#priority>).

### Enhancements

- Allow uv reading user-level or system-level configuration files ([\#1227](<https://github.com/j178/prek/pull/1227>))
- Implement `check-case-conflict` as builtin hook ([\#888](<https://github.com/j178/prek/pull/888>))
- Implement `priority` based parallel execution ([\#1232](<https://github.com/j178/prek/pull/1232>))

### Bug fixes

- Fix `check-executable-have-shebangs` "command line too long" error on Windows ([\#1236](<https://github.com/j178/prek/pull/1236>))

### Documentation

- Add FastAPI to the list of projects using prek ([\#1241](<https://github.com/j178/prek/pull/1241>))
- Document hook\_types flag and default\_install\_hook\_types behavior ([\#1225](<https://github.com/j178/prek/pull/1225>))
- Improve documentation for `priority` ([\#1245](<https://github.com/j178/prek/pull/1245>))
- Mention prek can be installed via`taiki-e/install-action@prek` ([\#1234](<https://github.com/j178/prek/pull/1234>))

### Contributors

- @j178
- @copilot-swe-agent
- @lmmx

## 0.2.22

Released on 2025-12-13.

### Highlights

In this release, prek adds support for the `--cooldown-days` option in the `prek auto-update` command. This option allows users to skip releases that are newer than a specified number of days. It is useful to mitigate open source supply chain risks by avoiding very recent releases that may not have been widely adopted or vetted yet. Big thanks to @lmmx for driving this feature!

### Enhancements

- Support`--cooldown-days` in `prek auto-update` ([\#1172](<https://github.com/j178/prek/pull/1172>))

  - Prefer tag creation timestamp in `--cooldown-days` ([\#1221](<https://github.com/j178/prek/pull/1221>))
- Use `cargo install` for packages in workspace ([\#1207](<https://github.com/j178/prek/pull/1207>))

### Bug fixes

- Set `CARGO_HOME` for `cargo metadata` ([\#1209](<https://github.com/j178/prek/pull/1209>))

### Contributors

- @j178
- @lmmx

## 0.2.21

Released on 2025-12-09.

### Bug fixes

- Fallback to use remote repo package root instead of erroring ([\#1203](<https://github.com/j178/prek/pull/1203>))
- Prepend toolchain bin directory to PATH when calling cargo ([\#1204](<https://github.com/j178/prek/pull/1204>))
- Use `cargo` from installed toolchain ([\#1202](<https://github.com/j178/prek/pull/1202>))

### Contributors

- @j178

## 0.2.20

Released on 2025-12-08.

### Highlights

In this release:

- Rust hooks are now fully supported with automatic toolchain management, including package discovery in virtual workspaces. Big thanks to @lmmx for driving this.
- Added a `prek cache size` subcommand so you can quickly see how much cache space prek is using. Thanks @MatthewMckee4!
- Nested workspaces are easier to reason about: set `orphan: true` on a project to isolate it from parents so its files are processed only once.

Want to show your project runs on prek? Add our README badge to your docs or repo homepage: [![prek](<https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/j178/prek/main/docs/assets/badge-v0.json>)](<https://github.com/j178/prek>)

### Enhancements

- Support Rust language ([\#989](<https://github.com/j178/prek/pull/989>))

  - Refactor Rust toolchain management ([\#1198](<https://github.com/j178/prek/pull/1198>))
  - Add support for finding packages in virtual workspaces ([\#1180](<https://github.com/j178/prek/pull/1180>))
- Add `prek cache size` command ([\#1183](<https://github.com/j178/prek/pull/1183>))
- Support orphan projects ([\#1129](<https://github.com/j178/prek/pull/1129>))
- Fallback to `manual` stage for hooks specified directly in command line ([\#1185](<https://github.com/j178/prek/pull/1185>))
- Make go module cache read-writable (thus deletable) ([\#1164](<https://github.com/j178/prek/pull/1164>))
- Provide more information when validating configs and manifests ([\#1182](<https://github.com/j178/prek/pull/1182>))
- Improve error message for invalid number of arguments to hook-impl ([\#1196](<https://github.com/j178/prek/pull/1196>))

### Bug fixes

- Disable git terminal prompts ([\#1193](<https://github.com/j178/prek/pull/1193>))
- Prevent `post-checkout` deadlock when cloning repos ([\#1192](<https://github.com/j178/prek/pull/1192>))
- Prevent color output when redirecting stdout to a file ([\#1159](<https://github.com/j178/prek/pull/1159>))

### Documentation

- Add MacPorts to installation methods ([\#1157](<https://github.com/j178/prek/pull/1157>))
- Add a FAQ page explaining `prek install --install--hooks` ([\#1162](<https://github.com/j178/prek/pull/1162>))

### Other changes

- Add `prek: enabled` repo badge ([\#1171](<https://github.com/j178/prek/pull/1171>))
- Add favicon for docs website ([\#1187](<https://github.com/j178/prek/pull/1187>))

### Contributors

- @MatthewMckee4
- @lmmx
- @j178
- @joshmarkovic
- @frazar
- @jmelahman
- @drainpixie

## 0.2.19

Released on 2025-11-26.

### Performance

- Simplify `fix_byte_order_marker` hook ([\#1136](<https://github.com/j178/prek/pull/1136>))
- Simplify `trailing-whitespace` hook to improve performance ([\#1135](<https://github.com/j178/prek/pull/1135>))

### Bug fixes

- Close stdin for hook subcommands ([\#1155](<https://github.com/j178/prek/pull/1155>))
- Fix parsing Python interpreter info containing non-UTF8 chars ([\#1141](<https://github.com/j178/prek/pull/1141>))

### Contributors

- @chilin0525
- @nblock
- @j178

## 0.2.18

Released on 2025-11-21.

### Highlights

In this release, prek adds a new special repo type `repo: builtin` that lets you use built‑in hooks. It basically gives you another way to use the existing built‑in fast path for pre‑commit‑hooks, but without needing to point to an external repo. Since prek doesn’t have to clone anything or set up a virtual environment, `repo: builtin` hooks work even in air‑gapped environments.

For more details, see: https://prek.j178.dev/built-in-hooks/

### Enhancements

- Add support `repo: builtin` ([\#1118](<https://github.com/j178/prek/pull/1118>))
- Enable virtual terminal processing on Windows ([\#1123](<https://github.com/j178/prek/pull/1123>))

### Bug fixes

- Do not recurse into submodules during workspace discovery ([\#1121](<https://github.com/j178/prek/pull/1121>))
- Do not dim the hook output ([\#1126](<https://github.com/j178/prek/pull/1126>))
- Further reduce max cli length for cmd.exe on Windows ([\#1131](<https://github.com/j178/prek/pull/1131>))
- Revert "Disallow hook-level `minimum_prek_version` (\#1101)" ([\#1120](<https://github.com/j178/prek/pull/1120>))

### Other changes

- docs: refer airflow as Apache Airflow ([\#1116](<https://github.com/j178/prek/pull/1116>))

### Contributors

- @j178
- @Lee-W

## 0.2.17

Released on 2025-11-18.

### Bug fixes

- Revert back to use `serde_yaml` again ([\#1112](<https://github.com/j178/prek/pull/1112>))

### Contributors

- @j178

## 0.2.16

Released on 2025-11-18.

### Bug fixes

- Disallow hook-level `minimum_prek_version` ([\#1101](<https://github.com/j178/prek/pull/1101>))
- Do not require a project in `prek init-template-dir` ([\#1109](<https://github.com/j178/prek/pull/1109>))
- Make sure `uv pip install` uses the Python from virtualenv ([\#1108](<https://github.com/j178/prek/pull/1108>))
- Restore using `serde_yaml` in `check-yaml` hook ([\#1106](<https://github.com/j178/prek/pull/1106>))

### Contributors

- @j178

## 0.2.15

Released on 2025-11-17.

### Highlights

prek is now available on crates.io! You can build prek from source via `cargo install prek` or `cargo binstall prek`, for more details see [Installation](<https://prek.j178.dev/installation/#build-from-source>).

### Enhancements

- Clean up hook environments when install fails ([\#1085](<https://github.com/j178/prek/pull/1085>))
- Prepare for publishing prek to crates.io ([\#1088](<https://github.com/j178/prek/pull/1088>))
- Replace `serde-yaml` with `serde_saphyr` ([\#1087](<https://github.com/j178/prek/pull/1087>))
- Warn unexpected keys in repo and hook level ([\#1096](<https://github.com/j178/prek/pull/1096>))

### Bug fixes

- Fix `prek init-template-dir` fails in non-git repo ([\#1093](<https://github.com/j178/prek/pull/1093>))

### Contributors

- @j178

## 0.2.14

Released on 2025-11-14.

### Enhancements

- Support `PREK_CONTAINER_RUNTIME=podman` to override container runtime ([\#1033](<https://github.com/j178/prek/pull/1033>))
- Support rootless container runtime ([\#1018](<https://github.com/j178/prek/issues/1018>))
- Support `language: unsupported` and `language: unsupported_script` introduced in pre-commit v4.4 ([\#1073](<https://github.com/j178/prek/pull/1073>))
- Tweak to regex used for mountinfo ([\#1037](<https://github.com/j178/prek/pull/1037>))

### Bug fixes

- Fix `--files` argument - files referencing other projects aren’t being filtered ([\#1064](<https://github.com/j178/prek/pull/1064>))
- Unset `objectFormat` in `git init` ([\#1048](<https://github.com/j178/prek/pull/1048>))

### Documentation

- Add scoop to installation ([\#1067](<https://github.com/j178/prek/pull/1067>))
- Document workspace file visibility constraints ([\#1071](<https://github.com/j178/prek/pull/1071>))
- Add `iceberg-python`, `msgspec` and `humanize` to "who is using prek" ([\#1039](<https://github.com/j178/prek/pull/1039>), [\#1042](<https://github.com/j178/prek/pull/1042>), [\#1063](<https://github.com/j178/prek/pull/1063>))

### Other changes

- Add a hint to install when running inside a sub-project ([\#1045](<https://github.com/j178/prek/pull/1045>))
- Add a hint to use `--refresh` when no configuration found ([\#1046](<https://github.com/j178/prek/pull/1046>))
- Run uv pip install from the current directory ([\#1069](<https://github.com/j178/prek/pull/1069>))

### Contributors

- @zzstoatzz
- @st1971
- @yihong0618
- @j178
- @copilot-swe-agent
- @idlsoft

## 0.2.13

Released on 2025-11-04.

### Enhancements

- Add Ruby support (no download support yet) ([\#993](<https://github.com/j178/prek/pull/993>))
- Implement `check-executables-have-shebangs` as builtin-hook ([\#924](<https://github.com/j178/prek/pull/924>))
- Improve container id detection ([\#1031](<https://github.com/j178/prek/pull/1031>))

### Performance

- Optimize hot paths: reduce allocations ([\#997](<https://github.com/j178/prek/pull/997>))
- Refactor `identify` using smallvec ([\#982](<https://github.com/j178/prek/pull/982>))

### Bug fixes

- Fix YAML with nested merge keys ([\#1020](<https://github.com/j178/prek/pull/1020>))
- Treat every file as executable on Windows to keep compatibility with pre-commit ([\#980](<https://github.com/j178/prek/pull/980>))

### Documentation

- Document that .gitignore is respected by default during workspace discovery ([\#983](<https://github.com/j178/prek/pull/983>))
- Update project stability status ([\#1005](<https://github.com/j178/prek/pull/1005>))
- Add FastMCP to "who is using prek" ([\#1034](<https://github.com/j178/prek/pull/1034>))
- Add attrs to "who is using prek" ([\#981](<https://github.com/j178/prek/pull/981>))

### Contributors

- @my1e5
- @j178
- @zzstoatzz
- @lmmx
- @feliblo
- @yihong0618
- @st1971
- @is-alnilam

## 0.2.12

Released on 2025-10-27.

### Enhancements

- Add a warning for unimplemented hooks ([\#976](<https://github.com/j178/prek/pull/976>))
- Allow using system trusted store by `PREK_NATIVE_TLS` ([\#959](<https://github.com/j178/prek/pull/959>))

### Bug fixes

- Do not check for `script` subprocess status ([\#964](<https://github.com/j178/prek/pull/964>))
- Fix compatibility with older luarocks ([\#967](<https://github.com/j178/prek/pull/967>))
- Fix local relative path in `try-repo` ([\#975](<https://github.com/j178/prek/pull/975>))

### Documentation

- Update language support status ([\#970](<https://github.com/j178/prek/pull/970>))

### Contributors

- @yihong0618
- @st1971
- @j178

## 0.2.11

Released on 2025-10-24.

### Enhancements

- Support `language: lua` hooks ([\#954](<https://github.com/j178/prek/pull/954>))
- Support `language_version: system` ([\#949](<https://github.com/j178/prek/pull/949>))
- Implement `no-commit-to-branch` as builtin hook ([\#930](<https://github.com/j178/prek/pull/930>))
- Improve styling for stashing error message ([\#953](<https://github.com/j178/prek/pull/953>))
- Support nix-shell style shebang ([\#929](<https://github.com/j178/prek/pull/929>))

### Documentation

- Add a page about "Quick start" ([\#934](<https://github.com/j178/prek/pull/934>))
- Add kreuzberg to "who is using prek" ([\#936](<https://github.com/j178/prek/pull/936>))
- Clarify minimum mise version required to use `mise use prek` ([\#931](<https://github.com/j178/prek/pull/931>))

### Contributors

- @fllesser
- @j178

## 0.2.10

Released on 2025-10-18.

### Enhancements

- Add `--fail-fast` CLI flag to stop after first hook failure ([\#908](<https://github.com/j178/prek/pull/908>))
- Add collision detection for hook env directories ([\#914](<https://github.com/j178/prek/pull/914>))
- Error out if not projects found ([\#913](<https://github.com/j178/prek/pull/913>))
- Implement `check-xml` as builtin hook ([\#894](<https://github.com/j178/prek/pull/894>))
- Implement `check-merge-conflict` as builtin hook ([\#885](<https://github.com/j178/prek/pull/885>))
- Use line-by-line reading in `check-merge-conflict` ([\#910](<https://github.com/j178/prek/pull/910>))

### Bug fixes

- Fix pygrep hook env health check ([\#921](<https://github.com/j178/prek/pull/921>))
- Group `pygrep` with `python` when installing pygrep hooks ([\#920](<https://github.com/j178/prek/pull/920>))
- Ignore `.` prefixed directory when searching managed Python for pygrep ([\#919](<https://github.com/j178/prek/pull/919>))

### Documentation

- Add contribution guide ([\#912](<https://github.com/j178/prek/pull/912>))

### Other changes

### Contributors

- @AdityasWorks
- @j178
- @kenwoodjw
- @lmmx

## 0.2.9

Released on 2025-10-16.

### Enhancements

- Lazily check hook env health ([\#897](<https://github.com/j178/prek/pull/897>))
- Implement `check-symlinks` as builtin hook ([\#895](<https://github.com/j178/prek/pull/895>))
- Implement `detect-private-key` as builtin hook ([\#893](<https://github.com/j178/prek/pull/893>))

### Bug fixes

- Download files to scratch directory to avoid cross-filesystem rename ([\#889](<https://github.com/j178/prek/pull/889>))
- Fix golang hook install local dependencies ([\#902](<https://github.com/j178/prek/pull/902>))
- Ignore the user-set `UV_MANAGED_PYTHON` ([\#900](<https://github.com/j178/prek/pull/900>))

### Other changes

- Add package metadata for cargo-binstall ([\#882](<https://github.com/j178/prek/pull/882>))

### Contributors

- @j178
- @lmmx

## 0.2.8

Released on 2025-10-14.

*This is a re-release of 0.2.6 that fixes an issue where publishing to npmjs.com failed.*

### Enhancements

- Publish prek to npmjs.com ([\#819](<https://github.com/j178/prek/pull/819>))
- Support YAML merge keys in `.pre-commit-config.yaml` ([\#871](<https://github.com/j178/prek/pull/871>))

### Bug fixes

- Use relative path with `--cd` in the generated hook script ([\#868](<https://github.com/j178/prek/pull/868>))
- Fix autoupdate `rev` rendering for "float-like" version numbers ([\#867](<https://github.com/j178/prek/pull/867>))

### Documentation

- Add Nix and Conda installation details ([\#874](<https://github.com/j178/prek/pull/874>))

### Contributors

- @mondeja
- @j178
- @bbannier
- @yihong0618
- @colindean

## 0.2.5

Released on 2025-10-10.

### Enhancements

- Implement `prek try-repo` ([\#797](<https://github.com/j178/prek/pull/797>))
- Add fallback mechanism for prek executable in git hooks ([\#850](<https://github.com/j178/prek/pull/850>))
- Ignore config error if the directory is skipped ([\#860](<https://github.com/j178/prek/pull/860>))

### Bug fixes

- Fix panic when parse config failed ([\#859](<https://github.com/j178/prek/pull/859>))

### Other changes

- Add a Dockerfile ([\#852](<https://github.com/j178/prek/pull/852>))

### Contributors

- @j178
- @luizvbo

## 0.2.4

Released on 2025-10-07.

### Enhancements

- Add support for `.prekignore` to ignore directories from project discovery ([\#826](<https://github.com/j178/prek/pull/826>))
- Make `prek auto-update --jobs` default to 0 (which uses max available parallelism) ([\#833](<https://github.com/j178/prek/pull/833>))
- Improve install message when installing for a subproject ([\#847](<https://github.com/j178/prek/pull/847>))

### Bug fixes

- Convert extension to lowercase before checking file tags ([\#839](<https://github.com/j178/prek/pull/839>))
- Support pass multiple files like `prek run --files a b c d` ([\#828](<https://github.com/j178/prek/pull/828>))

### Documentation

- Add requests-cache to "Who is using prek" ([\#824](<https://github.com/j178/prek/pull/824>))

### Contributors

- @SigureMo
- @j178

## 0.2.3

Released on 2025-09-29.

### Enhancements

- Add `--dry-run` to `prek auto-update` ([\#806](<https://github.com/j178/prek/pull/806>))
- Add a global `--log-file` flag to specify the log file path ([\#817](<https://github.com/j178/prek/pull/817>))
- Implement hook health check ([\#798](<https://github.com/j178/prek/pull/798>))
- Show error message in quiet mode ([\#807](<https://github.com/j178/prek/pull/807>))

### Bug fixes

- Write `fail` entry into output directly ([\#811](<https://github.com/j178/prek/pull/811>))

### Documentation

- Update docs about uv in prek ([\#810](<https://github.com/j178/prek/pull/810>))

### Other changes

- Add a security policy for reporting vulnerabilities ([\#804](<https://github.com/j178/prek/pull/804>))

### Contributors

- @mondeja
- @j178

## 0.2.2

Released on 2025-09-26.

### Enhancements

- Add `prek cache dir`, move `prek gc` and `prek clean` under `prek cache` ([\#795](<https://github.com/j178/prek/pull/795>))
- Add a hint when hooks failed in CI ([\#800](<https://github.com/j178/prek/pull/800>))
- Add support for specifying `PREK_UV_SOURCE` ([\#766](<https://github.com/j178/prek/pull/766>))
- Run docker container with `--init` ([\#791](<https://github.com/j178/prek/pull/791>))
- Support `--allow-multiple-documents` for `check-yaml` ([\#790](<https://github.com/j178/prek/pull/790>))

### Bug fixes

- Fix interpreter identification ([\#801](<https://github.com/j178/prek/pull/801>))

### Documentation

- Add PaperQA2 to "Who is using prek" ([\#793](<https://github.com/j178/prek/pull/793>))
- Clarify built-in hooks activation conditions and behavior ([\#781](<https://github.com/j178/prek/pull/781>))
- Deduplicate docs between README and MkDocs site ([\#792](<https://github.com/j178/prek/pull/792>))
- Mention `j178/prek-action` in docs ([\#753](<https://github.com/j178/prek/pull/753>))

### Other Changes

- Bump `pre-commit-hooks` in sample-config to v6.0.0 ([\#761](<https://github.com/j178/prek/pull/761>))
- Improve arg parsing for builtin hooks ([\#789](<https://github.com/j178/prek/pull/789>))

### Contributors

- @mondeja
- @akx
- @bxb100
- @j178
- @onerandomusername

## 0.2.1

### Enhancements

- auto-update: prefer tags that are most similar to the current version ([\#719](<https://github.com/j178/prek/pull/719>))

### Bug fixes

- Fix `git --no-pager diff` command syntax upon failures ([\#746](<https://github.com/j178/prek/pull/746>))
- Clean working tree of current workspace only ([\#747](<https://github.com/j178/prek/pull/747>))
- Use concurrent read and write in `git check-attr` ([\#731](<https://github.com/j178/prek/pull/731>))

### Documentation

- Fix typo in language-version to language\_version ([\#727](<https://github.com/j178/prek/pull/727>))
- Update benchmarks ([\#728](<https://github.com/j178/prek/pull/728>))

### Contributors

- @j178
- @matthiask
- @AdrianDC
- @onerandomusername

## 0.2.0

This is a huge milestone release that introduces **Workspace Mode** — first‑class monorepo support.

`prek` now allows you to manage multiple projects with their own `.pre-commit-config.yaml` within a single repository. It auto‑discovers nested projects, runs hooks in project scope, and provides flexible selectors to target specific projects and hooks. This makes `prek` a powerful tool for managing pre-commit hooks in complex repository structures.

For more details, see [Workspace Mode](<https://prek.j178.dev/monorepos/>). If you encounter any issues, please report them at [Issues](<https://github.com/j178/prek/issues>).

**Note**: If you ran `prek install` in a repo before, you gonna need to run `prek install` again to replace the old git hook scripts for the workspace mode to work.

Special thanks to @potiuk for all the help and feedback in designing and testing this feature!

For detailed changes between 0.1.6 and 0.2.0, see [0.2.0-alpha.2](<https://github.com/j178/prek/releases/v0.2.0-alpha.2>), [0.2.0-alpha.3](<https://github.com/j178/prek/releases/v0.2.0-alpha.3>), [0.2.0-alpha.4](<https://github.com/j178/prek/releases/v0.2.0-alpha.4>), and [0.2.0-alpha.5](<https://github.com/j178/prek/releases/v0.2.0-alpha.5>).

### Enhancements

- Fix parsing of tag describe for prerelease versions ([\#714](<https://github.com/j178/prek/pull/714>))
- Truncate log file each time ([\#717](<https://github.com/j178/prek/pull/717>))

### Performance

- Enable more aggressive optimizations for release ([\#724](<https://github.com/j178/prek/pull/724>))
- Speed up check\_toml ([\#713](<https://github.com/j178/prek/pull/713>))

### Bug fixes

- Fix hook-impl don't run hooks when specified allow missing config ([\#716](<https://github.com/j178/prek/pull/716>))
- fix: support py38 for pygrep ([\#723](<https://github.com/j178/prek/pull/723>))

### Other changes

- Fix installation on fish and with missing tags ([\#721](<https://github.com/j178/prek/pull/721>))

### Contributors

- @onerandomusername
- @kushudai
- @j178

## 0.2.0a5

### Enhancements

- Add built in byte-order-marker fixer ([\#700](<https://github.com/j178/prek/pull/700>))
- Use bigger buffer for fixing trailing whitespace ([\#705](<https://github.com/j178/prek/pull/705>))

### Bug fixes

- Fix `trailing-whitespace` & `mixed-line-ending` write file path ([\#708](<https://github.com/j178/prek/pull/708>))
- Fix file path handling for meta hooks in workspace mode ([\#699](<https://github.com/j178/prek/pull/699>))

### Documentation

- Add docs about configuration ([\#703](<https://github.com/j178/prek/pull/703>))
- Add docs about debugging ([\#702](<https://github.com/j178/prek/pull/702>))
- Generate cli reference ([\#707](<https://github.com/j178/prek/pull/707>))

### Contributors

- @kushudai
- @j178

## 0.2.0a4

### Enhancements

- Bring back `.pre-commit-config.yml` support ([\#676](<https://github.com/j178/prek/pull/676>))
- Ignore config file from hidden directory ([\#677](<https://github.com/j178/prek/pull/677>))
- Support selectors in `prek install/install-hooks/hook-impl` ([\#683](<https://github.com/j178/prek/pull/683>))

### Bug fixes

- Do not set GOROOT for system install Go when running go hooks ([\#694](<https://github.com/j178/prek/pull/694>))
- Fix `check_toml` and `check_yaml` in workspace mode ([\#688](<https://github.com/j178/prek/pull/688>))

### Documentation

- Add docs about TODOs ([\#679](<https://github.com/j178/prek/pull/679>))
- Add docs about builtin hooks ([\#678](<https://github.com/j178/prek/pull/678>))

### Other changes

- docs(manifest): Correctly specify metadata for all packages ([\#687](<https://github.com/j178/prek/pull/687>))
- refactor(cli): Clean up usage of clap ([\#689](<https://github.com/j178/prek/pull/689>))

### Contributors

- @j178
- @epage
- @aravindan888

## 0.2.0a3

### Enhancements

- Add a warning to `hook-impl` when the script needs reinstall ([\#647](<https://github.com/j178/prek/pull/647>))

### Documentation

- Add a notice to rerun `prek install` when upgrading to 0.2.0 ([\#646](<https://github.com/j178/prek/pull/646>))

### Contributors

- @j178

## 0.2.0-alpha.2

*This is a re-release of [0.2.0-alpha.1](<https://github.com/j178/prek/releases/tag/v0.2.0-alpha.1>), fixed an issue that prereleases are not published to PyPI.*

This is a huge milestone release that introduces **Workspace Mode** — first‑class monorepo support.

`prek` now allows you to manage multiple projects with their own `.pre-commit-config.yaml` within a single repository. It auto‑discovers nested projects, runs hooks in project scope, and provides flexible selectors to target specific projects and hooks. This makes `prek` a powerful tool for managing pre-commit hooks in complex repository structures.

**Note**: If you ran `prek install` in a repo before, you gonna need to run `prek install` again to replace the old git hook scripts for the workspace mode to work.

For more details, see [Workspace Mode](<https://prek.j178.dev/monorepos/>). If you encounter any issues, please report them at [Issues](<https://github.com/j178/prek/issues>).

Special thanks to @potiuk for all the help and feedback in designing and testing this feature!

### Enhancements

- Support multiple `.pre-commit-config.yaml` in a workspace (monorepo mode) ([\#583](<https://github.com/j178/prek/pull/583>))
- Implement project and hook selector ([\#623](<https://github.com/j178/prek/pull/623>))
- Add `prek run --cd <dir>` to change directory before running ([\#581](<https://github.com/j178/prek/pull/581>))
- Support `prek list` in workspace mode ([\#586](<https://github.com/j178/prek/pull/586>))
- Support `prek install|install-hooks|hook-impl|init-template-dir` in workspace mode ([\#595](<https://github.com/j178/prek/pull/595>))
- Implement `auto-update` in workspace mode ([\#605](<https://github.com/j178/prek/pull/605>))
- Implement selector completion in workspace mode ([\#639](<https://github.com/j178/prek/pull/639>))
- Simplify `auto-update` implementation ([\#608](<https://github.com/j178/prek/pull/608>))
- Add a `--dry-run` flag to `prek run` ([\#622](<https://github.com/j178/prek/pull/622>))
- Cache workspace discovery result ([\#636](<https://github.com/j178/prek/pull/636>))
- Fix local script hook entry path in workspace mode ([\#603](<https://github.com/j178/prek/pull/603>))
- Fix `hook-impl` allow missing config ([\#600](<https://github.com/j178/prek/pull/600>))
- Fix docker mount in workspace mode ([\#638](<https://github.com/j178/prek/pull/638>))
- Show project line when project is not root ([\#637](<https://github.com/j178/prek/pull/637>))

### Documentation

- Publish docs to `https://prek.j178.dev` ([\#627](<https://github.com/j178/prek/pull/627>))
- Improve workspace docs about skips rule ([\#615](<https://github.com/j178/prek/pull/615>))
- Add an full example and update docs ([\#582](<https://github.com/j178/prek/pull/582>))

### Other changes

- Docs: `.pre-commit-config.yml` support has been removed ([\#630](<https://github.com/j178/prek/pull/630>))
- Enable publishing prereleases ([\#641](<https://github.com/j178/prek/pull/641>))

### Contributors

- [@luizvbo](<https://github.com/luizvbo>)
- [@j178](<https://github.com/j178>)
- [@hugovk](<https://github.com/hugovk>)

## 0.1.6

### Enhancements

- Improve hook install concurrency ([\#611](<https://github.com/j178/prek/pull/611>))
- Parse JSON from slice ([\#604](<https://github.com/j178/prek/pull/604>))

### Bug fixes

- Reuse hook env only for exactly same dependencies ([\#609](<https://github.com/j178/prek/pull/609>))
- Workaround checkout file failure on Windows ([\#616](<https://github.com/j178/prek/pull/616>))

## 0.1.5

### Enhancements

- Implement `pre-push` hook type ([\#598](<https://github.com/j178/prek/pull/598>))
- Implement `pre-commit-hooks:check_yaml` as builtin hook ([\#557](<https://github.com/j178/prek/pull/557>))
- Implement `pre-commit-hooks:check-toml` as builtin hook ([\#564](<https://github.com/j178/prek/pull/564>))
- Add validation for file type tags ([\#565](<https://github.com/j178/prek/pull/565>))
- Ignore NotFound error in extracting metadata log ([\#597](<https://github.com/j178/prek/pull/597>))

### Documentation

- Update project status ([\#578](<https://github.com/j178/prek/pull/578>))

### Other changes

- Bump tracing-subscriber to 0.3.20 ([\#567](<https://github.com/j178/prek/pull/567>))
- Remove color from trace log ([\#580](<https://github.com/j178/prek/pull/580>))

## 0.1.4

### Enhancements

- Improve docker image labels ([\#551](<https://github.com/j178/prek/pull/551>))

### Performance

- Avoid unnecessary allocation in `run_by_batch` ([\#549](<https://github.com/j178/prek/pull/549>))
- Cache current docker container mounts ([\#552](<https://github.com/j178/prek/pull/552>))

### Bug fixes

- Fix `trailing-whitespace` cannot handle file contains invalid utf-8 data ([\#544](<https://github.com/j178/prek/pull/544>))
- Fix trailing-whitespace eol trimming ([\#546](<https://github.com/j178/prek/pull/546>))
- Fix trailing-whitespace markdown eol trimming ([\#547](<https://github.com/j178/prek/pull/547>))

### Documentation

- Add authlib to `Who are using prek` ([\#550](<https://github.com/j178/prek/pull/550>))

## 0.1.3

### Enhancements

- Support PEP 723 scripts for Python hooks ([\#529](<https://github.com/j178/prek/pull/529>))

### Bug fixes

- Fix Python hook stderr are not captured ([\#530](<https://github.com/j178/prek/pull/530>))

### Other changes

- Add an error context when reading manifest failed ([\#527](<https://github.com/j178/prek/pull/527>))
- Add a renovate rule to bump bundled uv version ([\#528](<https://github.com/j178/prek/pull/528>))
- Disable semantic commits for renovate PRs ([\#538](<https://github.com/j178/prek/pull/538>))

## 0.1.2

### Enhancements

- Add check for missing hooks in new revision ([\#521](<https://github.com/j178/prek/pull/521>))

### Bug fixes

- Fix `language: script` entry join issue ([\#525](<https://github.com/j178/prek/pull/525>))

### Other changes

- Add OpenLineage to prek users ([\#523](<https://github.com/j178/prek/pull/523>))

## 0.1.1

### Breaking changes

- Drop support `.yml` config file ([\#493](<https://github.com/j178/prek/pull/493>))

### Enhancements

- Add moving rev warning ([\#488](<https://github.com/j178/prek/pull/488>))
- Implement `prek auto-update` ([\#511](<https://github.com/j178/prek/pull/511>))
- Support local path as a `repo` url ([\#513](<https://github.com/j178/prek/pull/513>))

### Bug fixes

- Fix recursion limit when checking deeply nested json ([\#507](<https://github.com/j178/prek/pull/507>))
- Fix rename tempfile across device ([\#508](<https://github.com/j178/prek/pull/508>))
- Fix build on s390x ([\#518](<https://github.com/j178/prek/pull/518>))

### Other changes

- docs: install prek with mise ([\#510](<https://github.com/j178/prek/pull/510>))

## 0.0.29

### Enhancements

- Build wheels for more platforms ([\#489](<https://github.com/j178/prek/pull/489>))

### Bug fixes

- Fix `git commit -a` does not pick up staged files correctly ([\#487](<https://github.com/j178/prek/pull/487>))

## 0.0.28

### Bug fixes

- Fix `inde.lock file exists` error when running `git commit -p` or `git commit -a` ([\#482](<https://github.com/j178/prek/pull/482>))
- Various fixes to `init-templdate-dir` and directory related bug ([\#484](<https://github.com/j178/prek/pull/484>))

## 0.0.27

### Enhancements

- Clone repo temporarily into scratch directory ([\#478](<https://github.com/j178/prek/pull/478>))
- Don’t show the progress bar if there’s no need for cloning or installing hooks ([\#477](<https://github.com/j178/prek/pull/477>))
- Support `language_version: lts` for node ([\#473](<https://github.com/j178/prek/pull/473>))

### Bug fixes

- Adjust `sample-config` file path before writing ([\#474](<https://github.com/j178/prek/pull/474>))
- Resolve script shebang before running ([\#475](<https://github.com/j178/prek/pull/475>))

## 0.0.26

### Enhancements

- Disable `prek self update` for package managers ([\#468](<https://github.com/j178/prek/pull/468>))
- Download uv from github releases directly ([\#464](<https://github.com/j178/prek/pull/464>))
- Find `uv` alongside the `prek` binary ([\#466](<https://github.com/j178/prek/pull/466>))
- Run hooks with pty if color enabled ([\#471](<https://github.com/j178/prek/pull/471>))
- Warn unexpected keys in config ([\#463](<https://github.com/j178/prek/pull/463>))

### Bug fixes

- Canonicalize prek executable path ([\#467](<https://github.com/j178/prek/pull/467>))

### Documentation

- Add "Who are using prek" to README ([\#458](<https://github.com/j178/prek/pull/458>))

## 0.0.25

### Enhancements

- Add check for `minimum_prek_version` ([\#437](<https://github.com/j178/prefligit/pull/437>))
- Make `--to-ref` default to HEAD if `--from-ref` is specified ([\#426](<https://github.com/j178/prefligit/pull/426>))
- Support downloading uv from pypi and mirrors ([\#449](<https://github.com/j178/prefligit/pull/449>))
- Write trace log to `$PREK_HOME/prek.log` ([\#447](<https://github.com/j178/prefligit/pull/447>))
- Implement `mixed_line_ending` as builtin hook ([\#444](<https://github.com/j178/prefligit/pull/444>))
- Support `--output-format=json` in `prek list` ([\#446](<https://github.com/j178/prefligit/pull/446>))
- Add context message to install error ([\#455](<https://github.com/j178/prefligit/pull/455>))
- Add warning for non-existent hook id ([\#450](<https://github.com/j178/prefligit/pull/450>))

### Performance

- Refactor `fix_trailing_whitespace` ([\#411](<https://github.com/j178/prefligit/pull/411>))

### Bug fixes

- Calculate more accurate max cli length ([\#442](<https://github.com/j178/prefligit/pull/442>))
- Fix uv install on Windows ([\#453](<https://github.com/j178/prefligit/pull/453>))
- Static link `liblzma` ([\#445](<https://github.com/j178/prefligit/pull/445>))

## 0.0.24

### Enhancements

- Add dynamic completion of hook ids ([\#380](<https://github.com/j178/prek/pull/380>))
- Implement `prek list` to list available hooks ([\#424](<https://github.com/j178/prek/pull/424>))
- Implement `pygrep` language support ([\#383](<https://github.com/j178/prek/pull/383>))
- Support `prek run` multiple hooks ([\#423](<https://github.com/j178/prek/pull/423>))
- Implement `check_json` as builtin hook ([\#416](<https://github.com/j178/prek/pull/416>))

### Performance

- Avoid reading whole file into memory in `fix_end_of_file` and make it consistent with `pre-commit-hooks` ([\#399](<https://github.com/j178/prek/pull/399>))

### Bug fixes

- Do not set `GOROOT` and `GOPATH` for system found go ([\#415](<https://github.com/j178/prek/pull/415>))

### Documentation

- Use `brew install j178/tap/prek` for now ([\#420](<https://github.com/j178/prek/pull/420>))
- chore: logo rebranded, Update README.md ([\#408](<https://github.com/j178/prek/pull/408>))

## 0.0.23

### Breaking changes

In this release, we've renamed the project to `prek` from `prefligit`. It's shorter so easier to type, and it avoids typosquatting with `preflight`.

This means that the command-line name is now `prek`, and the PyPI package is now listed as [`prek`](<https://pypi.org/project/prek/>). And the Homebrew will be updated to `prek` as well.

And previously, the cache directory was `~/.cache/prefligit`, now it is `~/.cache/prek`. You'd have to delete the old cache directory manually, or run `prefligit clean` to clean it up.

Then uninstall the old `prefligit` and install the new `prek` from scratch.

### Enhancements

- Relax uv version check range ([\#396](<https://github.com/j178/prefligit/pull/396>))

### Bug fixes

- Fix `script` command path ([\#398](<https://github.com/j178/prefligit/pull/398>))
- Fix meta hook `check_useless_excludes` ([\#401](<https://github.com/j178/prefligit/pull/401>))

### Other changes

- Rename to `prek` from `prefligit` ([\#402](<https://github.com/j178/prefligit/pull/402>))

## 0.0.22

### Enhancements

- Add value hint to `prefligit run` flags ([\#373](<https://github.com/j178/prefligit/pull/373>))
- Check minimum supported version for uv found from system ([\#352](<https://github.com/j178/prefligit/pull/352>))

### Bug fixes

- Fix `check_added_large_files` parameter name ([\#389](<https://github.com/j178/prefligit/pull/389>))
- Fix `npm install` on Windows ([\#374](<https://github.com/j178/prefligit/pull/374>))
- Fix docker mount options ([\#377](<https://github.com/j178/prefligit/pull/377>))
- Fix identify tags for `Pipfile.lock` ([\#391](<https://github.com/j178/prefligit/pull/391>))
- Fix identifying symlinks ([\#378](<https://github.com/j178/prefligit/pull/378>))
- Set `GOROOT` when installing golang hook ([\#381](<https://github.com/j178/prefligit/pull/381>))

### Other changes

- Add devcontainer config ([\#379](<https://github.com/j178/prefligit/pull/379>))
- Bump rust toolchain to 1.89 ([\#386](<https://github.com/j178/prefligit/pull/386>))

## 0.0.21

### Enhancements

- Add `--directory` to `prefligit run` ([\#358](<https://github.com/j178/prefligit/pull/358>))
- Implement `tags_from_interpreter` ([\#362](<https://github.com/j178/prefligit/pull/362>))
- Set GOBIN to `<hook-env>/bin`, set GOPATH to `$PREGLIGIT_HOME/cache/go` ([\#369](<https://github.com/j178/prefligit/pull/369>))

### Performance

- Make Partitions iterator produce slice instead of Vec ([\#361](<https://github.com/j178/prefligit/pull/361>))
- Use `rustc_hash` ([\#359](<https://github.com/j178/prefligit/pull/359>))

### Bug fixes

- Add `node` to PATH when running `npm` ([\#371](<https://github.com/j178/prefligit/pull/371>))
- Fix bug that default hook stage should be pre-commit ([\#367](<https://github.com/j178/prefligit/pull/367>))
- Fix cache dir permission before clean ([\#368](<https://github.com/j178/prefligit/pull/368>))

### Other changes

- Move `Project` into `workspace` module ([\#364](<https://github.com/j178/prefligit/pull/364>))

## 0.0.20

### Enhancements

- Support golang hooks and golang toolchain management ([\#355](<https://github.com/j178/prefligit/pull/355>))
- Add `--last-commit` flag to `prefligit run` ([\#351](<https://github.com/j178/prefligit/pull/351>))

### Bug fixes

- Fix bug that directories are ignored ([\#350](<https://github.com/j178/prefligit/pull/350>))
- Use `git ls-remote` to fetch go releases ([\#356](<https://github.com/j178/prefligit/pull/356>))

### Documentation

- Add migration section to README ([\#354](<https://github.com/j178/prefligit/pull/354>))

## 0.0.19

### Enhancements

- Improve node support ([\#346](<https://github.com/j178/prefligit/pull/346>))
- Manage uv cache dir ([\#345](<https://github.com/j178/prefligit/pull/345>))

### Bug fixes

- Add `--install-links` to `npm install` ([\#347](<https://github.com/j178/prefligit/pull/347>))
- Fix large file check to use staged\_get instead of intent\_add ([\#332](<https://github.com/j178/prefligit/pull/332>))

## 0.0.18

### Enhancements

- Impl `FromStr` for language request ([\#338](<https://github.com/j178/prefligit/pull/338>))

### Performance

- Use DFS to find connected components in hook dependencies ([\#341](<https://github.com/j178/prefligit/pull/341>))
- Use more `Arc<T>` over `Box<T>` ([\#333](<https://github.com/j178/prefligit/pull/333>))

### Bug fixes

- Fix node path match, add tests ([\#339](<https://github.com/j178/prefligit/pull/339>))
- Skipped hook name should be taken into account for columns ([\#335](<https://github.com/j178/prefligit/pull/335>))

### Documentation

- Add benchmarks ([\#342](<https://github.com/j178/prefligit/pull/342>))
- Update docs ([\#337](<https://github.com/j178/prefligit/pull/337>))

## 0.0.17

### Enhancements

- Add `sample-config --file` to write sample config to file ([\#313](<https://github.com/j178/prefligit/pull/313>))
- Cache computed `dependencies` on hook ([\#319](<https://github.com/j178/prefligit/pull/319>))
- Cache the found path to uv ([\#323](<https://github.com/j178/prefligit/pull/323>))
- Improve `sample-config` writing file ([\#314](<https://github.com/j178/prefligit/pull/314>))
- Reimplement find matching env logic ([\#327](<https://github.com/j178/prefligit/pull/327>))

### Bug fixes

- Fix issue that `entry` of `pygrep` is not shell commands ([\#316](<https://github.com/j178/prefligit/pull/316>))
- Support `python311` as a valid language version ([\#321](<https://github.com/j178/prefligit/pull/321>))

### Other changes

- Bump cargo-dist to 0.29.0 ([\#322](<https://github.com/j178/prefligit/pull/322>))
- Update DIFF.md ([\#318](<https://github.com/j178/prefligit/pull/318>))

## 0.0.16

### Enhancements

- Improve error message for hook ([\#308](<https://github.com/j178/prefligit/pull/308>))
- Improve error message for hook installation and run ([\#310](<https://github.com/j178/prefligit/pull/310>))
- Improve hook invalid error message ([\#307](<https://github.com/j178/prefligit/pull/307>))
- Parse `entry` when constructing hook ([\#306](<https://github.com/j178/prefligit/pull/306>))
- Rename `autoupdate` to `auto-update`, `init-templatedir` to `init-template-dir` ([\#302](<https://github.com/j178/prefligit/pull/302>))

### Bug fixes

- Fix `end-of-file-fixer` replaces `\r\n` with `\n` ([\#311](<https://github.com/j178/prefligit/pull/311>))

## 0.0.15

In this release, `language: node` hooks are fully supported now (finally)!. Give it a try and let us know if you run into any issues!

### Enhancements

- Support `nodejs` language hook ([\#298](<https://github.com/j178/prefligit/pull/298>))
- Show unimplemented message earlier ([\#296](<https://github.com/j178/prefligit/pull/296>))
- Simplify npm installing dependencies ([\#299](<https://github.com/j178/prefligit/pull/299>))

### Documentation

- Update readme ([\#300](<https://github.com/j178/prefligit/pull/300>))

## 0.0.14

### Enhancements

- Show unimplemented status instead of panic ([\#290](<https://github.com/j178/prefligit/pull/290>))
- Try default uv managed python first, fallback to download ([\#291](<https://github.com/j178/prefligit/pull/291>))

### Other changes

- Update Rust crate fancy-regex to 0.16.0 ([\#286](<https://github.com/j178/prefligit/pull/286>))
- Update Rust crate indicatif to 0.18.0 ([\#287](<https://github.com/j178/prefligit/pull/287>))
- Update Rust crate pprof to 0.15.0 ([\#288](<https://github.com/j178/prefligit/pull/288>))
- Update Rust crate serde\_json to v1.0.142 ([\#285](<https://github.com/j178/prefligit/pull/285>))
- Update astral-sh/setup-uv action to v6 ([\#289](<https://github.com/j178/prefligit/pull/289>))

## 0.0.13

### Enhancements

- Add `PREFLIGIT_NO_FAST_PATH` to disable Rust fast path ([\#272](<https://github.com/j178/prefligit/pull/272>))
- Improve subprocess error message ([\#276](<https://github.com/j178/prefligit/pull/276>))
- Remove `LanguagePreference` and improve language check ([\#277](<https://github.com/j178/prefligit/pull/277>))
- Support downloading requested Python version automatically ([\#281](<https://github.com/j178/prefligit/pull/281>))
- Implement language specific version parsing ([\#273](<https://github.com/j178/prefligit/pull/273>))

### Bug fixes

- Fix python version matching ([\#275](<https://github.com/j178/prefligit/pull/275>))
- Show progress bar in verbose mode ([\#278](<https://github.com/j178/prefligit/pull/278>))

## 0.0.12

### Bug fixes

- Ignore `config not staged` error for config outside the repo ([\#270](<https://github.com/j178/prefligit/pull/270>))

### Other changes

- Add test fixture files ([\#266](<https://github.com/j178/prefligit/pull/266>))
- Use `sync_all` over `flush` ([\#269](<https://github.com/j178/prefligit/pull/269>))

## 0.0.11

### Enhancements

- Support reading `.pre-commit-config.yml` as well ([\#213](<https://github.com/j178/prefligit/pull/213>))
- Refactor language version resolution and hook install dir ([\#221](<https://github.com/j178/prefligit/pull/221>))
- Implement `prefligit install-hooks` command ([\#258](<https://github.com/j178/prefligit/pull/258>))
- Implement `pre-commit-hooks:end-of-file-fixer` hook ([\#255](<https://github.com/j178/prefligit/pull/255>))
- Implement `pre-commit-hooks:check_added_large_files` hook ([\#219](<https://github.com/j178/prefligit/pull/219>))
- Implement `script` language hooks ([\#252](<https://github.com/j178/prefligit/pull/252>))
- Implement node.js installer ([\#152](<https://github.com/j178/prefligit/pull/152>))
- Use `-v` to show only verbose message, `-vv` show debug log, `-vvv` show trace log ([\#211](<https://github.com/j178/prefligit/pull/211>))
- Write `.prefligit-repo.json` inside cloned repo ([\#225](<https://github.com/j178/prefligit/pull/225>))
- Add language name to 'not yet implemented' messages ([\#251](<https://github.com/j178/prefligit/pull/251>))

### Bug fixes

- Do not install if no additional dependencies for local python hook ([\#195](<https://github.com/j178/prefligit/pull/195>))
- Ensure flushing log file ([\#261](<https://github.com/j178/prefligit/pull/261>))
- Fix zip deflate ([\#194](<https://github.com/j178/prefligit/pull/194>))

### Other changes

- Bump to Rust 1.88 and `cargo update` ([\#254](<https://github.com/j178/prefligit/pull/254>))
- Upgrade to Rust 2024 edition ([\#196](<https://github.com/j178/prefligit/pull/196>))
- Bump uv version ([\#260](<https://github.com/j178/prefligit/pull/260>))
- Simplify archive extraction implementation ([\#193](<https://github.com/j178/prefligit/pull/193>))
- Use `astral-sh/rs-async-zip` ([\#259](<https://github.com/j178/prefligit/pull/259>))
- Use `ubuntu-latest` for release action ([\#216](<https://github.com/j178/prefligit/pull/216>))
- Use async closure ([\#200](<https://github.com/j178/prefligit/pull/200>))

## 0.0.10

### Breaking changes

**Warning**: This release changed the store layout, it's recommended to delete the old store and install from scratch.

To delete the old store, run:

```sh
rm -rf ~/.cache/prefligit
```

### Enhancements

- Restructure store folders layout ([\#181](<https://github.com/j178/prefligit/pull/181>))
- Fallback some env vars to to pre-commit ([\#175](<https://github.com/j178/prefligit/pull/175>))
- Save patches to `$PREFLIGIT_HOME/patches` ([\#182](<https://github.com/j178/prefligit/pull/182>))

### Bug fixes

- Fix removing git env vars ([\#176](<https://github.com/j178/prefligit/pull/176>))
- Fix typo in Cargo.toml ([\#160](<https://github.com/j178/prefligit/pull/160>))

### Other changes

- Do not publish to crates.io ([\#191](<https://github.com/j178/prefligit/pull/191>))
- Bump cargo-dist to v0.28.0 ([\#170](<https://github.com/j178/prefligit/pull/170>))
- Bump uv version to 0.6.0 ([\#184](<https://github.com/j178/prefligit/pull/184>))
- Configure Renovate ([\#168](<https://github.com/j178/prefligit/pull/168>))
- Format sample config output ([\#172](<https://github.com/j178/prefligit/pull/172>))
- Make env vars a shareable crate ([\#171](<https://github.com/j178/prefligit/pull/171>))
- Reduce String alloc ([\#166](<https://github.com/j178/prefligit/pull/166>))
- Skip common git flags in command trace log ([\#162](<https://github.com/j178/prefligit/pull/162>))
- Update Rust crate clap to v4.5.29 ([\#173](<https://github.com/j178/prefligit/pull/173>))
- Update Rust crate which to v7.0.2 ([\#163](<https://github.com/j178/prefligit/pull/163>))
- Update astral-sh/setup-uv action to v5 ([\#164](<https://github.com/j178/prefligit/pull/164>))
- Upgrade Rust to 1.84 and upgrade dependencies ([\#161](<https://github.com/j178/prefligit/pull/161>))

## 0.0.9

Due to a mistake in the release process, this release is skipped.

## 0.0.8

### Enhancements

- Move home dir to `~/.cache/prefligit` ([\#154](<https://github.com/j178/prefligit/pull/154>))
- Implement trailing-whitespace in Rust ([\#137](<https://github.com/j178/prefligit/pull/137>))
- Limit hook install concurrency ([\#145](<https://github.com/j178/prefligit/pull/145>))
- Simplify language default version implementation ([\#150](<https://github.com/j178/prefligit/pull/150>))
- Support install uv from pypi ([\#149](<https://github.com/j178/prefligit/pull/149>))
- Add executing command to error message ([\#141](<https://github.com/j178/prefligit/pull/141>))

### Bug fixes

- Use hook `args` in fast path ([\#139](<https://github.com/j178/prefligit/pull/139>))

### Other changes

- Remove hook install\_key ([\#153](<https://github.com/j178/prefligit/pull/153>))
- Remove pyvenv.cfg patch ([\#156](<https://github.com/j178/prefligit/pull/156>))
- Try to use D drive on Windows CI ([\#157](<https://github.com/j178/prefligit/pull/157>))
- Tweak trailing-whitespace-fixer ([\#140](<https://github.com/j178/prefligit/pull/140>))
- Upgrade dist to v0.27.0 ([\#158](<https://github.com/j178/prefligit/pull/158>))
- Uv install python into tools path ([\#151](<https://github.com/j178/prefligit/pull/151>))

## 0.0.7

### Enhancements

- Add progress bar for hook init and install ([\#122](<https://github.com/j178/prefligit/pull/122>))
- Add color to command help ([\#131](<https://github.com/j178/prefligit/pull/131>))
- Add commit info to version display ([\#130](<https://github.com/j178/prefligit/pull/130>))
- Support meta hooks reading ([\#134](<https://github.com/j178/prefligit/pull/134>))
- Implement meta hooks ([\#135](<https://github.com/j178/prefligit/pull/135>))

### Bug fixes

- Fix same repo clone multiple times ([\#125](<https://github.com/j178/prefligit/pull/125>))
- Fix logging level after renaming ([\#119](<https://github.com/j178/prefligit/pull/119>))
- Fix version tag distance ([\#132](<https://github.com/j178/prefligit/pull/132>))

### Other changes

- Disable uv cache on Windows ([\#127](<https://github.com/j178/prefligit/pull/127>))
- Impl Eq and Hash for ConfigRemoteRepo ([\#126](<https://github.com/j178/prefligit/pull/126>))
- Make `pass_env_vars` runs on Windows ([\#133](<https://github.com/j178/prefligit/pull/133>))
- Run cargo update ([\#129](<https://github.com/j178/prefligit/pull/129>))
- Update Readme ([\#128](<https://github.com/j178/prefligit/pull/128>))

## 0.0.6

### Breaking changes

In this release, we’ve renamed the project to `prefligit` (a deliberate misspelling of preflight) to prevent confusion with the existing pre-commit tool. For further information, refer to issue \#73.

- The command-line name is now `prefligit`. We suggest uninstalling any previous version of `pre-commit-rs` and installing `prefligit` from scratch.
- The PyPI package is now listed as [`prefligit`](<https://pypi.org/project/prefligit/>).
- The Cargo package is also now [`prefligit`](<https://crates.io/crates/prefligit>).
- The Homebrew formula has been updated to `prefligit`.

### Enhancements

- Support `docker_image` language ([\#113](<https://github.com/j178/pre-commit-rs/pull/113>))
- Support `init-templatedir` subcommand ([\#101](<https://github.com/j178/pre-commit-rs/pull/101>))
- Implement get filenames from merge conflicts ([\#103](<https://github.com/j178/pre-commit-rs/pull/103>))

### Bug fixes

- Fix `prefligit install --hook-type` name ([\#102](<https://github.com/j178/pre-commit-rs/pull/102>))

### Other changes

- Apply color option to log ([\#100](<https://github.com/j178/pre-commit-rs/pull/100>))
- Improve tests ([\#106](<https://github.com/j178/pre-commit-rs/pull/106>))
- Remove intermedia Language enum ([\#107](<https://github.com/j178/pre-commit-rs/pull/107>))
- Run `cargo clippy` in the dev drive workspace ([\#115](<https://github.com/j178/pre-commit-rs/pull/115>))

## 0.0.5

### Enhancements

v0.0.4 release process was broken, so this release is a actually a re-release of v0.0.4.

- Improve subprocess trace and error output ([\#92](<https://github.com/j178/pre-commit-rs/pull/92>))
- Stash working tree before running hooks ([\#96](<https://github.com/j178/pre-commit-rs/pull/96>))
- Add color to command trace ([\#94](<https://github.com/j178/pre-commit-rs/pull/94>))
- Improve hook output display ([\#79](<https://github.com/j178/pre-commit-rs/pull/79>))
- Improve uv installation ([\#78](<https://github.com/j178/pre-commit-rs/pull/78>))
- Support docker language ([\#67](<https://github.com/j178/pre-commit-rs/pull/67>))

## 0.0.4

### Enhancements

- Improve subprocess trace and error output ([\#92](<https://github.com/j178/pre-commit-rs/pull/92>))
- Stash working tree before running hooks ([\#96](<https://github.com/j178/pre-commit-rs/pull/96>))
- Add color to command trace ([\#94](<https://github.com/j178/pre-commit-rs/pull/94>))
- Improve hook output display ([\#79](<https://github.com/j178/pre-commit-rs/pull/79>))
- Improve uv installation ([\#78](<https://github.com/j178/pre-commit-rs/pull/78>))
- Support docker language ([\#67](<https://github.com/j178/pre-commit-rs/pull/67>))

## 0.0.3

### Bug fixes

- Check uv installed after acquired lock ([\#72](<https://github.com/j178/pre-commit-rs/pull/72>))

### Other changes

- Add copyright of the original pre-commit to LICENSE ([\#74](<https://github.com/j178/pre-commit-rs/pull/74>))
- Add profiler ([\#71](<https://github.com/j178/pre-commit-rs/pull/71>))
- Publish to PyPI ([\#70](<https://github.com/j178/pre-commit-rs/pull/70>))
- Publish to crates.io ([\#75](<https://github.com/j178/pre-commit-rs/pull/75>))
- Rename pypi package to `pre-commit-rusty` ([\#76](<https://github.com/j178/pre-commit-rs/pull/76>))

## 0.0.2

### Enhancements

- Add `pre-commit self update` ([\#68](<https://github.com/j178/pre-commit-rs/pull/68>))
- Auto install uv ([\#66](<https://github.com/j178/pre-commit-rs/pull/66>))
- Generate shell completion ([\#20](<https://github.com/j178/pre-commit-rs/pull/20>))
- Implement `pre-commit clean` ([\#24](<https://github.com/j178/pre-commit-rs/pull/24>))
- Implement `pre-commit install` ([\#28](<https://github.com/j178/pre-commit-rs/pull/28>))
- Implement `pre-commit sample-config` ([\#37](<https://github.com/j178/pre-commit-rs/pull/37>))
- Implement `pre-commit uninstall` ([\#36](<https://github.com/j178/pre-commit-rs/pull/36>))
- Implement `pre-commit validate-config` ([\#25](<https://github.com/j178/pre-commit-rs/pull/25>))
- Implement `pre-commit validate-manifest` ([\#26](<https://github.com/j178/pre-commit-rs/pull/26>))
- Implement basic `pre-commit hook-impl` ([\#63](<https://github.com/j178/pre-commit-rs/pull/63>))
- Partition filenames and delegate to multiple subprocesses ([\#7](<https://github.com/j178/pre-commit-rs/pull/7>))
- Refactor xargs ([\#8](<https://github.com/j178/pre-commit-rs/pull/8>))
- Skip empty config argument ([\#64](<https://github.com/j178/pre-commit-rs/pull/64>))
- Use `fancy-regex` ([\#62](<https://github.com/j178/pre-commit-rs/pull/62>))
- feat: add fail language support ([\#60](<https://github.com/j178/pre-commit-rs/pull/60>))

### Bug Fixes

- Fix stage operate\_on\_files ([\#65](<https://github.com/j178/pre-commit-rs/pull/65>))
