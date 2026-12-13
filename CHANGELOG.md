# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [0.5.0] - 2026-12-13

### Added
- **Write to save**: the planner builds the factory for you. With the game closed, it backs up
  the save, demolishes the old buildings for their full refund, buys the planned upgrades and
  places the new layout with every crane filter, drone, sorter and machine setting. The rest of
  the file stays byte for byte as the game wrote it. **Undo last write** restores the backup
  (`--write-save`, `--restore-backup`).
- **Buy first**: upgrades are planned together with the factory. The planner tries the next
  levels of your upgrades and buys those that leave a better factory for the same coins, for
  example a drone load level instead of a few more machines. Only upgrades that change numbers
  are bought, never ones that unlock something (`--no-upgrades` to turn it off).
- **Roadmap** (Max coins): the upgrades and factory sizes to save for next, in order, with the
  time each takes at your income.
- With a tight budget, plans may leave drones off the cranes when the machines for all their
  loads would not fit, instead of choosing a smaller factory.

### Changed
- Drone flights are calibrated to the game: two planner-built factories run in the game showed
  that flights take 1.75 times the straight path. The calculated drone rate was about 1.6 times
  too high before. With the rates the game measured, the planner's simulation matched the
  game's income to within 0.5 % and 2.3 %.

## [0.4.0] - 2026-12-10

### Added
- Drone speed and drone load upgrades count. Without a rate measured in your save, the planner
  calculates one from a drone's flight, load and unloading time instead of the game's flat
  default of 0.08 loads/s, which ignores both upgrades. Measured rates are scaled when you plan
  with more upgrades. Flight distance and depth can be set under Constraints
  (`--drone-distance`, `--drone-depth`).
- Refinery suggestion: the planner adds refineries one at a time while your drums last and the
  simulated factory gets better, and shows what each number brings. Enter the drums per hour you
  can supply, or let it calculate them from your upgrades (`--refineries auto`,
  `--drums-per-hour`).

### Changed
- More layout variations, tried on all processor cores. Larger plans fit more often and combined
  goals solve faster.
- A layout slightly over budget is arranged again to fit instead of being dropped.

### Fixed
- "Next upgrades" credited upgrades with income that only came from ignoring the budget.
- Refineries counted as supplied automatically with nothing filling the drums.

## [0.3.0] - 2026-12-10

### Added
- **Combine** objective: several goals in one factory. Give selling, catching finds, filling the
  tool forge, assembled parts and scrap throughput each a priority (off, low, normal, high,
  always), or use a preset. The result shows how much of its best value each goal reaches.
  On the command line: `--mix "finds=always,forge=normal,coins=high"`.
- The tool forge can be fed from the middle of a line and from lines that supply assembly
  plants, so one factory can often deliver every part of a stage.
- Printers can start with the part the forge needs and switch to a better-selling one when the
  stage is full. The plan says when to switch.
- Hovering a printer, assembly plant or refinery shows what to set it to.

### Changed
- Plans that feed the forge are compared by their income after the stage is full. The income
  while it fills is shown separately.
- More layout variations are tried, so larger plans find room more often.

### Fixed
- The time to fill a forge stage was too long when the stage filled during the simulation.
- Upgrade paybacks compared a measured plan with a calculated one when the best plan did not fit.

## [0.2.1] - 2026-12-10

### Changed
- Game data updated to the game's 10 December 2026 build (Steam build 27268601): the tool
  forge's lower part counts, the new robot upgrade and changed upgrade texts.

### Fixed
- A tool forge stage that already received more parts than it needs after the game update
  now counts as ready, as in the game, instead of as still collecting.

## [0.2.0] - 2026-12-09

### Added
- Planning with every factory machine you own: 3D printers, assembly plants (a bank fed by
  splitter rows on both sides), vaults, refineries and the tool forge.
- New objectives: catch finds, most assembled parts, and fill the tool forge's current stage.
- Goals: keep finds in vaults sized for a number of hours, assembly off / auto / a fixed
  recipe, feed the tool forge, and run refineries for granulate or fuel.
- Find model from the game's spawn tables: finds and USB sticks per crane-hour for the rows
  your cranes reach, and how long the vaults last before they fill.
- The simulation now models finds, vault storage, the assembly plant, refinery output and
  the tool forge's acceptance rules for its current stage.
- Guide tab (and `--guide`) for your progress: product chains with values and cycle times,
  print and assembly recipes, refinery output, find rates, vault capacity, the tool forge's
  current needs and building prices. Locked content never appears.
- Goal tiles in the GUI: finds caught per hour, vault full time, parts assembled, forge
  stage time and refinery drums per hour.

### Changed
- Explanations cover the assembly bank, vaults, forge taps and refineries; lines that feed a
  machine no longer read as "sold".
- Crossing validation only checks the directions a neighbour actually feeds.

## [0.1.0] - 2026-12-09

First public release.

### Added
- Exact port of the game's factory simulation: belts, splitters, sorters, mergers,
  machines, sellers, cranes (with filters) and crane drones, stepped like the game.
- Spoiler-safe progression: the unlock graph is rebuilt from the game data, and only owned
  content plus optional next-step unlocks are ever shown or planned with.
- Save import: upgrade levels, coins, price level, placed buildings and the crane and drone
  rates the game measured, including each crane's recent drone loads.
- Solver with three objectives (max coins, max scrap, best ROI) and budget, machine-count,
  crane-count and keep-cranes constraints. Every candidate is laid out on the real deck and
  measured in the simulation.
- Explanations: machine ratios per chain, the next bottleneck and the visible upgrade with
  the fastest payback.
- Current-factory analysis with per-building load and backlog.
- Desktop GUI with a zoomable blueprint of the deck, animated belts and load colours.
- Command-line mode with an ASCII map and JSON blueprint export.

[0.5.0]: https://github.com/JannickDEV/lost-bitcoin-planner/releases/tag/v0.5.0
[0.4.0]: https://github.com/JannickDEV/lost-bitcoin-planner/releases/tag/v0.4.0
[0.3.0]: https://github.com/JannickDEV/lost-bitcoin-planner/releases/tag/v0.3.0
[0.2.1]: https://github.com/JannickDEV/lost-bitcoin-planner/releases/tag/v0.2.1
[0.2.0]: https://github.com/JannickDEV/lost-bitcoin-planner/releases/tag/v0.2.0
[0.1.0]: https://github.com/JannickDEV/lost-bitcoin-planner/releases/tag/v0.1.0
