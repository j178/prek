use std::io::Write;
use std::ops::ControlFlow;
use std::path::Path;
use std::str::FromStr;

use anyhow::{Context, Result};
use itertools::Itertools;
use prek_consts::CONFIG_FILENAMES;

use crate::cli::run::HookRunReporter;
use crate::cli::run::{CollectOptions, FileTagCache, ProjectFiles, collect_run_input};
use crate::config::{FilePattern, FileRules, HookOptions, Language, MetaHook, has_project_config};
use crate::hook::{Hook, HookEffect, Repo};
use crate::hooks::{BuiltinHooks, HookOutput};
use crate::store::Store;
use crate::workspace::Project;

// For builtin hooks (meta hooks and builtin pre-commit-hooks), they are not run
// in the project root like other hooks. Instead, they run in the workspace root.
// But the input filenames are all relative to the project root. So when accessing these files,
// we need to adjust the paths by prepending the project relative path.
// When matching files (files or exclude), we need to match against the filenames
// relative to the project root.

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
pub(crate) enum MetaHooks {
    CheckHooksApply,
    CheckUselessExcludes,
    Identity,
}

impl MetaHooks {
    pub(crate) fn effect(self) -> HookEffect {
        match self {
            // Loading hook manifests can populate the shared repository cache.
            Self::CheckHooksApply => HookEffect::WorkspaceReadOnly,
            Self::CheckUselessExcludes | Self::Identity => HookEffect::ReadOnly,
        }
    }

    pub(crate) async fn run(
        self,
        store: &Store,
        hook: &Hook,
        filenames: &[&Path],
        reporter: &HookRunReporter,
    ) -> Result<HookOutput> {
        let progress = reporter.on_run_start(hook, filenames.len());
        let result = match self {
            Self::CheckHooksApply => check_hooks_apply(store, hook, filenames).await,
            Self::CheckUselessExcludes => check_useless_excludes(hook, filenames).await,
            Self::Identity => Ok(identity(hook, filenames)),
        };
        reporter.on_run_complete(progress);
        result
    }
}

impl MetaHook {
    pub(crate) fn from_id(id: &str) -> Result<Self, ()> {
        let hook_id = MetaHooks::from_str(id).map_err(|_| ())?;
        let config_file_glob =
            FilePattern::glob(CONFIG_FILENAMES.iter().map(ToString::to_string).collect()).unwrap();

        let (name, options) = match hook_id {
            MetaHooks::CheckHooksApply => (
                "Check hooks apply",
                HookOptions {
                    files: Some(config_file_glob),
                    ..Default::default()
                },
            ),
            MetaHooks::CheckUselessExcludes => (
                "Check useless excludes",
                HookOptions {
                    files: Some(config_file_glob),
                    ..Default::default()
                },
            ),
            MetaHooks::Identity => (
                "identity",
                HookOptions {
                    verbose: Some(true),
                    ..Default::default()
                },
            ),
        };

        Ok(Self {
            id: hook_id.to_string(),
            name: name.to_owned(),
            priority: None,
            stage_fixed: false,
            groups: None,
            options,
        })
    }
}

