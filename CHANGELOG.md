# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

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

[0.1.0]: https://github.com/JannickDEV/lost-bitcoin-planner/releases/tag/v0.1.0
