# CEST

Chess Engine Similarity Toolkit. CEST runs UCI chess engines on the same
positions under the same conditions and measures how alike their play is.

It is early. Only `cest check` exists so far; the measurements below are
being built in that order.

## Why another similarity tester

The similarity testers from around 2010 compared best moves on a fixed set
of positions. That worked for engines with hand-written evaluations. With
NNUE engines a plain move match mostly measures strength: two strong engines
agree because both find the best move. Shared training data and shared
search ideas raise the match further without any shared code.

CEST is planned around those problems. It will measure:

- Shared mistakes: on positions with one clearly best move, how often two
  engines that both miss it choose the same wrong move. Agreeing on the
  right move says little; agreeing on the same wrong one says more.
- Similarity beyond strength: the agreement expected from strength alone is
  fitted on pairs of engines known to be unrelated, and what a pair shows
  above that is reported with bootstrap error bars.
- Evaluation and search separately: scores, and how scores change under
  small edits to a position, apart from node counts by depth and the depth
  at which tactics are found. A shared net and shared search code leave
  different traces.
- Results that rerun exactly: fixed-node searches on one thread with a
  fresh hash, and a SHA-256 of every binary, so anyone can repeat a run and
  get the same numbers.

CEST reports measurements and leaves the conclusions to the reader.

## Build

```sh
cargo build --release
```

The program is `target/release/cest`.

## Engines file

Engines are listed in a TOML file, `engines.toml` by default. See
[engines.example.toml](engines.example.toml).

```toml
[[engine]]
name = "stockfish-17"
command = "stockfish"

[[engine]]
name = "my-engine"
command = "../my-engine/target/release/my-engine"
dir = "../my-engine"
options = { EvalFile = "nets/latest.nnue", "Move Overhead" = 0 }
```

`command` is a program on PATH or a path relative to the engines file.
`args`, `dir` (the working directory) and `options` are optional. Threads is
set to 1 and Hash to 16 unless `options` sets them.

## cest check

```sh
cest check [engines.toml] [--engine NAME]... [--nodes 100000]
```

Starts each engine and searches four positions twice at a fixed node count.
For each engine it prints the file and its SHA-256, the id the engine gives,
the options set, its speed, how far it went over the node limit, whether
every best move was legal, and whether the two passes gave the same moves,
scores and node counts. Measurements need engines that repeat, so this is
the first thing to run on a new engine.

```
ironrook
  file        ../ironrook/target/release/ironrook
  sha256      fe22b5d560c3420b405572210612a254a3850b1da3e22d6cf40102f04c1135d1
  id          IronRook 1.2.1, by the IronRook authors
  options     19 declared, set Threads=1, Hash=16
  speed       8 searches of 100000 nodes at 1620 knps
  nodes       never over the limit (most reported: 99271)
  legal       every best move was legal
  repeatable  yes, both passes gave the same moves, scores and node counts
```

It exits with 1 if an engine fails to run or plays an illegal move, and 2 if
the arguments or the engines file are wrong.

## Layout

The `cest` program is in `src/`. `crates/cest-uci` is a separate library
for running engines: the UCI handshake, options, searches, timeouts and
crashes, and parsing `info` lines. It can be used on its own.

## How this was built

CEST is written with AI coding agents, mostly Anthropic's Claude (Claude
Code). I direct the work and decide what counts as a result. Because of
that, every statistic is computed in this repository, with tests, rather
than in a library, so the method can be read and checked.

## Licence

MIT. See [LICENSE](LICENSE).
