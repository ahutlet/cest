//! A UCI engine with no chess in it, for testing process handling. Flags:
//!
//! - `--hang`: never answers `go` until `stop`
//! - `--deaf`: never answers `go`, even after `stop`
//! - `--crash`: writes to stderr and exits with status 3 on `go`
//! - `--crlf`: ends lines with `\r\n`
//! - `--drift`: node counts change from one search to the next

use std::io::{self, BufRead, Write};

fn main() {
    let flags: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| flags.iter().any(|f| f == name);
    let eol = if flag("--crlf") { "\r\n" } else { "\n" };
    let mut out = io::stdout().lock();
    let mut say = |line: &str| {
        let _ = write!(out, "{line}{eol}");
        let _ = out.flush();
    };

    say("Fake engine for cest tests");
    let mut position = String::new();
    let mut searches = 0u64;
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { return };
        let mut words = line.split_ascii_whitespace();
        match words.next() {
            Some("uci") => {
                say("id name Fake Engine 1.0");
                say("id author cest");
                say("option name Hash type spin default 16 min 1 max 1024");
                say("option name Threads type spin default 1 min 1 max 64");
                say("option name Move Overhead type spin default 10 min 0 max 5000");
                say("option name Style type combo default Normal var Solid var Normal");
                say("option name Clear Hash type button");
                say("uciok");
            }
            Some("isready") => say("readyok"),
            Some("position") => position = line.clone(),
            Some("go") if flag("--crash") => {
                eprintln!("fake engine: crashing as asked");
                std::process::exit(3);
            }
            Some("go") if flag("--hang") || flag("--deaf") => {}
            Some("stop") if flag("--hang") => say("bestmove a2a3"),
            Some("go") => {
                let limit: u64 = match (words.next(), words.next()) {
                    (Some("nodes"), Some(n)) => n.parse().unwrap_or(1000),
                    _ => 1000,
                };
                let drift = if flag("--drift") { searches } else { 0 };
                searches += 1;
                // Scores depend on the position so that different positions differ.
                let cp = position.len() as i64 % 50 - 25;
                say(&format!(
                    "info depth 1 score cp {cp} nodes {} pv e2e4",
                    limit / 2
                ));
                say("info depth 2 currmove d2d4 currmovenumber 1");
                say(&format!(
                    "info depth 2 seldepth 3 score cp {} lowerbound nodes {} pv d2d4",
                    cp + 3,
                    limit - 1
                ));
                say(&format!(
                    "info depth 2 seldepth 4 score cp {} nodes {} nps 100000 time 5 pv d2d4 d7d5",
                    cp + 2,
                    limit + drift
                ));
                say("bestmove d2d4 ponder d7d5");
            }
            Some("quit") => return,
            _ => {}
        }
    }
}
