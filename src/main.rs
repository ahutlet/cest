mod analyze;
mod check;
mod config;
mod hash;
mod pgn;
mod positions;
mod record;
mod report;
mod rng;
mod run;
mod san;
mod stats;
mod suite;
mod tree;
mod variants;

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
    /// Build position suites
    #[command(subcommand)]
    Suite(SuiteCommand),
    /// Search positions with engines and record the results in a run directory
    Run(run::Args),
    /// Measure how alike the engines of a run are, as JSON and an HTML report
    Analyze(analyze::Args),
}

#[derive(Subcommand)]
enum SuiteCommand {
    /// Take candidate positions from PGN games
    Extract(suite::ExtractArgs),
    /// Take candidate positions from the Lichess puzzle database
    Puzzles(suite::PuzzlesArgs),
    /// Sort candidates into taste and trap positions using a panel run
    Select(suite::SelectArgs),
    /// Make edited copies of taste positions for the evaluation probes
    Variants(suite::VariantsArgs),
}

/// Exits with 0 when every engine passed, 1 when one did not, and 2 when
/// the arguments or the engines file are wrong.
fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match &cli.command {
        Command::Check(args) => check::run(args),
        Command::Suite(SuiteCommand::Extract(args)) => suite::extract(args).map(|()| true),
        Command::Suite(SuiteCommand::Puzzles(args)) => suite::puzzles(args).map(|()| true),
        Command::Suite(SuiteCommand::Select(args)) => suite::select(args).map(|()| true),
        Command::Suite(SuiteCommand::Variants(args)) => suite::variants(args).map(|()| true),
        Command::Run(args) => run::run(args),
        Command::Analyze(args) => analyze::run(args),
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
