//! Runs UCI chess engines as child processes and parses what they print.
//!
//! ```no_run
//! use cest_uci::{Command, Engine, Limit, Position, Timeouts};
//!
//! let mut engine = Engine::start(&Command::new("stockfish"), Timeouts::default())?;
//! engine.set_option("Threads", "1")?;
//! engine.new_game()?;
//! let search = engine.search(&Position::startpos(), Limit::Nodes(100_000))?;
//! println!("{:?} {:?}", search.best, search.last(1).and_then(|i| i.score));
//! # Ok::<(), cest_uci::Error>(())
//! ```

mod engine;
mod parse;

pub use engine::{Command, Engine, Error, Limit, Position, Search, Timeouts};
pub use parse::{
    Bound, Info, OptionKind, Score, UciOption, Wdl, parse_bestmove, parse_info, parse_option,
};
