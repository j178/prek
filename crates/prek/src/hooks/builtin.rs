use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::Result;
use clap::{Command, CommandFactory};
use prek_identify::tags;
use tracing::debug;

use crate::cli::run::HookRunReporter;
use crate::config::{BuiltinHook, FilePattern, HookOptions, PassFilenames, Stage};
use crate::hook::{Hook, HookEffect, Repo};
use crate::hooks::{
    FileReadCache, FixArgs, FixMode, HookFuture, HookOutput, check_added_large_files,
    check_case_conflict, check_commit_trailers, check_executables_have_shebangs,
    check_illegal_windows_names, check_json, check_json5, check_jsonc, check_merge_conflict,
    check_shebang_scripts_are_executable, check_signed_commit, check_symlinks, check_toml,
    check_vcs_permalinks, check_xml, check_yaml, destroyed_symlinks, detect_private_key,
    file_contents_sorter, fix_byte_order_marker, fix_end_of_file, fix_trailing_whitespace,
    forbid_new_submodules, mixed_line_ending, no_commit_to_branch, normalize_indentation, pattern,
    pretty_format_json, replace_pattern, requirements_txt_fixer,
};

#[derive(
    Debug,
    Copy,
    Clone,
    PartialEq,
    Eq,
    strum::AsRefStr,
    strum::Display,
    strum::EnumIter,
    strum::EnumString,
)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(rename_all = "kebab-case"))]
#[strum(serialize_all = "kebab-case")]
pub(crate) enum BuiltinHooks {
    CheckAddedLargeFiles,
    CheckCaseConflict,
    CheckCommitTrailers,
    CheckExecutablesHaveShebangs,
    CheckIllegalWindowsNames,
    CheckJson,
    CheckJson5,
    CheckJsonc,
    CheckMergeConflict,
    CheckShebangScriptsAreExecutable,
    CheckSignedCommit,
    CheckSymlinks,
    CheckToml,
    CheckVcsPermalinks,
    CheckXml,
    CheckYaml,
    DenyFilenamePattern,
    DenyPattern,
    DestroyedSymlinks,
    DetectPrivateKey,
    EndOfFileFixer,
    FileContentsSorter,
    FixByteOrderMarker,
    ForbidNewSubmodules,
    MixedLineEnding,
    NoCommitToBranch,
    NormalizeIndentation,
    PrettyFormatJson,
    ReplacePattern,
    RequireFilenamePattern,
    RequirePattern,
    RequirementsTxtFixer,
    TrailingWhitespace,
}

impl BuiltinHooks {
    /// Whether this implementation can replace the corresponding pre-commit hook.
    pub(crate) fn supports_fast_path(self) -> bool {
        match self {
            Self::CheckAddedLargeFiles
            | Self::CheckCaseConflict
            | Self::CheckExecutablesHaveShebangs
            | Self::CheckIllegalWindowsNames
            | Self::CheckJson
            | Self::CheckMergeConflict
            | Self::CheckShebangScriptsAreExecutable
            | Self::CheckSymlinks
            | Self::CheckToml
            | Self::CheckVcsPermalinks
            | Self::CheckXml
            | Self::CheckYaml
            | Self::DestroyedSymlinks
            | Self::DetectPrivateKey
            | Self::EndOfFileFixer
            | Self::FileContentsSorter
            | Self::FixByteOrderMarker
            | Self::ForbidNewSubmodules
            | Self::MixedLineEnding
            | Self::NoCommitToBranch
            | Self::RequirementsTxtFixer
            | Self::TrailingWhitespace => true,
            // pretty-format-json needs broader upstream parity coverage before automatic replacement.
            Self::PrettyFormatJson
            | Self::CheckCommitTrailers
            | Self::CheckJson5
            | Self::CheckJsonc
            | Self::CheckSignedCommit
            | Self::DenyFilenamePattern
            | Self::DenyPattern
            | Self::NormalizeIndentation
            | Self::ReplacePattern
            | Self::RequireFilenamePattern
            | Self::RequirePattern => false,
        }
    }

