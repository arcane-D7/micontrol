#![forbid(unsafe_code)]

use clap::{Args, Parser, Subcommand};
use micontrol_linux::{battery, hwmon, profile, report, sysfs::Sysfs};
use std::{error::Error, process};

#[derive(Debug, Parser)]
#[command(
    name = "micontrol-linux",
    version,
    about = "Minimal MiControl Linux probe"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Profile(ProfileArgs),
    Fans,
    Temps,
    Battery(BatteryArgs),
    Probe,
}

#[derive(Debug, Args)]
struct ProfileArgs {
    #[command(subcommand)]
    action: Option<ProfileAction>,
}

#[derive(Debug, Subcommand)]
enum ProfileAction {
    Set { name: String },
}

#[derive(Debug, Args)]
struct BatteryArgs {
    #[command(subcommand)]
    action: Option<BatteryAction>,
}

#[derive(Debug, Subcommand)]
enum BatteryAction {
    Limit { percent: u16 },
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();
    let sysfs = Sysfs::from_env();
    let report = match cli.command {
        Command::Profile(ProfileArgs { action: None }) => {
            serde_json::to_value(profile::read(&sysfs)?)?
        }
        Command::Profile(ProfileArgs {
            action: Some(ProfileAction::Set { name }),
        }) => serde_json::to_value(profile::set(&sysfs, &name)?)?,
        Command::Fans => serde_json::to_value(hwmon::fans(&sysfs)?)?,
        Command::Temps => serde_json::to_value(hwmon::temperatures(&sysfs)?)?,
        Command::Battery(BatteryArgs { action: None }) => {
            serde_json::to_value(battery::read(&sysfs)?)?
        }
        Command::Battery(BatteryArgs {
            action: Some(BatteryAction::Limit { percent }),
        }) => serde_json::to_value(battery::set_limit(&sysfs, percent)?)?,
        Command::Probe => serde_json::to_value(report::probe(&sysfs)?)?,
    };

    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}
