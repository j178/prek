use std::path::PathBuf;

use anyhow::Result;
use owo_colors::OwoColorize;
use same_file::is_same_file;

use crate::cli::{ExitStatus, InitTemplateDirArgs, InstallArgs, install};
use crate::fs::CWD;
use crate::git::git_cmd;
use crate::printer::Printer;
use crate::store::Store;
use crate::warn_user;

pub(crate) async fn init_template_dir(
    store: &Store,
    config: Option<PathBuf>,
    args: InitTemplateDirArgs,
    refresh: bool,
    printer: Printer,
) -> Result<ExitStatus> {
    let directory = args.directory;
    let install_args = InstallArgs {
        git_dir: Some(directory.clone()),
        hook_types: args.hook_types,
        hook_command: args.hook_command,
        force: true,
        allow_missing_config: !args.no_allow_missing_config,
        ..InstallArgs::default()
    };
    install(store, &CWD, config, install_args, refresh, printer).await?;

    let output = git_cmd()?
        .arg("config")
        .arg("init.templateDir")
        .check(false)
        .output()
        .await?;
    let template_dir = String::from_utf8_lossy_owned(output.stdout);
    let template_dir = template_dir.trim_ascii();

    if template_dir.is_empty() || !is_same_file(&directory, template_dir)? {
        warn_user!(
            "`init.templateDir` does not point to the target directory. Run `{}` to set it",
            format!(
                "git config --global init.templateDir '{}'",
                directory.display()
            )
            .cyan()
        );
    }

    Ok(ExitStatus::Success)
}
