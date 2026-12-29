# The checkout is already on the fast drive. Keep toolchains and test
# repositories there too, away from the slower Windows user profile.
$cargoHome = Join-Path $env:RUNNER_TEMP 'cargo'

# Tool installers place Cargo subcommands next to the cargo executable on PATH.
New-Item -ItemType Directory -Path $cargoHome -Force | Out-Null
Copy-Item -Path "$HOME/.cargo/bin" -Destination $cargoHome -Recurse -Force
Join-Path $cargoHome 'bin' >> $env:GITHUB_PATH

@(
    "CARGO_HOME=$cargoHome"
    "RUSTUP_HOME=$(Join-Path $env:RUNNER_TEMP 'rustup')"
    "TMP=$env:RUNNER_TEMP"
    "TEMP=$env:RUNNER_TEMP"
    "PREK_INTERNAL__TEST_DIR=$(Join-Path $env:RUNNER_TEMP 'prek-tests')"
) >> $env:GITHUB_ENV
