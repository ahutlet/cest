use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use cest_uci::{Bound, Search};
use serde::{Deserialize, Serialize};

use crate::Result;

/// A score from the side to move: `{"cp": 31}` or `{"mate": -3}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Score {
    Cp(i32),
    Mate(i32),
}

impl From<cest_uci::Score> for Score {
    fn from(s: cest_uci::Score) -> Self {
        match s {
            cest_uci::Score::Cp(cp) => Score::Cp(cp),
            cest_uci::Score::Mate(m) => Score::Mate(m),
        }
    }
}

impl Score {
    /// Centipawns, with mates as +-100000 less the distance, so that
    /// scores order the way an engine means them.
    pub fn ordinal(self) -> i64 {
        match self {
            Score::Cp(cp) => cp as i64,
            Score::Mate(m) if m > 0 => 100_000 - m as i64,
            Score::Mate(m) => -100_000 - m as i64,
        }
    }
}

/// One MultiPV line as the engine last reported it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    #[serde(rename = "move")]
    pub mv: String,
    pub score: Score,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wdl: Option<[u32; 3]>,
}

/// The main line at the end of one completed iteration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Iteration {
    pub depth: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seldepth: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<u64>,
    #[serde(rename = "move")]
    pub mv: String,
    pub score: Score,
}

/// One search: an engine, a limit and a position. One line of results.jsonl.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub engine: String,
    pub limit: String,
    pub id: String,
    pub best: Option<String>,
    pub lines: Vec<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<u64>,
    pub iterations: Vec<Iteration>,
    pub ms: u64,
}

impl Record {
    pub fn new(engine: &str, limit: &str, id: &str, search: &Search, multipv: u32) -> Self {
        let lines = (1..=multipv)
            .filter_map(|k| search.last(k))
            .filter_map(|info| {
                Some(Line {
                    mv: info.pv.first()?.clone(),
                    score: info.score?.into(),
                    bound: bound_name(info.bound),
                    depth: info.depth,
                    wdl: info.wdl.map(|w| [w.win, w.draw, w.loss]),
                })
            })
            .collect();
        let mut by_depth = BTreeMap::new();
        for info in &search.info {
            let main = info.multipv.unwrap_or(1) == 1 && info.bound == Bound::Exact;
            if let (true, Some(depth), Some(score), Some(mv)) =
                (main, info.depth, info.score, info.pv.first())
            {
                by_depth.insert(
                    depth,
                    Iteration {
                        depth,
                        seldepth: info.seldepth,
                        nodes: info.nodes,
                        mv: mv.clone(),
                        score: score.into(),
                    },
                );
            }
        }
        Record {
            engine: engine.to_string(),
            limit: limit.to_string(),
            id: id.to_string(),
            best: search.best.clone(),
            lines,
            nodes: search.nodes(),
            iterations: by_depth.into_values().collect(),
            ms: search.elapsed.as_millis() as u64,
        }
    }
}

fn bound_name(bound: Bound) -> Option<String> {
    match bound {
        Bound::Exact => None,
        Bound::Lower => Some("lower".into()),
        Bound::Upper => Some("upper".into()),
    }
}

pub fn results_path(run: &Path) -> PathBuf {
    run.join("results.jsonl")
}

/// Reads every record of a run.
pub fn load(run: &Path) -> Result<Vec<Record>> {
    let mut records = Vec::new();
    for_each(run, |r| records.push(r))?;
    Ok(records)
}

/// Calls `f` with each record of a run in turn, without holding them all.
/// A cut-off last line (from a run stopped while writing) is skipped.
pub fn for_each(run: &Path, mut f: impl FnMut(Record)) -> Result<()> {
    let path = results_path(run);
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", path.display()).into()),
    };
    let mut lines = BufReader::new(file).lines().enumerate().peekable();
    while let Some((n, line)) = lines.next() {
        let line = line?;
        match serde_json::from_str(&line) {
            Ok(r) => f(r),
            Err(_) if lines.peek().is_none() => {}
            Err(e) => return Err(format!("{} line {}: {e}", path.display(), n + 1).into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cest_uci::parse_info;
    use std::time::Duration;

    #[test]
    fn record_from_search() {
        let search = Search {
            best: Some("e2e4".into()),
            ponder: None,
            info: [
                "depth 1 multipv 1 score cp 20 nodes 30 pv d2d4",
                "depth 1 multipv 2 score cp 10 nodes 30 pv e2e4",
                "depth 2 multipv 1 score cp 35 lowerbound nodes 90 pv e2e4",
                "depth 2 multipv 1 score cp 31 nodes 120 pv e2e4 e7e5",
                "depth 2 multipv 2 score mate -3 nodes 120 pv a2a3",
            ]
            .map(parse_info)
            .to_vec(),
            elapsed: Duration::from_millis(7),
        };
        let r = Record::new("x", "nodes 100", "id1", &search, 2);
        assert_eq!(r.lines.len(), 2);
        assert_eq!(r.lines[0].mv, "e2e4");
        assert_eq!(r.lines[1].score, Score::Mate(-3));
        assert_eq!(r.iterations.len(), 2);
        assert_eq!(
            (r.iterations[0].mv.as_str(), r.iterations[1].nodes),
            ("d2d4", Some(120))
        );
        assert_eq!(r.nodes, Some(120));
        let json = serde_json::to_string(&r).unwrap();
        assert!(json.contains(r#""score":{"mate":-3}"#), "{json}");
        assert_eq!(serde_json::from_str::<Record>(&json).unwrap(), r);
    }

    #[test]
    fn mates_order_around_centipawns() {
        let mut scores = [
            Score::Mate(-2),
            Score::Cp(900),
            Score::Mate(3),
            Score::Mate(1),
            Score::Mate(-5),
        ];
        scores.sort_by_key(|s| s.ordinal());
        assert_eq!(
            scores,
            [
                Score::Mate(-2),
                Score::Mate(-5),
                Score::Cp(900),
                Score::Mate(3),
                Score::Mate(1)
            ]
        );
    }
}