    pub(crate) fn effect(self) -> HookEffect {
        match self {
            Self::CheckAddedLargeFiles
            | Self::CheckCaseConflict
            | Self::CheckCommitTrailers
            | Self::CheckExecutablesHaveShebangs
            | Self::CheckIllegalWindowsNames
            | Self::CheckJson
            | Self::CheckJson5
            | Self::CheckJsonc
            | Self::CheckMergeConflict
            | Self::CheckShebangScriptsAreExecutable
            | Self::CheckSymlinks
            | Self::CheckToml
            | Self::CheckVcsPermalinks
            | Self::CheckXml
            | Self::CheckYaml
            | Self::DenyFilenamePattern
            | Self::DenyPattern
            | Self::DetectPrivateKey
            | Self::ForbidNewSubmodules
            | Self::NoCommitToBranch
            | Self::RequireFilenamePattern
            | Self::RequirePattern => HookEffect::ReadOnly,
            // Git may refresh its index or update verification state outside workspace files.
            Self::CheckSignedCommit | Self::DestroyedSymlinks => HookEffect::WorkspaceReadOnly,
            Self::EndOfFileFixer
            | Self::FileContentsSorter
            | Self::FixByteOrderMarker
            | Self::MixedLineEnding
            | Self::NormalizeIndentation
            | Self::PrettyFormatJson
            | Self::ReplacePattern
            | Self::RequirementsTxtFixer
            | Self::TrailingWhitespace => HookEffect::Unknown,
        }
    }

    fn flags_command(self) -> Option<Command> {
        Some(match self {
            Self::CheckAddedLargeFiles => check_added_large_files::Args::command(),
            Self::CheckCommitTrailers => check_commit_trailers::Args::command(),
            Self::CheckJsonc => check_jsonc::Args::command(),
            Self::CheckMergeConflict => check_merge_conflict::Args::command(),
            Self::CheckVcsPermalinks => check_vcs_permalinks::Args::command(),
            Self::CheckYaml => check_yaml::Args::command(),
            Self::DenyFilenamePattern | Self::RequireFilenamePattern => {
                pattern::FilenameArgs::command()
            }
            Self::DenyPattern | Self::RequirePattern => pattern::Args::command(),
            Self::EndOfFileFixer | Self::FixByteOrderMarker | Self::RequirementsTxtFixer => {
                FixArgs::command()
            }
            Self::FileContentsSorter => file_contents_sorter::Args::command(),
            Self::MixedLineEnding => mixed_line_ending::Args::command(),
            Self::NoCommitToBranch => no_commit_to_branch::Args::command(),
            Self::NormalizeIndentation => normalize_indentation::Args::command(),
            Self::PrettyFormatJson => pretty_format_json::Args::command(),
            Self::ReplacePattern => replace_pattern::Args::command(),
            Self::TrailingWhitespace => fix_trailing_whitespace::Args::command(),
            _ => return None,
        })
    }

    pub(crate) fn flags_help(self) -> Option<String> {
        let mut command = self.flags_command()?.help_template("{options}");
        let help = command.render_help().to_string();
        if help.is_empty() { None } else { Some(help) }
    }

