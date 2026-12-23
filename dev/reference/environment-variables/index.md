# Environment Variable Reference

`prek` supports the following environment variables:

## prek variables

### `PREK_HOME`

Override the prek data directory (caches, toolchains, hook envs). If beginning with `~`, it is expanded to the user's home directory. Defaults to `~/.cache/prek` on macOS and Linux, and `%LOCALAPPDATA%\prek` on Windows.

### `PREK_COLOR`

Control colored output: auto (default), always, or never.

### `PREK_QUIET`

Set to `1` (`-q`) to show only failed hooks or `2` (`-qq`) to suppress normal output on stdout. With `PREK_QUIET=2`, `prek run --export-json -` still writes the JSON report to stdout.

### `PREK_SKIP`

Comma-separated list of selectors to skip. A selector can be a hook ID, a project path ending in `/`, or a project-qualified hook such as `frontend:eslint`. For example, `PREK_SKIP=ruff,frontend/` skips every `ruff` hook and the `frontend` project. See [Skipping Projects or Hooks](<https://prek.j178.dev/dev/reference/workspace/index.md#selectors>) for details.

### `PREK_ALLOW_NO_CONFIG`

Allow running without a configuration file (useful for ad-hoc runs).

### `PREK_NO_CONCURRENCY`

Disable hook and batch parallelism during `prek run`. If set, force `PREK_CONCURRENT_HOOKS` and `PREK_CONCURRENT_BATCHES` to 1.

### `PREK_CONCURRENT_HOOKS`

Set the maximum number of hooks that can run at once during `prek run` (minimum 1). Defaults to the number of CPU cores when unset. Ignored when `PREK_NO_CONCURRENCY` is set.

### `PREK_CONCURRENT_BATCHES`

Set the maximum number of batches that each hook can run at once during `prek run` (minimum 1). A batch is one hook command invocation over a subset of the matched filenames. Defaults to the number of CPU cores when unset. Ignored when `PREK_NO_CONCURRENCY` is set.

### `PREK_NO_FAST_PATH`

Disable Rust-native built-in hooks; always use the original hook implementation. See [Built-in Hooks](<https://prek.j178.dev/dev/built-in-hooks/index.md>) for details.

### `PREK_UV_SOURCE`

Choose one source for installing uv, the Python package installer. Options:

- `none` (disable automatic uv installation)
- `astral` (download from Astral's CDN)
- `github` (download from GitHub releases)
- `pypi` (install from PyPI)
- `tuna` (use Tsinghua University mirror)
- `aliyun` (use Alibaba Cloud mirror)
- `tencent` (use Tencent Cloud mirror)
- `pip` (install via pip)
- a custom PyPI mirror URL

If not set, prek tries Astral's CDN, PyPI and its configured mirrors, then `pip` until one succeeds. The `github` source is used only when selected explicitly.

With `none`, prek still uses a compatible uv found alongside the prek binary, on `PATH`, or in prek's cache. If none is available, prek returns an error instead of installing uv. This does not disable Python or package downloads by uv.

### `PREK_UV_VERSION`

Specify the exact uv version to install, for example `PREK_UV_VERSION=0.13.4`. If not set, prek uses its default uv version. This applies to all [`PREK_UV_SOURCE`](<#prek_uv_source>) installation sources.

This only affects new uv installations. A compatible uv found alongside prek, on `PATH`, or in prek's cache is still reused, even if its version differs.

### `PREK_SYSTEM_CERTS`

Set to `true` to use the system trust store through [`rustls-platform-verifier`](<https://crates.io/crates/rustls-platform-verifier>). By default, prek uses the certificates bundled with [`webpki-root-certs`](<https://crates.io/crates/webpki-root-certs>).

On Linux, this requires an available system CA bundle.

When `SSL_CERT_FILE` or `SSL_CERT_DIR` is set to a non-empty value, prek uses only certificates loaded from those paths, regardless of this setting. System and bundled certificates are not loaded.

### `PREK_NATIVE_TLS`

Deprecated alias for [`PREK_SYSTEM_CERTS`](<#prek_system_certs>).

### `PREK_DOWNLOAD_CHECKSUM_POLICY`

Control checksum verification for managed toolchain downloads that use checksum sidecar files. Options:

- `warn-missing` (default): verify downloads when a checksum is available; warn and continue when checksum metadata is missing
- `required`: require the checksum sidecar to be available and valid
- `disabled`: skip checksum fetching and verification

Checksum mismatches are hard errors whenever verification is enabled.

### `PREK_CONTAINER_RUNTIME`

Specify the container runtime to use for container-based hooks (e.g., `docker`, `docker_image`). Options:

- `auto` (default, auto-detect available runtime)
- `docker`
- `podman`
- `container` (Apple's Container runtime on macOS, see [container](<https://github.com/apple/container>))

### `PREK_DOCKER_NO_INIT`

Disable passing the runtime's `--init` flag when running `docker` and `docker_image` hooks. This is a compatibility escape hatch for container environments that cannot run the init helper. Disabling `--init` can leave containers running after Ctrl-C if the container's PID 1 does not handle forwarded signals.

### `PREK_RUBY_MIRROR`

Override the Ruby installer base URL used for downloaded Ruby toolchains (for example, when using mirrors or air-gapped CI environments). Mirrors should provide release-compatible Ruby archive assets and a `SHA256SUMS` asset in the same release download location. Only exact HTTPS GitHub repository mirrors (`https://github.com/owner/repo`, optionally with port `443`) receive `GITHUB_TOKEN`; other mirrors are used without GitHub authentication. See [Ruby language support](<https://prek.j178.dev/dev/reference/language-support/index.md#ruby>) for details.

### `PREK_CONDA_INSTALLER`

Select the preinstalled tool used to create environments for `language: conda` hooks. Supported values are `auto`, `pixi`, `micromamba`, `mamba`, and `conda`. The default is `auto`, which searches for `pixi`, `micromamba`, `mamba`, then `conda`. This setting only affects newly created environments; existing matching environments are reused without requiring the selected installer to remain available. prek does not install these tools. See [Conda language support](<https://prek.j178.dev/dev/reference/language-support/index.md#conda>) for details.

### `PREK_RUST_PROFILE`

Override the `rustup` profile used when installing managed Rust toolchains (`minimal`, `default`, or `complete`). Defaults to `minimal`. Set to `default` to include `rustfmt` and `clippy`. See [Rust language support](<https://prek.j178.dev/dev/reference/language-support/index.md#rust>) for details.

### `PREK_USE_CARGO_BINSTALL`

Use a preinstalled [`cargo-binstall`](<https://github.com/cargo-bins/cargo-binstall>) for crates.io `cli:` dependencies of `language: rust` hooks. prek does not install cargo-binstall or override its telemetry and strategy settings. See [Rust language support](<https://prek.j178.dev/dev/reference/language-support/index.md#rust>) for installations that continue to use Cargo.

## Compatibility fallbacks

### `PRE_COMMIT_ALLOW_NO_CONFIG`

Fallback for `PREK_ALLOW_NO_CONFIG`.

### `PRE_COMMIT_NO_CONCURRENCY`

Fallback for `PREK_NO_CONCURRENCY`.

### `SKIP`

Fallback for `PREK_SKIP`.

## Variables exposed to hooks

prek exports `PRE_COMMIT=1` to hook processes. It also exports the following variables when the selected Git stage supplies the corresponding value:

| Variable | When it is available |
| --- | --- |
| `PREK_HOOK_STAGE` | The current stage, such as `commit-msg` or `pre-push`. Unset for group runs without `--hook-stage` |
| `PRE_COMMIT_FROM_REF`, `PRE_COMMIT_ORIGIN` | The starting ref for revision-range and push-style runs |
| `PRE_COMMIT_TO_REF`, `PRE_COMMIT_SOURCE` | The destination ref for revision-range and push-style runs |
| `PRE_COMMIT_COMMIT_MSG_SOURCE` | The commit-message source supplied by Git |
| `PRE_COMMIT_COMMIT_OBJECT_NAME` | The commit object supplied to `prepare-commit-msg` |
| `PRE_COMMIT_PRE_REBASE_UPSTREAM`, `PRE_COMMIT_PRE_REBASE_BRANCH` | `pre-rebase` arguments |
| `PRE_COMMIT_LOCAL_BRANCH`, `PRE_COMMIT_REMOTE_BRANCH` | `pre-push` local and remote refs, including branches and tags |
| `PRE_COMMIT_REMOTE_NAME`, `PRE_COMMIT_REMOTE_URL` | `pre-push` remote values |
| `PRE_COMMIT_CHECKOUT_TYPE` | The checkout flag supplied to `post-checkout` |
| `PRE_COMMIT_IS_SQUASH_MERGE` | The flag supplied to `post-merge`: `1` for a squash merge, `0` otherwise |
| `PRE_COMMIT_REWRITE_COMMAND` | The command supplied to `post-rewrite` |

These values describe the current hook invocation. Hooks should tolerate a variable being absent when they also support stages where Git does not provide that value.

Hooks supporting both `commit-msg` and `pre-push` can use `PREK_HOOK_STAGE` to choose between the message filename argument and the push revision range. Keep `pass_filenames: true` to receive the message file, and set `always_run: true` to check commits with no changed files.

## Related external variables

prek also honors variables owned by Git, ecosystem tools, or its HTTP stack:

| Variable | Effect |
| --- | --- |
| `SSL_CERT_FILE`, `SSL_CERT_DIR` | Non-empty values replace the default HTTPS trust roots |
| `GITHUB_TOKEN` | Authenticate supported GitHub API requests, including self-update and an exact GitHub Ruby mirror |
| `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY` and lowercase forms | Configure inherited network proxy behavior |

Language installers also inherit relevant ecosystem variables, such as `UV_*` for Python hook setup. Review unexpected ambient variables when installation behavior differs between a developer machine and CI.
