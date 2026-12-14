#![forbid(unsafe_code)]

use clap::{Args, Parser, Subcommand};
use micontrol_linux::{profile, sysfs::Sysfs};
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
        Command::Profile(ProfileArgs { action: None }) => profile::read(&sysfs)?,
        Command::Profile(ProfileArgs {
            action: Some(ProfileAction::Set { name }),
        }) => profile::set(&sysfs, &name)?,
    };

    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}
