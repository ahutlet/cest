# cest-uci

Runs UCI chess engines as child processes and parses what they print. It is
part of [CEST](https://github.com/ahutlet/cest), the Chess Engine Similarity
Toolkit, and can be used on its own.

```rust
use cest_uci::{Command, Engine, Limit, Position, Timeouts};

let mut engine = Engine::start(&Command::new("stockfish"), Timeouts::default())?;
engine.set_option("Threads", "1")?;
engine.new_game()?;
let search = engine.search(&Position::startpos(), Limit::Nodes(100_000))?;
println!("{:?} {:?}", search.best, search.last(1).and_then(|i| i.score));
```

A search that runs past its timeout is sent `stop`, and an engine that still
does not answer is killed. When an engine exits, the error carries its exit
status and the last lines it wrote to stderr. Output that is not UTF-8 or
that ends lines with `\r\n` is accepted.

No dependencies. MIT licence.
