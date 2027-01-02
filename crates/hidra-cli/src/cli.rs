use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};
use hidra_core::capabilities::{LightingEffect, ProfileMode};

#[derive(Debug, Parser)]
#[command(
    name = "hidra",
    about = "Lightweight peripheral configurator and HID inspector"
)]
pub(crate) struct Cli {
    #[arg(
        long,
        global = true,
        help = "Bypass hidrad and access HID devices directly"
    )]
    pub(crate) direct: bool,
    #[command(subcommand)]
    pub(crate) command: Commands,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Commands {
    #[command(about = "List connected HID and read-only non-HID devices")]
    List {
        #[arg(long, help = "Output devices as JSON")]
        json: bool,
        #[arg(
            short,
            long,
            help = "Show protocol version, slot, device path, and diagnostic notes"
        )]
        verbose: bool,
    },
    #[command(about = "Inspect capabilities and read-only telemetry for a device")]
    Inspect {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, help = "Output device inspection as JSON")]
        json: bool,
    },
    #[command(about = "Configure device DPI")]
    Dpi {
        #[command(subcommand)]
        command: DpiCommands,
    },
    #[command(about = "Configure device polling rate")]
    Rate {
        #[command(subcommand)]
        command: RateCommands,
    },
    #[command(about = "Manage onboard and host profiles")]
    Profile {
        #[command(subcommand)]
        command: ProfileCommands,
    },
    #[command(about = "Inspect and remap device buttons")]
    Button {
        #[command(subcommand)]
        command: ButtonCommands,
    },
    #[command(about = "Configure device lighting")]
    Lighting {
        #[command(subcommand)]
        command: LightingCommands,
    },
    #[command(about = "Manage saved configuration backups")]
    Config {
        #[command(subcommand)]
        command: ConfigCommands,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum DpiCommands {
    #[command(about = "Set active sensor DPI")]
    Set {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(help = "Target DPI value")]
        dpi: u16,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum RateCommands {
    #[command(about = "Set polling rate in Hz")]
    Set {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(help = "Polling rate in Hz")]
        hz: u16,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum CliProfileMode {
    Onboard,
    Host,
}

impl From<CliProfileMode> for ProfileMode {
    fn from(mode: CliProfileMode) -> Self {
        match mode {
            CliProfileMode::Onboard => ProfileMode::Onboard,
            CliProfileMode::Host => ProfileMode::Host,
        }
    }
}

#[derive(Debug, Subcommand)]
pub(crate) enum ProfileCommands {
    #[command(about = "Switch active onboard profile slot")]
    Switch {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(help = "1-based profile slot number")]
        slot: u8,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Switch between onboard and host profile mode")]
    Mode {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(value_enum, help = "Target profile mode")]
        mode: CliProfileMode,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Overwrite an onboard memory profile slot with current runtime settings")]
    Save {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(
            long,
            help = "1-based onboard profile slot to overwrite (defaults to active slot)"
        )]
        slot: Option<u8>,
        #[arg(
            long,
            value_name = "LIST",
            help = "Comma-separated DPI stage values (e.g. 400,800,1600,3200,off)"
        )]
        dpi_slots: Option<String>,
        #[arg(long, value_name = "N", help = "1-based default DPI stage index")]
        default_dpi_slot: Option<u8>,
        #[arg(
            long,
            value_name = "N",
            help = "1-based switched/DPI-shift stage index"
        )]
        switched_dpi_slot: Option<u8>,
        #[arg(short, long, help = "Skip interactive confirmation prompt")]
        yes: bool,
        #[arg(long, help = "Output save report as JSON")]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ButtonCommands {
    #[command(about = "List device buttons and current remappings")]
    List {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, help = "Output button list as JSON")]
        json: bool,
    },
    #[command(about = "Remap a button to another control")]
    Map {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(help = "Source button name or CID (hex/decimal)")]
        from: String,
        #[arg(help = "Target button name or CID (hex/decimal)")]
        to: String,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Reset a button to its default action")]
    Reset {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(help = "Button name or CID (hex/decimal)")]
        button: String,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum CliLightingEffect {
    Static,
    Breathing,
    Wave,
    Spectrum,
    Reactive,
}

impl From<CliLightingEffect> for LightingEffect {
    fn from(effect: CliLightingEffect) -> Self {
        match effect {
            CliLightingEffect::Static => LightingEffect::Static,
            CliLightingEffect::Breathing => LightingEffect::Breathing,
            CliLightingEffect::Wave => LightingEffect::Wave,
            CliLightingEffect::Spectrum => LightingEffect::Spectrum,
            CliLightingEffect::Reactive => LightingEffect::Reactive,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum CliToggle {
    On,
    Off,
}

impl CliToggle {
    pub(crate) fn is_enabled(self) -> bool {
        matches!(self, CliToggle::On)
    }
}

#[derive(Debug, Subcommand)]
pub(crate) enum LightingCommands {
    #[command(about = "Show current device lighting state")]
    Get {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, help = "Output lighting state as JSON")]
        json: bool,
    },
    #[command(about = "Turn device lighting on")]
    On {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Turn device lighting off")]
    Off {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(
            long,
            value_name = "N",
            help = "Target zone index (defaults to all zones)"
        )]
        zone: Option<u8>,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Configure lighting effect, color, brightness, and speed")]
    Set {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, value_enum, help = "Lighting effect")]
        effect: CliLightingEffect,
        #[arg(
            long,
            value_name = "N",
            help = "Target zone index (defaults to all zones)"
        )]
        zone: Option<u8>,
        #[arg(long, value_name = "HEX", help = "Primary RGB color as #RRGGBB")]
        color: Option<String>,
        #[arg(long, value_name = "HEX", help = "Secondary RGB color as #RRGGBB")]
        secondary_color: Option<String>,
        #[arg(
            long,
            value_name = "PCT",
            value_parser = clap::value_parser!(u8).range(5..=100),
            help = "Brightness percentage (5-100)"
        )]
        brightness: Option<u8>,
        #[arg(
            long,
            value_name = "PCT",
            value_parser = clap::value_parser!(u8).range(10..=100),
            help = "Animation speed percentage (10-100)"
        )]
        speed: Option<u8>,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Enable or disable lighting sleep on idle")]
    SleepOnIdle {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(value_enum, help = "Turn sleep on idle on or off")]
        state: CliToggle,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ConfigCommands {
    #[command(about = "List saved configuration backups for a device")]
    Backups {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, help = "Output backup list as JSON")]
        json: bool,
    },
    #[command(about = "Restore a device configuration from a saved backup")]
    Restore {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(
            long,
            value_name = "PATH",
            conflicts_with = "baseline",
            help = "Path to a specific backup file (defaults to latest)"
        )]
        backup: Option<PathBuf>,
        #[arg(
            long,
            conflicts_with = "backup",
            help = "Restore the original baseline backup captured before the first HIDra write"
        )]
        baseline: bool,
        #[arg(long, help = "Output restore report as JSON")]
        json: bool,
    },
}
