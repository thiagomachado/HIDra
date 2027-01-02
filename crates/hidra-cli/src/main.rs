mod cli;
mod commands;
mod format;
mod parse;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

use std::process::ExitCode;

use clap::Parser;
use hidra_core::backup::FsBackupStore;
use hidra_core::device_config::{DeviceConfigStore, FsDeviceConfigStore};

use crate::cli::Cli;
use crate::commands::run_with_service;
use crate::parse::command_requires_backup_store;

fn run(cli: Cli) -> Result<String, String> {
    let service =
        hidra_ipc::resolve_service(cli.direct).map_err(|err| format::format_ipc_error(&err))?;
    if command_requires_backup_store(&cli.command) {
        let backup_store = FsBackupStore::open_default().map_err(|err| err.to_string())?;
        run_with_service(cli, service.as_ref(), Some(&backup_store), None)
    } else {
        let device_config_store = FsDeviceConfigStore::open_default().ok();
        run_with_service(
            cli,
            service.as_ref(),
            None,
            device_config_store
                .as_ref()
                .map(|store| store as &dyn DeviceConfigStore),
        )
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(output) => {
            if output.ends_with('\n') {
                print!("{output}");
            } else {
                println!("{output}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Error: {err}");
            ExitCode::FAILURE
        }
    }
}
