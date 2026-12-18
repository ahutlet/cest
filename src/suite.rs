use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::PathBuf;

use cozy_chess::Board;
use serde_json::json;

use crate::Result;
use crate::pgn;
use crate::positions::{self, Entry};
use crate::record::{self, Record, Score};
use crate::rng::Rng;
use crate::san::parse_san;
use crate::variants;

#[derive(clap::Args)]
pub struct ExtractArgs {
    /// PGN file to read, or - for standard input
    #[arg(default_value = "-")]
    pgn: PathBuf,
    /// Stop after this many positions
    #[arg(long, default_value_t = 20_000)]
    count: usize,
    /// Positions to take from each game
    #[arg(long, default_value_t = 1)]
    per_game: usize,
    /// Lowest rating either player may have
    #[arg(long, default_value_t = 2000)]
    min_elo: u32,
    /// Shortest base time, in seconds
    #[arg(long, default_value_t = 180)]
    min_base: u32,
    /// Earliest ply to take a position from
    #[arg(long, default_value_t = 16)]
    min_ply: usize,
    #[arg(long, default_value_t = 1)]
    seed: u64,
}

/// Writes candidate positions from rated standard games as JSON lines on
/// standard output. A position qualifies when the side to move is not in
/// check, the last move was not a capture (so no recapture is pending),
/// more than seven pieces are left (no tablebase positions) and there are
/// at least two legal moves.
pub fn extract(args: &ExtractArgs) -> Result<()> {
    let input: Box<dyn BufRead> = if args.pgn.as_os_str() == "-" {
        Box::new(BufReader::new(io::stdin().lock()))
    } else {
        let file = File::open(&args.pgn).map_err(|e| format!("{}: {e}", args.pgn.display()))?;
        Box::new(BufReader::new(file))
    };
    let mut out = BufWriter::new(io::stdout().lock());
    let mut rng = Rng::new(args.seed);
    let mut seen = HashSet::new();
    let (mut games, mut used) = (0usize, 0usize);

    for game in pgn::Reader::new(input) {
        let game = game?;
        games += 1;
        if !qualifies(&game, args) {
            continue;
        }
        let Some(boards) = replay(&game.moves) else {
            continue;
        };
        let mut plies: Vec<usize> = (args.min_ply..boards.len().saturating_sub(2))
            .filter(|&ply| candidate(&boards[ply], &boards[ply - 1]))
            .collect();
        rng.shuffle(&mut plies);
        let mut took = false;
        for &ply in plies.iter().take(args.per_game) {
            let mut entry = Entry::new(boards[ply].to_string());
            if !seen.insert(entry.id.clone()) {
                continue;
            }
            entry
                .fields
                .insert("source".into(), json!(game.tag("Site").unwrap_or("")));
            entry.fields.insert("ply".into(), json!(ply));
            match positions::write_line(&mut out, &entry) {
                Err(e) if is_broken_pipe(&*e) => return Ok(()),
                r => r?,
            }
            took = true;
            if seen.len() == args.count {
                out.flush()?;
                eprintln!("{} positions from {used} of {games} games", seen.len());
                return Ok(());
            }
        }
        used += usize::from(took);
    }
    out.flush()?;
    eprintln!(
        "{} positions from {used} of {games} games (input ended)",
        seen.len()
    );
    Ok(())
}

fn qualifies(game: &pgn::Game, args: &ExtractArgs) -> bool {
    let rated = game.tag("Event").is_some_and(|e| e.starts_with("Rated"));
    let standard = game.tag("Variant").is_none_or(|v| v == "Standard");
    let elo = |tag| {
        game.tag(tag)
            .and_then(|e| e.parse::<u32>().ok())
            .unwrap_or(0)
    };
    let base = game
        .tag("TimeControl")
        .and_then(|tc| tc.split('+').next())
        .and_then(|b| b.parse::<u32>().ok())
        .unwrap_or(0);
    rated
        && standard
        && game.tag("FEN").is_none()
        && elo("WhiteElo") >= args.min_elo
        && elo("BlackElo") >= args.min_elo
        && base >= args.min_base
}

/// The board before each move and after the last, or `None` if a move
/// does not parse.
fn replay(moves: &[String]) -> Option<Vec<Board>> {
    let mut board = Board::default();
    let mut boards = vec![board.clone()];
    for san in moves {
        board.play_unchecked(parse_san(&board, san)?);
        boards.push(board.clone());
    }
    Some(boards)
}

