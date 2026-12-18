use std::fmt::Display;
use std::path::PathBuf;
use std::time::Duration;

use cest_uci::{Limit, Position, Score, Search, Timeouts};
use cozy_chess::Board;

use crate::Result;
use crate::config::{self, EngineSpec};

#[derive(clap::Args)]
pub struct Args {
    /// Engines file
    #[arg(default_value = "engines.toml")]
    engines: PathBuf,
    /// Check only this engine; can be given more than once
    #[arg(short = 'e', long = "engine", value_name = "NAME")]
    only: Vec<String>,
    /// Node limit for each search
    #[arg(long, default_value_t = 100_000)]
    nodes: u64,
}

/// The start position and three from the Chess Programming Wiki's perft page.
const POSITIONS: [(&str, &str); 4] = [
    (
        "start",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    ),
    (
        "kiwipete",
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    ),
    ("endgame", "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1"),
    (
        "promotion",
        "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
    ),
];

/// What has to match between the two passes.
#[derive(PartialEq)]
struct Outcome {
    best: Option<String>,
    score: Option<Score>,
    nodes: Option<u64>,
}

impl Outcome {
    fn of(search: &Search) -> Self {
        Outcome {
            best: search.best.clone(),
            score: search.last(1).and_then(|i| i.score),
            nodes: search.nodes(),
        }
    }
}

/// Returns false when an engine could not be checked or played an illegal move.
pub fn run(args: &Args) -> Result<bool> {
    let mut engines = config::load(&args.engines)?;
    if let Some(name) = args
        .only
        .iter()
        .find(|n| !engines.iter().any(|e| &e.name == *n))
    {
        return Err(format!("no engine named {name:?} in {}", args.engines.display()).into());
    }
    if !args.only.is_empty() {
        engines.retain(|e| args.only.contains(&e.name));
    }

    let mut all_passed = true;
    for (i, spec) in engines.iter().enumerate() {
        if i > 0 {
            println!();
        }
        println!("{}", spec.name);
        match check(spec, args.nodes) {
            Ok(passed) => all_passed &= passed,
            Err(e) => {
                field("failed", e);
                all_passed = false;
            }
        }
    }
    Ok(all_passed)
}

fn check(spec: &EngineSpec, nodes: u64) -> Result<bool> {
    for (file, sha) in spec.identity()? {
        field("file", file.display());
        field("sha256", sha);
    }

    let (mut engine, set) = spec.start(Timeouts::default(), &[])?;
    field(
        "id",
        match (engine.name(), engine.author()) {
            (Some(name), Some(author)) => format!("{name}, by {author}"),
            (Some(name), None) => name.to_string(),
            _ => "none given".to_string(),
        },
    );
    let set = if set.is_empty() {
        "none".to_string()
    } else {
        set.join(", ")
    };
    field(
        "options",
        format!("{} declared, set {set}", engine.options().len()),
    );

    let mut passes: [Vec<Outcome>; 2] = Default::default();
    let mut illegal = Vec::new();
    let (mut total_nodes, mut total_time, mut most) = (0, Duration::ZERO, None);
    for pass in &mut passes {
        for (name, fen) in POSITIONS {
            if spec.restart {
                engine = spec.start(Timeouts::default(), &[])?.0;
            }
            engine.new_game()?;
            let search =
                engine.search(&Position::from_fen(fen), Limit::Nodes(spec.scaled(nodes)))?;
            if !is_legal(fen, search.best.as_deref()) {
                illegal.push(format!(
                    "{name} {}",
                    search.best.as_deref().unwrap_or("(none)")
                ));
            }
            total_nodes += search.nodes().unwrap_or(0);
            total_time += search.elapsed;
            most = most.max(search.nodes());
            pass.push(Outcome::of(&search));
        }
    }

    let searches = passes[0].len() + passes[1].len();
    match most {
        Some(most) => {
            let knps = total_nodes as f64 / total_time.as_secs_f64().max(1e-9) / 1000.0;
            let nodes = spec.scaled(nodes);
            field(
                "speed",
                format!("{searches} searches of {nodes} nodes at {knps:.0} knps"),
            );
            field(
                "nodes",
                if most <= nodes {
                    format!("never over the limit (most reported: {most})")
                } else {
                    let over = (most - nodes) as f64 / nodes as f64 * 100.0;
                    format!("up to {over:.1}% over the limit (most reported: {most})")
                },
            );
        }
        None => field("nodes", "not reported"),
    }

    illegal.sort();
    illegal.dedup();
    if illegal.is_empty() {
        field("legal", "every best move was legal");
    } else {
        field("legal", format!("no: {}", illegal.join(", ")));
    }

    let differed: Vec<&str> = POSITIONS
        .iter()
        .zip(passes[0].iter().zip(&passes[1]))
        .filter(|(_, (a, b))| a != b)
        .map(|((name, _), _)| *name)
        .collect();
    if differed.is_empty() {
        field(
            "repeatable",
            "yes, both passes gave the same moves, scores and node counts",
        );
    } else {
        field(
            "repeatable",
            format!("no, these differed between passes: {}", differed.join(", ")),
        );
    }
    Ok(illegal.is_empty())
}

fn field(label: &str, value: impl Display) {
    println!("  {label:<11} {value}");
}

fn is_legal(fen: &str, best: Option<&str>) -> bool {
    let (Ok(board), Some(best)) = (fen.parse::<Board>(), best) else {
        return false;
    };
    cozy_chess::util::parse_uci_move(&board, best).is_ok_and(|mv| board.is_legal(mv))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_parse() {
        for (name, fen) in POSITIONS {
            assert!(fen.parse::<Board>().is_ok(), "{name}");
        }
    }

    #[test]
    fn legality() {
        let start = POSITIONS[0].1;
        assert!(is_legal(start, Some("e2e4")));
        assert!(!is_legal(start, Some("e2e5")));
        assert!(!is_legal(start, None));
        let kiwipete = POSITIONS[1].1;
        assert!(
            is_legal(kiwipete, Some("e1g1")),
            "standard castling notation"
        );
        assert!(is_legal(kiwipete, Some("e1c1")));
    }
}