    pub(crate) async fn run(
        self,
        hook: &Hook,
        filenames: &[&Path],
        reporter: &HookRunReporter,
        cache: &FileReadCache,
    ) -> Result<HookOutput> {
        let progress = reporter.on_run_start(hook, filenames.len());
        if matches!(hook.repo(), Repo::Remote { .. }) {
            debug!(
                "Running hook `{}` with prek's bundled Rust implementation instead of `{}` (fast path); behavior and defaults may differ. Set `language: {}` for this hook or `PREK_NO_FAST_PATH=1` to run the pinned implementation",
                hook.id,
                hook.repo(),
                hook.language,
            );
        }
        let future: HookFuture<'_> = match self {
            Self::CheckAddedLargeFiles => Box::pin(check_added_large_files::run(hook, filenames)),
            Self::CheckCaseConflict => Box::pin(check_case_conflict::run(hook, filenames)),
            Self::CheckCommitTrailers => Box::pin(check_commit_trailers::run(hook, filenames)),
            Self::CheckExecutablesHaveShebangs => {
                Box::pin(check_executables_have_shebangs::run(hook, filenames, cache))
            }
            Self::CheckIllegalWindowsNames => {
                Box::pin(check_illegal_windows_names::run(hook, filenames))
            }
            Self::CheckJson => Box::pin(check_json::run(hook, filenames, cache)),
            Self::CheckJson5 => Box::pin(check_json5::check_json5(hook, filenames, cache)),
            Self::CheckJsonc => Box::pin(check_jsonc::check_jsonc(hook, filenames, cache)),
            Self::CheckMergeConflict => Box::pin(check_merge_conflict::run(hook, filenames, cache)),
            Self::CheckShebangScriptsAreExecutable => Box::pin(
                check_shebang_scripts_are_executable::run(hook, filenames, cache),
            ),
            Self::CheckSignedCommit => Box::pin(check_signed_commit::run(hook)),
            Self::CheckSymlinks => Box::pin(check_symlinks::run(hook, filenames)),
            Self::CheckToml => Box::pin(check_toml::run(hook, filenames, cache)),
            Self::CheckVcsPermalinks => Box::pin(check_vcs_permalinks::run(hook, filenames, cache)),
            Self::CheckXml => Box::pin(check_xml::run(hook, filenames, cache)),
            Self::CheckYaml => Box::pin(check_yaml::run(hook, filenames, cache)),
            Self::DenyFilenamePattern => Box::pin(std::future::ready(
                pattern::deny_filename_pattern(hook, filenames),
            )),
            Self::DenyPattern => Box::pin(pattern::deny_pattern(hook, filenames, cache)),
            Self::DestroyedSymlinks => Box::pin(destroyed_symlinks::run(hook, filenames)),
            Self::DetectPrivateKey => Box::pin(detect_private_key::run(hook, filenames, cache)),
            Self::EndOfFileFixer => Box::pin(fix_end_of_file::run(hook, filenames)),
            Self::FileContentsSorter => Box::pin(file_contents_sorter::run(hook, filenames)),
            Self::FixByteOrderMarker => Box::pin(fix_byte_order_marker::run(hook, filenames)),
            Self::ForbidNewSubmodules => Box::pin(forbid_new_submodules::run(hook, filenames)),
            Self::MixedLineEnding => Box::pin(mixed_line_ending::run(hook, filenames)),
            Self::NoCommitToBranch => Box::pin(no_commit_to_branch::run(hook)),
            Self::NormalizeIndentation => Box::pin(normalize_indentation::run(hook, filenames)),
            Self::PrettyFormatJson => Box::pin(pretty_format_json::run(
                hook,
                filenames,
                FixMode::AsConfigured,
            )),
            Self::ReplacePattern => {
                Box::pin(replace_pattern::run(hook, filenames, FixMode::AsConfigured))
            }
            Self::RequireFilenamePattern => Box::pin(std::future::ready(
                pattern::require_filename_pattern(hook, filenames),
            )),
            Self::RequirePattern => Box::pin(pattern::require_pattern(hook, filenames, cache)),
            Self::RequirementsTxtFixer => Box::pin(requirements_txt_fixer::run(hook, filenames)),
            Self::TrailingWhitespace => Box::pin(fix_trailing_whitespace::run(
                hook,
                filenames,
                FixMode::AsConfigured,
            )),
        };
        let result = future.await;
        reporter.on_run_complete(progress);
        result
    }
}

/// Only fixers that request `CheckWritten` can be invoked here. Never fall back
/// to an ordinary hook run: it could apply an expanding replacement twice.
pub(crate) async fn check_fixes(
    hook: &Hook,
    written: &[PathBuf],
    reporter: &HookRunReporter,
) -> Result<HookOutput> {
    let files: Vec<_> = written.iter().map(PathBuf::as_path).collect();
    let check: HookFuture<'_> = match hook.builtin() {
        Some(BuiltinHooks::PrettyFormatJson) => {
            Box::pin(pretty_format_json::run(hook, &files, FixMode::CheckOnly))
        }
        Some(BuiltinHooks::ReplacePattern) => {
            Box::pin(replace_pattern::run(hook, &files, FixMode::CheckOnly))
        }
        Some(BuiltinHooks::TrailingWhitespace) => Box::pin(fix_trailing_whitespace::run(
            hook,
            &files,
            FixMode::CheckOnly,
        )),
        _ => anyhow::bail!("Hook `{hook}` did not provide a read-only fix check"),
    };
    let progress = reporter.on_run_start(hook, files.len());
    let result = check.await;
    reporter.on_run_complete(progress);
    result
}