fn candidate(board: &Board, before: &Board) -> bool {
    board.occupied().len() == before.occupied().len() && playable(board)
}

/// Not in check, more than seven pieces (no tablebase positions) and at
/// least two legal moves.
fn playable(board: &Board) -> bool {
    let mut moves = 0;
    board.generate_moves(|m| {
        moves += m.len();
        moves >= 2
    });
    board.checkers().is_empty() && board.occupied().len() > 7 && moves >= 2
}

fn is_broken_pipe(e: &(dyn std::error::Error + 'static)) -> bool {
    e.downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
        || e.downcast_ref::<serde_json::Error>()
            .and_then(|e| e.io_error_kind())
            .is_some_and(|k| k == io::ErrorKind::BrokenPipe)
}

#[derive(clap::Args)]
pub struct SelectArgs {
    /// Candidate positions
    #[arg(long)]
    positions: PathBuf,
    /// Run directory with the panel's MultiPV 2 searches
    #[arg(long)]
    panel: PathBuf,
    /// Taste: every panel engine's two best moves within this many centipawns
    #[arg(long, default_value_t = 20)]
    taste_gap: i64,
    /// Taste: every panel engine's best score within this many centipawns of 0
    #[arg(long, default_value_t = 150)]
    taste_score: i64,
    /// Trap: the panel agrees on the best move, which every engine puts this far ahead
    #[arg(long, default_value_t = 100)]
    trap_gap: i64,
    /// Trap: every panel engine's best score within this many centipawns of 0
    #[arg(long, default_value_t = 600)]
    trap_score: i64,
    /// Most taste positions to keep
    #[arg(long, default_value_t = 3000)]
    taste: usize,
    /// Most trap positions to keep
    #[arg(long, default_value_t = 3000)]
    trap: usize,
    /// Share of each set marked as held out
    #[arg(long, default_value_t = 0.2)]
    holdout: f64,
    /// Trap: keep only positions that --late-count panel engines settled on
    /// after more than this many nodes (or never), so that some engines miss them
    #[arg(long, value_name = "NODES")]
    late_nodes: Option<u64>,
    /// Trap: how many panel engines must have settled late
    #[arg(long, default_value_t = 1)]
    late_count: usize,
    #[arg(long, default_value_t = 1)]
    seed: u64,
}

/// Sorts candidates into taste positions (several moves about as good) and
/// trap positions (one move clearly best), going by a panel of engines, and
/// writes the suite as JSON lines on standard output. Positions where any
/// panel line is a mate are left out.
pub fn select(args: &SelectArgs) -> Result<()> {
    let records = record::load(&args.panel)?;
    let panel: BTreeSet<&str> = records.iter().map(|r| r.engine.as_str()).collect();
    if panel.is_empty() {
        return Err(format!("{} holds no results", args.panel.display()).into());
    }
    let mut by_id: HashMap<&str, Vec<&Record>> = HashMap::new();
    for r in &records {
        by_id.entry(r.id.as_str()).or_default().push(r);
    }

    let mut taste = Vec::new();
    let mut trap = Vec::new();
    for entry in positions::load(&args.positions)? {
        let Some(found) = by_id.get(entry.id.as_str()) else {
            continue;
        };
        if found.len() != panel.len() {
            continue;
        }
        let mut views = Vec::new();
        for r in found {
            let [a, b, ..] = r.lines.as_slice() else {
                break;
            };
            if matches!(a.score, Score::Mate(_)) || matches!(b.score, Score::Mate(_)) {
                break;
            }
            views.push((
                a.mv.as_str(),
                a.score.ordinal(),
                a.score.ordinal() - b.score.ordinal(),
            ));
        }
        if views.len() != panel.len() {
            continue;
        }
        let all = |f: &dyn Fn(&(&str, i64, i64)) -> bool| views.iter().all(f);
        let mut entry = entry;
        if all(&|&(_, s, gap)| gap <= args.taste_gap && s.abs() <= args.taste_score) {
            taste.push(entry);
        } else if all(&|&(mv, s, gap)| {
            mv == views[0].0 && gap >= args.trap_gap && s.abs() <= args.trap_score
        }) {
            let best = views[0].0;
            let late = found
                .iter()
                .filter(|r| match (settled_at(r, best), args.late_nodes) {
                    (Some(at), Some(limit)) => at > limit,
                    (None, _) => true,
                    (Some(_), None) => false,
                })
                .count();
            if args.late_nodes.is_some() && late < args.late_count {
                continue;
            }
            let gap = views.iter().map(|v| v.2).min().unwrap_or(0);
            entry.fields.insert("best".into(), json!(best));
            entry.fields.insert("gap".into(), json!(gap));
            if args.late_nodes.is_some() {
                entry.fields.insert("late".into(), json!(late));
            }
            trap.push(entry);
        }
    }

    let mut rng = Rng::new(args.seed);
    let mut out = BufWriter::new(io::stdout().lock());
    for (name, mut set, keep) in [("taste", taste, args.taste), ("trap", trap, args.trap)] {
        let found = set.len();
        rng.shuffle(&mut set);
        set.truncate(keep);
        set.sort_by(|a, b| a.id.cmp(&b.id));
        for mut entry in set.iter().cloned() {
            let held = u64::from_str_radix(&entry.id[..8], 16).unwrap_or(0) % 1000;
            entry.fields.insert("set".into(), json!(name));
            entry.fields.insert(
                "holdout".into(),
                json!((held as f64) < args.holdout * 1000.0),
            );
            positions::write_line(&mut out, &entry)?;
        }
        eprintln!("{name}: {found} found, {} kept", set.len());
    }
    out.flush()?;
    Ok(())
}

/// Nodes searched when an engine settled on `best` for good: the first
/// iteration of the final run with `best` as the main move. `None` if it
/// never did.
fn settled_at(r: &Record, best: &str) -> Option<u64> {
    if r.best.as_deref() != Some(best) {
        return None;
    }
    let first = r
        .iterations
        .iter()
        .rev()
        .take_while(|it| it.mv == best)
        .last()?;
    Some(first.nodes.unwrap_or(0))
}

#[derive(clap::Args)]
pub struct PuzzlesArgs {
    /// Lichess puzzle database (CSV), or - for standard input
    #[arg(default_value = "-")]
    csv: PathBuf,
    /// Stop after this many positions
    #[arg(long, default_value_t = 10_000)]
    count: usize,
    /// Lowest puzzle rating
    #[arg(long, default_value_t = 2300)]
    min_rating: u32,
    /// Fewest plays, so that the rating has settled
    #[arg(long, default_value_t = 200)]
    min_plays: u32,
}

/// Writes positions from the Lichess puzzle database as candidates: the
/// position after the opponent's first move, where the solver has to find
/// the puzzle's answer. The answer is kept as `puzzle_move`, but suites are
/// still labelled by the panel like any other candidates. Positions in
/// check, with seven pieces or fewer, or with one legal move are skipped.
pub fn puzzles(args: &PuzzlesArgs) -> Result<()> {
    let input: Box<dyn BufRead> = if args.csv.as_os_str() == "-" {
        Box::new(BufReader::new(io::stdin().lock()))
    } else {
        let file = File::open(&args.csv).map_err(|e| format!("{}: {e}", args.csv.display()))?;
        Box::new(BufReader::new(file))
    };
    let mut out = BufWriter::new(io::stdout().lock());
    let mut seen = HashSet::new();
    let mut read = 0usize;
    for line in input.lines() {
        let line = line?;
        read += 1;
        // PuzzleId,FEN,Moves,Rating,RatingDeviation,Popularity,NbPlays,Themes,GameUrl,OpeningTags
        let f: Vec<&str> = line.split(',').collect();
        let (Some(id), Some(fen), Some(moves), Some(rating), Some(plays)) =
            (f.first(), f.get(1), f.get(2), f.get(3), f.get(6))
        else {
            continue;
        };
        let (Ok(rating), Ok(plays)) = (rating.parse::<u32>(), plays.parse::<u32>()) else {
            continue;
        };
        if rating < args.min_rating || plays < args.min_plays {
            continue;
        }
        let mut moves = moves.split(' ');
        let (Some(first), Some(answer)) = (moves.next(), moves.next()) else {
            continue;
        };
        let Ok(mut board) = fen.parse::<Board>() else {
            continue;
        };
        let Ok(mv) = cozy_chess::util::parse_uci_move(&board, first) else {
            continue;
        };
        if board.try_play(mv).is_err() || !playable(&board) {
            continue;
        }
        let mut entry = Entry::new(board.to_string());
        if !seen.insert(entry.id.clone()) {
            continue;
        }
        entry.fields.insert(
            "source".into(),
            json!(format!("https://lichess.org/training/{id}")),
        );
        entry.fields.insert("rating".into(), json!(rating));
        entry.fields.insert("puzzle_move".into(), json!(answer));
        match positions::write_line(&mut out, &entry) {
            Err(e) if is_broken_pipe(&*e) => return Ok(()),
            r => r?,
        }
        if seen.len() == args.count {
            break;
        }
    }
    out.flush()?;
    eprintln!("{} positions from {read} puzzle lines", seen.len());
    Ok(())
}

#[derive(clap::Args)]
pub struct VariantsArgs {
    /// Suite to take base positions from (its taste positions that are not held out)
    #[arg(long)]
    suite: PathBuf,
    /// Base positions to use
    #[arg(long, default_value_t = 1000)]
    bases: usize,
    /// Edits per base, besides the mirror and the colour flip
    #[arg(long, default_value_t = 4)]
    edits: usize,
    #[arg(long, default_value_t = 1)]
    seed: u64,
}

/// Writes base positions and edited copies of them as JSON lines on
/// standard output. Each copy names its base in `parent` and the change in
/// `edit`: `mirror`, `flip`, a piece shifted one square or a pawn removed.
pub fn variants(args: &VariantsArgs) -> Result<()> {
    let mut bases: Vec<Entry> = positions::load(&args.suite)?
        .into_iter()
        .filter(|e| {
            e.str_field("set") == Some("taste") && e.field("holdout") == Some(&json!(false))
        })
        .collect();
    let mut rng = Rng::new(args.seed);
    rng.shuffle(&mut bases);
    bases.truncate(args.bases);
    bases.sort_by(|a, b| a.id.cmp(&b.id));

    let mut out = BufWriter::new(io::stdout().lock());
    let mut seen = HashSet::new();
    let mut count = 0;
    for base in &bases {
        let board: Board = base
            .fen
            .parse()
            .map_err(|e| format!("{}: {e:?}", base.id))?;
        let mut copies: Vec<(String, Board)> = variants::edits(&board);
        rng.shuffle(&mut copies);
        copies.truncate(args.edits);
        copies.extend(variants::mirror(&board).map(|b| ("mirror".to_string(), b)));
        copies.extend(variants::flip(&board).map(|b| ("flip".to_string(), b)));

        let mut entry = Entry::new(base.fen.clone());
        entry.fields.insert("set".into(), json!("base"));
        seen.insert(entry.id.clone());
        positions::write_line(&mut out, &entry)?;
        for (edit, copy) in copies {
            let mut v = Entry::new(copy.to_string());
            if !seen.insert(v.id.clone()) {
                continue;
            }
            v.fields.insert("set".into(), json!("variant"));
            v.fields.insert("parent".into(), json!(base.id));
            v.fields.insert("edit".into(), json!(edit));
            positions::write_line(&mut out, &v)?;
            count += 1;
        }
    }
    out.flush()?;
    eprintln!("{} bases, {count} variants", bases.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Iteration, Record, Score};

    fn record(best: &str, its: &[(&str, u64)]) -> Record {
        Record {
            engine: "x".into(),
            limit: "nodes 1".into(),
            id: "p".into(),
            best: Some(best.into()),
            lines: Vec::new(),
            nodes: None,
            iterations: its
                .iter()
                .enumerate()
                .map(|(d, &(mv, nodes))| Iteration {
                    depth: d as u32 + 1,
                    seldepth: None,
                    nodes: Some(nodes),
                    mv: mv.into(),
                    score: Score::Cp(0),
                })
                .collect(),
            ms: 0,
        }
    }

    #[test]
    fn settled_at_the_start_of_the_final_run() {
        let r = record(
            "e2e4",
            &[("e2e4", 10), ("d2d4", 50), ("e2e4", 200), ("e2e4", 900)],
        );
        assert_eq!(settled_at(&r, "e2e4"), Some(200));
        assert_eq!(settled_at(&r, "d2d4"), None, "not the move it played");
        let found_first = record("e2e4", &[("e2e4", 10), ("e2e4", 40)]);
        assert_eq!(settled_at(&found_first, "e2e4"), Some(10));
    }
}
