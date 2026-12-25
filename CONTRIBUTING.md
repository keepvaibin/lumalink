# Contributing to LumaLink

LumaLink is open source under GPL-3.0-only, with closed contribution: the source is public and keepvaibin maintains it
alone. Pull requests to this repository are not accepted at this time. You may fork it under the GPL-3.0, and a fork
must keep the credit NOTICE asks for.

## Code (for your fork)

```console
cargo test --workspace
cargo clippy --workspace --all-targets
```

- The rules a `.luma` is held to live in Nebula's `crates/luma-validate`, the one library the game runs too. LumaLink
  never has its own copy of a rule.
- Everything LumaLink cannot use is named with the reason. Nothing is dropped silently.
- A path from a mod or an archive never reaches outside its folder.
- Tests make their own small files. No game files or mods are committed.
- Every line LumaLink says exists in the game's 14 languages: a row of `crates/lumalink-core/text/LumaLinkText.tsv`,
  said with `say!`. The build refuses a row that lacks a language or whose placeholders differ; a test refuses an id
  without a row and a row never said.

## Code patches of published mods

A patch maps to the game, never to a mod: no list of a mod's bytes, names or hashes. Where the game keeps a
setting, `SETTINGS` in `crates/lumalink-core/src/known_patches.rs` names the place and how the instruction there is
read, and conversion sets the game's tunable to the value the mod wrote. Any other write is reported by the game
function it touches, under the name the mod's own description gives it.
