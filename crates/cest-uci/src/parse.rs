use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Score {
    Cp(i32),
    /// Moves to mate; negative when the side to move is being mated.
    Mate(i32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bound {
    #[default]
    Exact,
    Lower,
    Upper,
}

/// Win, draw and loss chances in permille, from the side to move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wdl {
    pub win: u32,
    pub draw: u32,
    pub loss: u32,
}

/// One `info` line. Fields the engine did not send are `None` or empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub depth: Option<u32>,
    pub seldepth: Option<u32>,
    pub multipv: Option<u32>,
    pub score: Option<Score>,
    pub bound: Bound,
    pub wdl: Option<Wdl>,
    pub nodes: Option<u64>,
    pub nps: Option<u64>,
    pub time_ms: Option<u64>,
    pub hashfull: Option<u32>,
    pub tbhits: Option<u64>,
    pub pv: Vec<String>,
    pub string: Option<String>,
}

const INFO_KEYS: &[&str] = &[
    "depth",
    "seldepth",
    "time",
    "nodes",
    "pv",
    "multipv",
    "score",
    "wdl",
    "currmove",
    "currmovenumber",
    "hashfull",
    "nps",
    "tbhits",
    "sbhits",
    "cpuload",
    "string",
    "refutation",
    "currline",
];

fn next<T: FromStr>(words: &mut dyn Iterator<Item = &str>) -> Option<T> {
    words.next()?.parse().ok()
}

/// Parses what follows `info`. Unknown keys and malformed values are skipped.
pub fn parse_info(rest: &str) -> Info {
    let mut info = Info::default();
    let mut words = rest.split_ascii_whitespace().peekable();
    while let Some(key) = words.next() {
        match key {
            "depth" => info.depth = next(&mut words),
            "seldepth" => info.seldepth = next(&mut words),
            "multipv" => info.multipv = next(&mut words),
            "nodes" => info.nodes = next(&mut words),
            "nps" => info.nps = next(&mut words),
            "time" => info.time_ms = next(&mut words),
            "hashfull" => info.hashfull = next(&mut words),
            "tbhits" => info.tbhits = next(&mut words),
            "score" => {
                while let Some(&word) = words.peek() {
                    match word {
                        "cp" | "mate" => {
                            words.next();
                            let value = next(&mut words);
                            info.score = match word {
                                "cp" => value.map(Score::Cp),
                                _ => value.map(Score::Mate),
                            };
                        }
                        "lowerbound" => {
                            words.next();
                            info.bound = Bound::Lower;
                        }
                        "upperbound" => {
                            words.next();
                            info.bound = Bound::Upper;
                        }
                        _ => break,
                    }
                }
            }
            "wdl" => {
                if let (Some(win), Some(draw), Some(loss)) =
                    (next(&mut words), next(&mut words), next(&mut words))
                {
                    info.wdl = Some(Wdl { win, draw, loss });
                }
            }
            "pv" => {
                while let Some(&word) = words.peek() {
                    if INFO_KEYS.contains(&word) {
                        break;
                    }
                    info.pv.push(word.to_string());
                    words.next();
                }
            }
            "string" => {
                info.string = Some(words.by_ref().collect::<Vec<_>>().join(" "));
            }
            _ => {}
        }
    }
    info
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptionKind {
    Check,
    Spin,
    Combo,
    Button,
    String,
    Other(String),
}

/// An option the engine declared during the handshake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UciOption {
    pub name: String,
    pub kind: OptionKind,
    pub default: Option<String>,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub vars: Vec<String>,
}

/// Parses what follows `option`. Names and values may contain spaces.
pub fn parse_option(rest: &str) -> Option<UciOption> {
    let mut fields: Vec<(&str, Vec<&str>)> = Vec::new();
    for word in rest.split_ascii_whitespace() {
        match word {
            "name" | "type" | "default" | "min" | "max" | "var" => fields.push((word, Vec::new())),
            _ => fields.last_mut()?.1.push(word),
        }
    }
    let value = |key: &str| {
        fields
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, words)| words.join(" "))
    };
    let name = value("name").filter(|n| !n.is_empty())?;
    let kind = match value("type")?.as_str() {
        "check" => OptionKind::Check,
        "spin" => OptionKind::Spin,
        "combo" => OptionKind::Combo,
        "button" => OptionKind::Button,
        "string" => OptionKind::String,
        other => OptionKind::Other(other.to_string()),
    };
    let default = value("default").map(|d| if d == "<empty>" { String::new() } else { d });
    Some(UciOption {
        name,
        kind,
        default,
        min: value("min").and_then(|v| v.parse().ok()),
        max: value("max").and_then(|v| v.parse().ok()),
        vars: fields
            .iter()
            .filter(|(k, _)| *k == "var")
            .map(|(_, words)| words.join(" "))
            .collect(),
    })
}

