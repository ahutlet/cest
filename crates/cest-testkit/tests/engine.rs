use std::time::Duration;

use cest_uci::{Bound, Command, Engine, Error, Limit, OptionKind, Position, Score, Timeouts};

fn fake(args: &[&str]) -> Command {
    Command::new(env!("CARGO_BIN_EXE_fake-engine")).args(args.iter().copied())
}

fn short() -> Timeouts {
    Timeouts {
        startup: Duration::from_secs(10),
        search: Duration::from_millis(300),
        stop: Duration::from_millis(300),
    }
}

fn start(args: &[&str]) -> Engine {
    Engine::start(&fake(args), short()).expect("fake engine starts")
}

#[test]
fn handshake_reads_id_and_options() {
    let engine = start(&[]);
    assert_eq!(engine.name(), Some("Fake Engine 1.0"));
    assert_eq!(engine.author(), Some("cest"));
    assert_eq!(engine.options().len(), 5);
    let overhead = engine.option("move overhead").expect("case is ignored");
    assert_eq!(overhead.name, "Move Overhead");
    assert_eq!(overhead.kind, OptionKind::Spin);
}

#[test]
fn search_returns_move_and_last_score() {
    let mut engine = start(&[]);
    engine.set_option("Threads", "1").unwrap();
    engine.new_game().unwrap();
    let search = engine
        .search(&Position::startpos(), Limit::Nodes(5000))
        .unwrap();
    assert_eq!(search.best.as_deref(), Some("d2d4"));
    assert_eq!(search.ponder.as_deref(), Some("d7d5"));
    assert_eq!(search.info.len(), 4);
    let last = search.last(1).unwrap();
    assert_eq!(last.bound, Bound::Exact);
    assert_eq!(last.pv, ["d2d4", "d7d5"]);
    assert!(matches!(last.score, Some(Score::Cp(_))));
    assert_eq!(search.nodes(), Some(5000));
}

#[test]
fn crlf_line_endings() {
    let mut engine = start(&["--crlf"]);
    assert_eq!(engine.name(), Some("Fake Engine 1.0"));
    let search = engine
        .search(&Position::startpos(), Limit::Depth(2))
        .unwrap();
    assert_eq!(search.best.as_deref(), Some("d2d4"));
}

#[test]
fn same_search_twice_repeats_unless_it_drifts() {
    let position = Position::from_fen("8/8/8/8/8/8/8/K6k w - - 0 1");
    let mut steady = start(&[]);
    let a = steady.search(&position, Limit::Nodes(800)).unwrap();
    let b = steady.search(&position, Limit::Nodes(800)).unwrap();
    assert_eq!(a.nodes(), b.nodes());

    let mut drifting = start(&["--drift"]);
    let a = drifting.search(&position, Limit::Nodes(800)).unwrap();
    let b = drifting.search(&position, Limit::Nodes(800)).unwrap();
    assert_ne!(a.nodes(), b.nodes());
}

#[test]
fn unknown_option_is_refused() {
    let mut engine = start(&[]);
    assert!(matches!(
        engine.set_option("SyzygyPath", "/tb"),
        Err(Error::UnknownOption(name)) if name == "SyzygyPath"
    ));
}

#[test]
fn timed_out_search_is_stopped_and_engine_stays_usable() {
    let mut engine = start(&["--hang"]);
    let result = engine.search(&Position::startpos(), Limit::Nodes(1000));
    assert!(matches!(
        result,
        Err(Error::Timeout {
            waiting_for: "bestmove"
        })
    ));
    engine
        .ready()
        .expect("engine answered stop and is still running");
}

#[test]
fn engine_that_ignores_stop_is_killed() {
    let mut engine = start(&["--deaf"]);
    let result = engine.search(&Position::startpos(), Limit::Nodes(1000));
    assert!(matches!(result, Err(Error::Timeout { .. })));
    assert!(matches!(engine.ready(), Err(Error::Exited { .. })));
}

#[test]
fn crash_reports_status_and_stderr() {
    let mut engine = start(&["--crash"]);
    match engine.search(&Position::startpos(), Limit::Nodes(1000)) {
        Err(Error::Exited { status, stderr }) => {
            assert_eq!(status.and_then(|s| s.code()), Some(3));
            assert_eq!(stderr, ["fake engine: crashing as asked"]);
            let shown = Error::Exited { status, stderr }.to_string();
            assert!(
                shown.ends_with("it last wrote to stderr: fake engine: crashing as asked"),
                "{shown}"
            );
        }
        other => panic!("expected Exited, got {other:?}"),
    }
}

#[test]
fn missing_program_is_a_spawn_error() {
    let result = Engine::start(&Command::new("./no-such-engine"), short());
    assert!(matches!(result, Err(Error::Spawn { .. })));
}
