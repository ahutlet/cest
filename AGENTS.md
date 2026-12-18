# AGENTS.md

Guidance for coding agents working in this repository (Claude Code reads it
through CLAUDE.md).

CEST (Chess Engine Similarity Toolkit) runs UCI chess engines on the same
positions under the same conditions and measures how alike their play is.
It is a Cargo workspace:

- `src/`: the `cest` command line program (the root package).
- `crates/cest-uci`: runs an engine as a child process, speaks UCI, parses
  its output. No dependencies.
- `crates/cest-testkit`: `fake-engine`, a scriptable UCI engine with no chess
  in it, and the process tests that drive it. Not published.
- `wasm/uci-worker.mjs`: runs a browser (Web Worker) engine build as a UCI
  engine under Node.

## Commands

```sh
cargo build --release
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings   # as CI runs it
cargo fmt --all --check                                 # as CI runs it
./target/release/cest check engines.toml
```

## Rules

- No engine binaries, nets or other engine files in the repository. Engines
  are listed in an engines file kept outside it, or in `engines.toml` at the
  top level, which git ignores.
- Measurements must rerun exactly: fixed nodes, one thread, a fresh hash,
  and the SHA-256 of every binary recorded. Anything that makes a result
  depend on timing or machine load needs a stated reason.
- Statistics are implemented here, with tests, not taken from a crate.
- A new dependency needs a reason. `cest-uci` stays dependency-free.
- The output reports measurements. It does not call engines clones or
  derivatives.

## Writing

The README, comments, commit messages and program output are read by other
engine authors. Write plainly:

- Short sentences that say what a thing does. No marketing words, no
  catchphrases, no emoji.
- No em dashes. Use a colon, a comma, parentheses or a new sentence.
- No bold lead-ins on list items.
- Say a thing once. No closing summary that repeats a section.
- Comments explain why, not what the next line does. Most code needs none.
- Examples in docs are real output, not made up.
- Canadian spelling: colour, behaviour, licence (the noun).

## Releases

Bump the version in `Cargo.toml` (`[workspace.package]` and the `cest-uci`
entry in `[workspace.dependencies]`), commit, and push a tag `vX.Y.Z`.
`.github/workflows/release.yml` builds Linux (static), Windows and macOS
binaries and attaches them to a draft release; write its notes, then
publish it. Publish the crates with `cargo publish -p cest-uci`, then
`cargo publish -p cest`.

## Commits

- Subject `Area: what changed`, e.g. `UCI: kill an engine that ignores stop`;
  a short body when the change needs more explaining.
- No trailers (Co-authored-by, Signed-off-by, "generated with" notes): how
  the project uses AI is described once, in the README.