impl BuiltinHook {
    pub(crate) fn from_id(id: &str) -> Result<Self, ()> {
        let hook_id = BuiltinHooks::from_str(id).map_err(|_| ())?;
        let (name, options) = match hook_id {
            BuiltinHooks::CheckAddedLargeFiles => (
                "check for added large files",
                HookOptions {
                    description: Some("Prevents giant files from being committed.".to_string()),
                    stages: Some([Stage::PreCommit, Stage::PrePush, Stage::Manual].into()),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckCaseConflict => (
                "check for case conflicts",
                HookOptions {
                    description: Some(
                        "Checks for files that would conflict in case-insensitive filesystems."
                            .to_string(),
                    ),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckCommitTrailers => (
                "check commit trailers",
                HookOptions {
                    description: Some(
                        "Checks required and denied commit trailers."
                            .to_string(),
                    ),
                    stages: Some([Stage::CommitMsg, Stage::PrePush].into()),
                    always_run: Some(true),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckExecutablesHaveShebangs => (
                "check that executables have shebangs",
                HookOptions {
                    description: Some(
                        "Ensures that (non-binary) executables have a shebang.".to_string(),
                    ),
                    types: Some(tags::TAG_SET_EXECUTABLE_TEXT),
                    stages: Some([Stage::PreCommit, Stage::PrePush, Stage::Manual].into()),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckIllegalWindowsNames => (
                "check illegal windows names",
                HookOptions {
                    description: Some(
                        "Checks for filenames which cannot be created on Windows.".to_string(),
                    ),
                    files: Some(
                        FilePattern::regex(
                            check_illegal_windows_names::ILLEGAL_WINDOWS_PATTERN,
                        )
                        .expect("builtin files regex must be valid"),
                    ),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckJson => (
                "check json",
                HookOptions {
                    description: Some("Checks JSON files for parseable syntax.".to_string()),
                    types: Some(tags::TAG_SET_JSON),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckJson5 => (
                "check json5",
                HookOptions {
                    description: Some("Checks JSON5 files for parseable syntax.".to_string()),
                    types: Some(tags::TAG_SET_JSON5),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckJsonc => (
                "check jsonc",
                HookOptions {
                    description: Some("Checks JSONC files for parseable syntax.".to_string()),
                    types: Some(tags::TAG_SET_JSONC),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckMergeConflict => (
                "check for merge conflicts",
                HookOptions {
                    description: Some(
                        "Checks for files that contain merge conflict strings.".to_string(),
                    ),
                    types: Some(tags::TAG_SET_TEXT),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckShebangScriptsAreExecutable => (
                "check that scripts with shebangs are executable",
                HookOptions {
                    description: Some(
                        "Ensures that (non-binary) files with a shebang are executable."
                            .to_string(),
                    ),
                    types: Some(tags::TAG_SET_TEXT),
                    stages: Some([Stage::PreCommit, Stage::PrePush, Stage::Manual].into()),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckSignedCommit => (
                "check for commit signatures",
                HookOptions {
                    description: Some(
                        "Ensures commits are signed with a valid GPG/SSH signature before they're pushed."
                            .to_string(),
                    ),
                    pass_filenames: Some(PassFilenames::None),
                    always_run: Some(true),
                    stages: Some([Stage::PrePush, Stage::Manual].into()),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckSymlinks => (
                "check for broken symlinks",
                HookOptions {
                    description: Some(
                        "Checks for symlinks which do not point to anything.".to_string(),
                    ),
                    types: Some(tags::TAG_SET_SYMLINK),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckToml => (
                "check toml",
                HookOptions {
                    description: Some("Checks TOML files for parseable syntax.".to_string()),
                    types: Some(tags::TAG_SET_TOML),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckVcsPermalinks => (
                "check vcs permalinks",
                HookOptions {
                    description: Some(
                        "Ensures that links to VCS websites are permalinks.".to_string(),
                    ),
                    types: Some(tags::TAG_SET_TEXT),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckXml => (
                "check xml",
                HookOptions {
                    description: Some("Checks XML files for parseable syntax.".to_string()),
                    types: Some(tags::TAG_SET_XML),
                    ..Default::default()
                },
            ),
            BuiltinHooks::CheckYaml => (
                "check yaml",
                HookOptions {
                    description: Some("Checks YAML files for parseable syntax.".to_string()),
                    types: Some(tags::TAG_SET_YAML),
                    ..Default::default()
                },
            ),
            BuiltinHooks::DenyFilenamePattern => (
                "deny filename patterns",
                HookOptions {
                    description: Some(
                        "Fails if any selected filename matches a regular expression."
                            .to_string(),
                    ),
                    ..Default::default()
                },
            ),
            BuiltinHooks::DenyPattern => (
                "deny patterns",
                HookOptions {
                    description: Some(
                        "Fails if any file contains a matching regular expression.".to_string(),
                    ),
                    types: Some(tags::TAG_SET_TEXT),
                    ..Default::default()
                },
            ),
            BuiltinHooks::DestroyedSymlinks => (
                "detect destroyed symlinks",
                HookOptions {
                    description: Some(
                        "Detects symlinks that were replaced with regular files whose contents are the original symlink target path.".to_string(),
                    ),
                    types: Some(tags::TAG_SET_FILE),
                    stages: Some([Stage::PreCommit, Stage::PrePush, Stage::Manual].into()),
                    ..Default::default()
                },
            ),
            BuiltinHooks::DetectPrivateKey => (
                "detect private key",
                HookOptions {
                    description: Some("Detects the presence of private keys.".to_string()),
                    types: Some(tags::TAG_SET_TEXT),
                    ..Default::default()
                },
            ),
            BuiltinHooks::EndOfFileFixer => (
                "fix end of files",
                HookOptions {
                    description: Some(
                        "Ensures that a file is either empty, or ends with one newline."
                            .to_string(),
                    ),
                    types: Some(tags::TAG_SET_TEXT),
                    stages: Some([Stage::PreCommit, Stage::PrePush, Stage::Manual].into()),
                    ..Default::default()
                },
            ),
            BuiltinHooks::FileContentsSorter => (
                "file contents sorter",
                HookOptions {
                    description: Some(
                        "Sorts the lines in specified files (defaults to alphabetical)."
                            .to_string(),
                    ),
                    files: Some(FilePattern::Never),
                    ..Default::default()
                },
            ),
            BuiltinHooks::FixByteOrderMarker => (
                "fix utf-8 byte order marker",
                HookOptions {
                    description: Some("Removes UTF-8 byte order marker.".to_string()),
                    types: Some(tags::TAG_SET_TEXT),
                    ..Default::default()
                },
            ),
            BuiltinHooks::ForbidNewSubmodules => (
                "forbid new submodules",
                HookOptions {
                    description: Some("Prevents the addition of new Git submodules.".to_string()),
                    types: Some(tags::TAG_SET_DIRECTORY),
                    ..Default::default()
                 },
            ),
            BuiltinHooks::MixedLineEnding => (
                "mixed line ending",
                HookOptions {
                    description: Some("Replaces or checks mixed line endings.".to_string()),
                    types: Some(tags::TAG_SET_TEXT),
                    ..Default::default()
                },
            ),
            BuiltinHooks::NoCommitToBranch => (
                "don't commit to branch",
                HookOptions {
                    description: Some(
                        "Protects specific branches from direct commits.".to_string(),
                    ),
                    pass_filenames: Some(PassFilenames::None),
                    always_run: Some(true),
                    ..Default::default()
                },
            ),
            BuiltinHooks::NormalizeIndentation => (
                "normalize indentation",
                HookOptions {
                    description: Some(
                        "Converts leading indentation to spaces or tabs.".to_string(),
                    ),
                    types: Some(tags::TAG_SET_TEXT),
                    stages: Some([Stage::PreCommit, Stage::PrePush, Stage::Manual].into()),
                    ..Default::default()
                },
            ),
            BuiltinHooks::PrettyFormatJson => (
                "pretty format json",
                HookOptions {
                    description: Some("Checks that JSON files are pretty-formatted.".to_string()),
                    types: Some(tags::TAG_SET_JSON),
                    stages: Some([Stage::PreCommit, Stage::PrePush, Stage::Manual].into()),
                    ..Default::default()
                },
            ),
            BuiltinHooks::ReplacePattern => (
                "replace patterns",
                HookOptions {
                    description: Some(
                        "Replaces regular expression matches in text files.".to_string(),
                    ),
                    types: Some(tags::TAG_SET_TEXT),
                    stages: Some([Stage::PreCommit, Stage::PrePush, Stage::Manual].into()),
                    ..Default::default()
                },
            ),
            BuiltinHooks::RequireFilenamePattern => (
                "require filename patterns",
                HookOptions {
                    description: Some(
                        "Fails if any selected filename does not match a regular expression."
                            .to_string(),
                    ),
                    ..Default::default()
                },
            ),
            BuiltinHooks::RequirePattern => (
                "require patterns",
                HookOptions {
                    description: Some(
                        "Fails if any file does not contain a matching regular expression."
                            .to_string(),
                    ),
                    types: Some(tags::TAG_SET_TEXT),
                    ..Default::default()
                },
            ),
            BuiltinHooks::RequirementsTxtFixer => (
                "fix requirements.txt",
                HookOptions {
                    description: Some("Sorts entries in requirements.txt.".to_string()),
                    files: Some(
                        FilePattern::regex(r"(requirements|constraints).*\.txt$")
                            .expect("builtin files regex must be valid"),
                    ),
                    ..Default::default()
                },
            ),
            BuiltinHooks::TrailingWhitespace => (
                "trim trailing whitespace",
                HookOptions {
                    description: Some("Trims trailing whitespace.".to_string()),
                    types: Some(tags::TAG_SET_TEXT),
                    stages: Some([Stage::PreCommit, Stage::PrePush, Stage::Manual].into()),
                    ..Default::default()
                },
            ),
        };

        Ok(Self {
            id: id.to_owned(),
            name: name.to_owned(),
            priority: None,
            stage_fixed: false,
            groups: None,
            options,
        })
    }
}
