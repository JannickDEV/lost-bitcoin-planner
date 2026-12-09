# Contributing

Thanks for helping! Bug reports, accuracy reports (planner vs. in-game numbers) and pull
requests are all welcome.

## Ground rules

- **No spoilers.** The planner must never show content the player has not reached. Anything
  that prints, draws or exports names has to go through the progression filter
  (`Progression::visible_upgrades` / the solver's inputs). `tests/planner.rs` checks this;
  add a case if you add a new output.
- **No guessed formulas.** Game rules in `src/sim` and `src/data` are ports of the game's
  code. If you change one, say in the pull request where the behaviour comes from.
- **Read-only.** Nothing may write to the game's install folder or modify a save.
- Please keep spoilers out of issue and pull request titles too.

## Development

```powershell
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
cargo run --release              # GUI
cargo run --release -- --cli     # terminal
```

Tests run the full solver and simulation, so prefer `--release` when iterating.

## Pull requests

- One topic per pull request, with a short description of what changed and how you tested it.
- Add a `CHANGELOG.md` entry under an `Unreleased` heading for user-visible changes.
