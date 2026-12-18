# CEST

Chess Engine Similarity Toolkit. CEST runs UCI chess engines on the same
positions under the same conditions and measures how alike their play is.

It is early. Every step below works, and a first validation run on 23
open-source engines is described under [Validation](#validation).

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
family = "stockfish"

[[engine]]
name = "my-engine"
command = "../my-engine/target/release/my-engine"
dir = "../my-engine"
options = { EvalFile = "nets/latest.nnue", "Move Overhead" = 0 }
family = "my-engine"
```

| Field | Meaning |
|---|---|
| `command` | A program on PATH, or a path relative to the engines file |
| `args` | Command line arguments |
| `dir` | Working directory |
| `options` | UCI options, set in the order given |
| `family` | Code lineage. Pairs from different families are the unrelated pairs the baseline is fitted on; engines without one are measured but left out of the fit |
| `files` | Files hashed to identify the engine (default: the program) |
| `restart` | Start a new process for every search, for engines whose results depend on earlier searches |
| `node_scale` | Multiplies node limits, for engines such as MCTS engines whose nodes are worth far more |

Only `name` and `command` are required. Threads is set to 1 and Hash to 16
unless `options` sets them.

Searches are limited by nodes, not time. A node limit gives the same
search on any machine and under any load, and it treats a slow build (such
as WASM) the same as a fast one. Strength still differs between engines at
the same node count; the analysis measures it rather than assuming it.

## Commands

### cest check

```sh
cest check [engines.toml] [--engine NAME]... [--nodes 100000]
```

Starts each engine and searches four positions twice at a fixed node count.
For each engine it prints the files and their SHA-256, the id the engine
gives, the options set, its speed, how far it went over the node limit,
whether every best move was legal, and whether the two passes gave the same
moves, scores and node counts. Measurements need engines that repeat, so
this is the first thing to run on a new engine.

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

### cest suite extract

```sh
curl -sL https://database.lichess.org/standard/lichess_db_standard_rated_2019-01.pgn.zst \
  | zstd -dc | cest suite extract --count 20000 --min-elo 2000 > candidates.jsonl
```

Reads PGN and writes candidate positions as JSON lines, one per game by
default, from rated standard games between players at or above
`--min-elo`. A position qualifies when the side to move is not in check,
the last move was not a capture, more than seven pieces are left and there
are at least two legal moves. It stops after `--count` positions, so a
large database file only downloads as far as needed.

### cest suite puzzles

```sh
curl -sL https://database.lichess.org/lichess_db_puzzle.csv.zst \
  | zstd -dc | cest suite puzzles --count 8000 --min-rating 2300 > puzzles.jsonl
```

Takes candidates from the Lichess puzzle database: the position after the
opponent's first move, where the solver has to find the answer. Puzzles
are a good source of trap positions, since most have one move far better
than the rest. The puzzle's own answer is kept as `puzzle_move`, but the
suite is labelled by the panel like any other candidates. Like `extract`,
it stops after `--count` positions.

### cest run

```sh
cest run --engines engines.toml --positions suite.jsonl --out runs/field \
  --nodes 16000,64000,256000 [--multipv 1] [--where set=trap] [--workers 8]
```

Searches every position with every engine at each limit (`--nodes` or
`--depth`), running one engine per worker, and appends one JSON line per
search to `results.jsonl` in the run directory. Each line holds the best
move, the final score of each MultiPV line, and the main line at the end of
every iteration. `manifest.json` records the version of CEST, the SHA-256
of the positions file and of every engine's files, and the options set.
Running the same command again does only the searches still missing, and
refuses if the positions, limits or an engine's files have changed.

### cest suite select

```sh
cest run --positions candidates.jsonl --out runs/panel --nodes 300000 --multipv 2 \
  -e sf-19 -e berserk-14 -e reckless-0.9
cest suite select --positions candidates.jsonl --panel runs/panel > suite.jsonl
```

Sorts candidates using a panel of engines searched with MultiPV 2. A taste
position is one where every panel engine's two best moves are within 20
centipawns and the position is roughly level, so the choice between them
says something about the engine. A trap position is one where the panel
agrees on a best move that every panel engine puts at least 100 centipawns
ahead of the next. `--late-nodes 20000` keeps only trap positions that at
least one panel engine (`--late-count`) settled on after 20,000 nodes or
more, so that engines searching less get some of them wrong; without that,
most trap positions are solved by every engine and say little. A share of each set is marked `holdout` so that results
can be checked on positions nothing was tuned on.

### cest suite variants

```sh
cest suite variants --suite suite.jsonl > variants.jsonl
```

Takes taste positions and writes edited copies for the evaluation probes:
the position mirrored left to right, the colours swapped, a piece moved to
an empty neighbouring square, or a pawn removed. Each copy names its base
position and the edit.

### cest analyze

```sh
cest run --positions suite.jsonl --out runs/field --nodes 16000,64000,256000
cest run --positions variants.jsonl --out runs/eval --depth 1
cest analyze --suite suite.jsonl --field runs/field --variants variants.jsonl --eval runs/eval \
  --json analysis.json --html report.html
```

Measures every pair of engines in the field run and writes the results as
JSON and as a single HTML page with no outside files. For each pair:

- Taste: how often the two engines choose the same move on taste positions.
- Shared mistakes: on trap positions both engines get wrong, how often they
  choose the same wrong move.
- Identical searches: how often both searches were the same, move for
  move and node for node, which happens with the same code and net.
- Evaluation: the rank correlation of depth-1 scores on base positions, and
  the correlation of how those scores change under the edits.
- Tactics: the rank correlation of the depths at which both engines found
  trap solutions.
- WDL: for equal scores and material, how often both engines report the
  same win, draw and loss figures. Copied WDL models match exactly.
- Options: the overlap of the two engines' UCI option names.
- Search profile: the distance between the engines' branching factors by
  depth.

Taste, shared mistakes and the evaluation figures are also compared with
the value expected for two unrelated engines with the same general
tendencies. That tendency is each engine's crowd agreement: the share of
taste positions on which it plays the move most other engines play. The
expected value for a pair is fitted on two terms: the chance that two
independent engines both follow the crowd, c_a × c_b, and that neither
does, (1 - c_a)(1 - c_b). Two engines that each follow the crowd agree with
each other often without sharing anything, and the fit takes that out. In validation this baseline
separated known relatives from unrelated pairs far better than trap
accuracy did. The
expectation is a least squares fit on pairs from different families; the
report gives each pair's excess over it and that excess in units of the
fit's residual spread (z). Intervals are 95% bootstrap intervals over
positions. The report also draws a neighbour-joining tree on taste
disagreement less what strength explains, with bootstrap support for each
group, and lists the shared mistakes of the most similar pairs with links
to the positions.

`--field` can be given more than once to combine runs made with the same
node limits, for example one per set of positions or per machine. `--skip`
leaves an engine out entirely, as if it had not been run.

The analysis uses positions not held out by default (`--split main`);
`--split holdout` repeats it on the held-out ones. `--blind key.json`
replaces engine names with codes in the output, hides ids, families and
file hashes, and writes which code is which engine to `key.json`, so the
results can be read before anyone knows which engine is which.

## Validation

The first full run (December 2026, Apple M4) used 23 open-source engines:

- Stockfish 15, 15.1, 16, 16.1, 17, 17.1, 18 and 19, and ShashChess 43, a
  declared Stockfish fork
- Berserk 14, Caissa 2.0, Coda 0.9.5, Halogen 16.8.1, Incipit 0.7.0, Monty
  (development build), PlentyChess 8.0.0, Reckless 0.9.0, Stash 37,
  Stormphrax 8.0.0 and Viridithas 20
- IronRook 1.2.1 and two variants with known relationships: the same engine
  with an older net, and the same net with eight search margins changed by
  20 to 30 %

Taste positions (2,005) came from rated Lichess games between players
rated 2000 or more; trap positions (1,025) came from Lichess puzzles rated
2300 or more that at least one panel engine solved late. Stockfish 19,
Berserk 14 and Reckless 0.9 labelled both, and a fifth of each set was held
out. Every engine searched every position at 12,000, 40,000 and 128,000
nodes. The figures below are z at 40,000 nodes:

| Pair | Relationship | Taste | Eval | Eval change | WDL match |
|---|---|---|---|---|---|
| IronRook / retuned | same net, search margins changed | 9.4 | 3.9 | 3.2 | 89 % |
| Stockfish 19 / ShashChess 43 | declared fork, same net | 5.6 | 2.8 | 2.7 | 63 % |
| Stockfish 17 / 17.1 | consecutive releases | 4.7 | 3.9 | 3.1 | 13 % |
| IronRook / older net | same search, different net | 4.2 | 2.9 | 3.1 | 86 % |
| Stockfish 16 / 16.1 | consecutive releases | 2.9 | 2.9 | 2.1 | 8 % |
| Stockfish 18 / 19 | consecutive releases | 1.3 | 1.2 | 1.6 | 8 % |
| Coda / Stockfish 19 | separate code, both trained on Lc0 data | 1.9 | -0.2 | -0.7 | n/a |
| 214 unrelated pairs, 95th percentile / maximum | | 1.8 / 2.9 | 1.7 / 2.6 | 1.7 / 3.0 | max 7 % |

WDL match is the share of equal (score, material) readings that gave the
same win, draw and loss figures; Stockfish refits its WDL model with most
releases, so different releases rarely match exactly.

What it showed:

- Engines sharing a net, or sharing code, stand well clear of unrelated
  pairs on taste. Shared search code with a different net (IronRook with
  its older net) shows on all three channels and in the WDL match.
- Consecutive Stockfish releases with new nets come close to the unrelated
  range: most of an engine's move choices come from its net.
- Shared training data raises taste agreement a little (Coda and
  Stockfish), but not the evaluation figures.
- Shared mistakes did not separate relatives on these positions (relatives
  0.7 to 1.3, unrelated pairs up to 3.7): when two engines miss a hard
  puzzle, most choose the same tempting move. The figure is reported but
  not relied on.
- With trap accuracy as the baseline instead of crowd agreement, the same
  relatives scored 0.5 to 3.9 on taste; crowd agreement is the default for
  that reason.
- The single-threaded WASM build of Stockfish 19 matched the native build,
  move for move and node for node, on all 300 positions checked.

The report, every figure, the engine list with SHA-256 hashes and the
positions are attached to the
[0.2.0 release](https://github.com/ahutlet/cest/releases/tag/v0.2.0) as
`cest-validation-2026-12.tar.gz`.

Clover, Seer, Koivisto and BrainLearn were left out because their current
releases would not build or run on Apple silicon. Running them on an x86
machine and combining the runs with `--field` would add them.

## Browser engines

`wasm/uci-worker.mjs` runs an engine built for a browser Web Worker
(usually Emscripten output, a `.js` script with a `.wasm` module) as an
ordinary UCI engine under Node:

```toml
[[engine]]
name = "stockfish-19-wasm"
command = "node"
args = ["wasm/uci-worker.mjs", "/path/to/stockfish-19-single.js"]
files = ["/path/to/stockfish-19-single.js", "/path/to/stockfish-19-single.wasm"]
```

The script runs in a separate V8 context that looks like a worker, and the
module is read from the local file next to it. Builds that need threads are
not supported. On 30 positions at 50,000 nodes, the single-threaded WASM
build of Stockfish 19 from npm gave the same best moves, node counts and
iterations as the native build, so a WASM build measured at fixed nodes
stands in for its native build.

## Layout

The `cest` program is in `src/`. `crates/cest-uci` is a separate library
for running engines: the UCI handshake, options, searches, timeouts and
crashes, and parsing `info` lines. It can be used on its own. The PGN
reader and SAN parser in `src/` are this project's own, on top of
[cozy-chess](https://crates.io/crates/cozy-chess) for move generation.
`wasm/` holds the worker wrapper.

## How this was built

CEST is written with AI coding agents, mostly Anthropic's Claude (Claude
Code). I direct the work and decide what counts as a result. Because of
that, every statistic is computed in this repository (`src/stats.rs`,
`src/tree.rs`, `src/analyze.rs`), with tests, rather than in a library, so
the method can be read and checked.

## Licence

MIT. See [LICENSE](LICENSE).