/// Parses what follows `bestmove`. `(none)` and `0000` mean no legal move.
pub fn parse_bestmove(rest: &str) -> (Option<String>, Option<String>) {
    let mut words = rest.split_ascii_whitespace();
    let best = words
        .next()
        .filter(|m| *m != "(none)" && *m != "0000")
        .map(str::to_string);
    let ponder = match words.next() {
        Some("ponder") => words.next().map(str::to_string),
        _ => None,
    };
    (best, ponder)
}

/// Splits off the first word, for dispatching on a line's command.
pub(crate) fn split_word(line: &str) -> (&str, &str) {
    let line = line.trim();
    match line.find(|c: char| c.is_ascii_whitespace()) {
        Some(i) => (&line[..i], line[i..].trim_start()),
        None => (line, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_info_line() {
        let info = parse_info(
            "depth 24 seldepth 33 multipv 1 score cp 31 wdl 87 875 38 nodes 1234567 \
             nps 1050000 hashfull 412 tbhits 0 time 1175 pv e2e4 e7e5 g1f3",
        );
        assert_eq!(info.depth, Some(24));
        assert_eq!(info.seldepth, Some(33));
        assert_eq!(info.multipv, Some(1));
        assert_eq!(info.score, Some(Score::Cp(31)));
        assert_eq!(info.bound, Bound::Exact);
        assert_eq!(
            info.wdl,
            Some(Wdl {
                win: 87,
                draw: 875,
                loss: 38
            })
        );
        assert_eq!(info.nodes, Some(1_234_567));
        assert_eq!(info.nps, Some(1_050_000));
        assert_eq!(info.hashfull, Some(412));
        assert_eq!(info.tbhits, Some(0));
        assert_eq!(info.time_ms, Some(1175));
        assert_eq!(info.pv, ["e2e4", "e7e5", "g1f3"]);
    }

    #[test]
    fn mate_score_with_bound() {
        let info = parse_info("depth 5 score mate -3 upperbound nodes 10 pv a1a2");
        assert_eq!(info.score, Some(Score::Mate(-3)));
        assert_eq!(info.bound, Bound::Upper);
        assert_eq!(info.nodes, Some(10));
        assert_eq!(info.pv, ["a1a2"]);
    }

    #[test]
    fn pv_stops_at_next_key() {
        let info = parse_info("score cp -5 pv d2d4 d7d5 nodes 99");
        assert_eq!(info.pv, ["d2d4", "d7d5"]);
        assert_eq!(info.nodes, Some(99));
    }

    #[test]
    fn currmove_line_has_no_score() {
        let info = parse_info("depth 10 currmove e2e4 currmovenumber 1");
        assert_eq!(info.depth, Some(10));
        assert_eq!(info.score, None);
        assert!(info.pv.is_empty());
    }

    #[test]
    fn string_takes_the_rest() {
        let info = parse_info("string NNUE evaluation using nn-1111cefa1111.nnue  enabled");
        assert_eq!(
            info.string.as_deref(),
            Some("NNUE evaluation using nn-1111cefa1111.nnue enabled")
        );
    }

    #[test]
    fn spin_option_with_spaces_in_name() {
        let opt = parse_option("name Move Overhead type spin default 10 min 0 max 5000").unwrap();
        assert_eq!(opt.name, "Move Overhead");
        assert_eq!(opt.kind, OptionKind::Spin);
        assert_eq!(opt.default.as_deref(), Some("10"));
        assert_eq!((opt.min, opt.max), (Some(0), Some(5000)));
    }

    #[test]
    fn empty_string_defaults() {
        let opt = parse_option("name Debug Log File type string default <empty>").unwrap();
        assert_eq!(opt.default.as_deref(), Some(""));
        let opt = parse_option("name EvalFile type string default").unwrap();
        assert_eq!(opt.default.as_deref(), Some(""));
    }

    #[test]
    fn combo_and_button() {
        let opt = parse_option(
            "name Style type combo default Normal var Solid var Normal var Very Risky",
        )
        .unwrap();
        assert_eq!(opt.kind, OptionKind::Combo);
        assert_eq!(opt.vars, ["Solid", "Normal", "Very Risky"]);
        let opt = parse_option("name Clear Hash type button").unwrap();
        assert_eq!(opt.kind, OptionKind::Button);
        assert_eq!(opt.default, None);
    }

    #[test]
    fn option_without_name_or_type() {
        assert_eq!(parse_option("type spin default 1"), None);
        assert_eq!(parse_option("name Hash"), None);
        assert_eq!(parse_option("garbage name Hash type spin"), None);
    }

    #[test]
    fn bestmove_forms() {
        assert_eq!(
            parse_bestmove("e2e4 ponder e7e5"),
            (Some("e2e4".into()), Some("e7e5".into()))
        );
        assert_eq!(parse_bestmove("g1f3"), (Some("g1f3".into()), None));
        assert_eq!(parse_bestmove("(none)"), (None, None));
        assert_eq!(parse_bestmove("0000"), (None, None));
    }

    #[test]
    fn split_first_word() {
        assert_eq!(
            split_word("  id name Fake Engine "),
            ("id", "name Fake Engine")
        );
        assert_eq!(split_word("uciok"), ("uciok", ""));
    }
}