/// Ensures that the configured hooks apply to at least one file in the repository.
pub(crate) async fn check_hooks_apply(
    store: &Store,
    hook: &Hook,
    filenames: &[&Path],
) -> Result<HookOutput> {
    let projects = load_meta_projects(hook, filenames)?;
    if projects.is_empty() {
        return Ok(HookOutput::unchanged(0, Vec::new()));
    }

    let relative_path = hook.project().relative_path();
    // Collect all files in the project
    let input = collect_run_input(hook.work_dir(), CollectOptions::all_files())
        .await?
        .into_files();
    // Prepend the project relative path to each input file
    let input: Vec<_> = input.into_iter().map(|f| relative_path.join(f)).collect();

    let mut code = 0;
    let mut output = Vec::new();
    let tag_cache = FileTagCache::from_paths(&input);

    for project in projects {
        let project_hooks = project
            .init_hooks(&store.write_lock().await?)
            .await
            .context("Failed to init hooks")?;
        let mut unmatched = project_hooks
            .iter()
            .filter(|hook| {
                if hook.always_run || hook.language == Language::Fail {
                    return false;
                }

                // Builtins use `system`, but this hook only selects invalid filenames,
                // so having no matches is expected, just like `language: fail`.
                !matches!(
                    hook.repo(),
                    Repo::Builtin if hook.id == BuiltinHooks::CheckIllegalWindowsNames.as_ref()
                )
            })
            .collect::<Vec<_>>();
        let Some(&first) = unmatched.first() else {
            continue;
        };

        ProjectFiles::visit_for_project(input.iter(), first.project(), None, None, |file| {
            unmatched.retain(|hook| !file.matches(hook, &tag_cache));
            if unmatched.is_empty() {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        });

        for project_hook in unmatched {
            code = 1;
            writeln!(
                &mut output,
                "{} does not apply to this repository",
                project_hook.id
            )?;
        }
    }

    Ok(HookOutput::unchanged(code, output))
}

fn load_meta_projects(hook: &Hook, filenames: &[&Path]) -> Result<Vec<Project>> {
    let relative_path = hook.project().relative_path();
    filenames
        .iter()
        .map(|filename| relative_path.join(filename))
        .filter(|path| has_project_config(path).unwrap_or(false))
        .map(|path| {
            let mut project = Project::from_config_file(path.into(), None)?;
            project.with_relative_path(relative_path.to_path_buf());
            Ok(project)
        })
        .collect()
}

/// Ensures that exclude directives apply to any file in the repository.
pub(crate) async fn check_useless_excludes(hook: &Hook, filenames: &[&Path]) -> Result<HookOutput> {
    let projects = load_meta_projects(hook, filenames)?;
    if projects.is_empty() {
        return Ok(HookOutput::unchanged(0, Vec::new()));
    }

    let relative_path = hook.project().relative_path();
    // `collect_run_input` returns paths relative to the hook's project root.
    // The meta hook itself runs from the workspace root, so we build both:
    // - `input_project`: for matching `files`/`exclude` patterns (project-relative)
    // - `input_workspace`: for project ownership and type matching (workspace-relative)
    let input_project = collect_run_input(hook.work_dir(), CollectOptions::all_files())
        .await?
        .into_files();
    let input_workspace: Vec<_> = input_project
        .iter()
        .map(|f| relative_path.join(f))
        .collect();

    let mut code = 0;
    let mut output = Vec::new();
    let tag_cache = FileTagCache::from_paths(&input_workspace);

    for project in projects {
        let config = project.config();
        if let Some(exclude) = &config.exclude
            && !input_project.iter().any(|file| exclude.is_match(file))
        {
            code = 1;
            writeln!(
                &mut output,
                "The global exclude pattern `{exclude}` does not match any files"
            )?;
        }

        let mut unmatched = Vec::new();
        for repo in &config.repos {
            for hook in repo.hooks() {
                let opts = hook.options;
                let Some(exclude) = &opts.exclude else {
                    continue;
                };
                // A remote manifest may select directories or symlinks. Without fetching
                // it, only the project's explicit type constraints are known.
                let types = match repo {
                    crate::config::Repo::Remote(_) => Some(opts.types.unwrap_or_default()),
                    _ => opts.types,
                };
                let rules = FileRules::new(
                    opts.files.clone(),
                    types,
                    opts.types_or,
                    opts.match_any.clone(),
                );
                unmatched.push((hook.id, exclude, opts.exclude_types.as_ref(), rules));
            }
        }
        if unmatched.is_empty() {
            continue;
        }

        ProjectFiles::visit_for_project(input_workspace.iter(), &project, None, None, |file| {
            let Some(tags) = file.tags(&tag_cache) else {
                return ControlFlow::Continue(());
            };
            unmatched.retain(|(_, exclude, exclude_types, rules)| {
                let excluded = exclude.is_match(file.hook_path())
                    && exclude_types.is_none_or(|types| types.is_disjoint(tags))
                    && rules.matches(file.hook_path(), tags);
                !excluded
            });

            if unmatched.is_empty() {
                return ControlFlow::Break(());
            }

            ControlFlow::Continue(())
        });

        for (hook_id, exclude, _, _) in unmatched {
            code = 1;
            writeln!(
                &mut output,
                "The exclude pattern `{exclude}` for `{hook_id}` does not match any files"
            )?;
        }
    }

    Ok(HookOutput::unchanged(code, output))
}

/// Prints all arguments passed to the hook. Useful for debugging.
pub fn identity(_hook: &Hook, filenames: &[&Path]) -> HookOutput {
    HookOutput::unchanged(
        0,
        filenames
            .iter()
            .map(|f| f.to_string_lossy())
            .join("\n")
            .into_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use prek_consts::{PRE_COMMIT_CONFIG_YAML, PRE_COMMIT_CONFIG_YML, PREK_TOML};

    #[test]
    fn meta_hook_patterns_cover_config_files() {
        let apply = MetaHook::from_id("check-hooks-apply").expect("known meta hook");
        let apply_files = apply.options.files.as_ref().expect("files should be set");
        assert!(apply_files.is_match(Path::new(PRE_COMMIT_CONFIG_YAML)));
        assert!(apply_files.is_match(Path::new(PRE_COMMIT_CONFIG_YML)));
        assert!(apply_files.is_match(Path::new(PREK_TOML)));

        let useless = MetaHook::from_id("check-useless-excludes").expect("known meta hook");
        let useless_files = useless.options.files.as_ref().expect("files should be set");
        assert!(useless_files.is_match(Path::new(PRE_COMMIT_CONFIG_YAML)));
        assert!(useless_files.is_match(Path::new(PRE_COMMIT_CONFIG_YML)));
        assert!(useless_files.is_match(Path::new(PREK_TOML)));

        let identity = MetaHook::from_id("identity").expect("known meta hook");
        assert!(identity.options.files.is_none());
        assert_eq!(identity.options.verbose, Some(true));
    }
}
