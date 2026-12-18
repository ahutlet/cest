mod check;
mod config;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Chess Engine Similarity Toolkit
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start each engine, run fixed-node searches twice and report whether the results repeat
    Check(check::Args),
}

/// Exits with 0 when every engine passed, 1 when one did not, and 2 when
/// the arguments or the engines file are wrong.
fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match &cli.command {
        Command::Check(args) => check::run(args),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("cest: {e}");
            ExitCode::from(2)
        }
    }
}
