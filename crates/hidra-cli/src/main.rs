mod format;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "hidra",
    about = "Lightweight peripheral configurator and HID inspector"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    #[command(about = "List connected HID devices")]
    List {
        #[arg(long, help = "Output devices as JSON")]
        json: bool,
        #[arg(
            short,
            long,
            help = "Show HID++ version, receiver slot, device path, and diagnostic notes"
        )]
        verbose: bool,
    },
}

fn run(cli: Cli) -> Result<String, String> {
    match cli.command {
        Commands::List { json, verbose } => {
            let devices = hidra_core::discover_devices().map_err(|err| err.to_string())?;
            if json {
                format::format_json(&devices)
                    .map_err(|err| format!("Failed to serialize device list as JSON: {err}"))
            } else {
                Ok(format::format_table(&devices, verbose))
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_list_flags() {
        let cli = Cli::try_parse_from(["hidra", "list", "--json", "--verbose"]).unwrap();
        match cli.command {
            Commands::List { json, verbose } => {
                assert!(json);
                assert!(verbose);
            }
        }
    }

    #[test]
    fn parses_list_short_verbose_flag() {
        let cli = Cli::try_parse_from(["hidra", "list", "-v"]).unwrap();
        match cli.command {
            Commands::List { json, verbose } => {
                assert!(!json);
                assert!(verbose);
            }
        }
    }
}
