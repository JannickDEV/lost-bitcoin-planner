<p align="center">
  <img src="docs/images/banner.png" alt="Lost Bitcoin Factory Planner: spoiler-free optimal factory layouts" width="100%">
</p>

<p align="center">
  <a href="https://github.com/JannickDEV/lost-bitcoin-planner/releases/latest"><b>Download</b></a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#spoiler-protection">Spoiler protection</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#command-line">Command line</a> ·
  <a href="#troubleshooting">Troubleshooting</a> ·
  <a href="https://github.com/JannickDEV/lost-bitcoin-planner/issues/new/choose">Report a bug</a>
</p>

<p align="center">
  <a href="https://github.com/JannickDEV/lost-bitcoin-planner/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/JannickDEV/lost-bitcoin-planner?style=flat-square&labelColor=0d1014&color=f7931a&label=release"></a>
  <a href="https://github.com/JannickDEV/lost-bitcoin-planner/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/JannickDEV/lost-bitcoin-planner/total?style=flat-square&labelColor=0d1014&color=ffc43c&label=downloads"></a>
  <a href="https://github.com/JannickDEV/lost-bitcoin-planner/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/JannickDEV/lost-bitcoin-planner/ci.yml?branch=main&style=flat-square&labelColor=0d1014&label=CI"></a>
  <img alt="Windows 10 and 11, x64" src="https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-7896b4?style=flat-square&labelColor=0d1014&logo=windows11&logoColor=white">
  <br>
  <img alt="Written in Rust" src="https://img.shields.io/badge/Rust-stable-f7931a?style=flat-square&labelColor=0d1014&logo=rust&logoColor=white">
  <img alt="GUI: egui" src="https://img.shields.io/badge/GUI-egui-34c796?style=flat-square&labelColor=0d1014">
  <img alt="Spoiler-safe" src="https://img.shields.io/badge/spoilers-none-34c796?style=flat-square&labelColor=0d1014">
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-96a0af?style=flat-square&labelColor=0d1014"></a>
</p>

<br>

<p align="center">
  <img src="docs/images/screenshot.png" alt="The planner window: settings on the left, the planned factory on a blueprint of the deck in the middle, income, reasoning and next upgrades on the right" width="100%">
  <br>
  <sub>A planned layout for a sample mid-game progress state. The planner only ever shows what that state has unlocked.</sub>
</p>

**Lost Bitcoin Factory Planner** designs the best factory you can build *right now* in
[Lost Bitcoin](https://store.steampowered.com/search/?term=Lost%20Bitcoin). It reads your save,
works out which buildings and upgrades you have, decides which upgrades are worth buying with
your coins, then lays out cranes, machines, belts, splitters and sorters on your deck. Every
candidate is measured with an exact port of the game's own factory simulation, and you get the
measured coins per minute, the build cost and the reason for every choice. One click writes
the finished factory into your save.

It never shows you anything you haven't reached yet.

> [!NOTE]
> This is an independent fan project. It is not affiliated with or endorsed by the developer
> or publisher of Lost Bitcoin. It never touches the game's install folder, and it only writes
> to your save when you press **Write to save** (after backing it up).

## Highlights

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>Exact simulation</h3>
      Belts, splitters, sorters, machines, cranes and drones run tick by tick with the game's own rules, at the game's 60 fps. Numbers are measured, not estimated.
    </td>
    <td width="50%" valign="top">
      <h3>Spoiler-safe by design</h3>
      The unlock graph is rebuilt from the game data. Only what you own, plus optionally the very next unlock, ever reaches the UI, the logs or the exports.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <h3>Reads your save</h3>
      Upgrades, coins, price level, every placed building and the crane and drone rates the game measured for your yard. The budget is your coins plus what tearing down your factory refunds.
    </td>
    <td valign="top">
      <h3>Explains itself</h3>
      Machine ratios per processing chain, which stage saturates next, how much more supply it can take, and the upgrade you can see that pays back fastest.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <h3>Check your current factory</h3>
      Simulate the factory in your save. See its real income, how busy each building type is and where the line backs up.
    </td>
    <td valign="top">
      <h3>GUI and CLI</h3>
      A desktop window with a zoomable blueprint of your deck, or a terminal mode with an ASCII map and a JSON blueprint export.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <h3>More than income</h3>
      Plans 3D printers, assembly plants, vaults that catch finds such as USB sticks, refineries and the tool forge. Pick one goal or combine several: catch every find, fill the forge's current stage and sell the rest, all in one factory.
    </td>
    <td valign="top">
      <h3>Built-in guide</h3>
      A guide tab for your progress: product chains and values, print and assembly recipes, refinery output, find rates and vault capacity, and the forge's current needs. Only what you have unlocked.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <h3>Buys upgrades with you</h3>
      Coins spent on an upgrade are coins not spent on machines. The planner tries the next levels of your upgrades and buys the ones that leave a better factory for the same coins, then shows a roadmap of what to save for next.
    </td>
    <td valign="top">
      <h3>Builds it for you</h3>
      <b>Write to save</b> tears down your factory (with the full refund, as in the game), buys the planned upgrades and places the new layout with every setting and drone. Close the game, write, load. <b>Undo last write</b> puts the old save back.
    </td>
  </tr>
</table>

## Download

1. Download `lost_bitcoin_planner.exe` from the **[latest release](https://github.com/JannickDEV/lost-bitcoin-planner/releases/latest)**.
2. Put it anywhere and run it. It is a single file with the game data built in, and needs no
   installation and no administrator rights.
3. Optional: compare the SHA-256 with the one on the release page:
   ```powershell
   Get-FileHash .\lost_bitcoin_planner.exe -Algorithm SHA256
   ```

Requirements: Windows 10 or 11 (x64) with OpenGL 2+ graphics.

## Quick start

1. Play until the factory is unlocked, then **save the game** (or let it autosave).
2. Start `lost_bitcoin_planner.exe` and press **Load save** with the path field left empty.
   The newest save in the game's save folder is picked up:
   `%USERPROFILE%\AppData\LocalLow\DefaultCompany\Scrap Fortune\save.json`
3. Pick an objective and press **Solve**. After a few seconds (up to about 30 for combined goals with refineries) the planned layout appears on the
   deck, with the measured income on the right.
4. Press **Simulate current** to measure the factory you have built. The plan then shows how
   much it gains over your current factory and how long the rebuild takes to pay for itself.
5. Build it. Either close the game and press **Write to save** (the planner refunds your old
   buildings, buys the upgrades under *Buy first* and places the whole factory, then you load
   the save), or rebuild it by hand from the blueprint: hover any building for its position,
   facing, settings and load. *Copy ASCII diagram* and *Export JSON* give you text versions.
6. Let it run a few minutes and save. Loading that save again gives the planner the drone and
   crane rates your yard really delivers.

No save at hand? Set your upgrade levels by hand on the left. *Progress file* saves and
loads them as JSON.

<details>
<summary><b>Objectives and constraints</b></summary>
<br>

| Objective | Picks the layout with |
|---|---|
| **Max coins** | the highest simulated income per second |
| **Max scrap** | the most scrap loads processed per second |
| **Best ROI** | the fastest payback of its build cost |
| **Catch finds** / **Assembly** / **Tool forge** | the most finds in vaults / the most assembled parts / the fastest full forge stage (each shown once unlocked) |
| **Combine** | the best balance of several goals. Each goal gets a priority: *Off*, *Low*, *Normal*, *High* or *Always* (as much as possible before anything else). |

| Constraint | Effect |
|---|---|
| **Budget** | *Coins + refund* (default with a save), a custom amount, or unlimited. Demolishing refunds 100 % of what a building cost, as in the game. |
| **Max machines** | caps the number of processing machines |
| **Crane count** | uses exactly this many cranes |
| **Keep existing cranes** | keeps your cranes, their filters and drones where they are |
| **Filter hit rate** | for filtered cranes: how often the wanted category is on top of the heap (yard dependent) |
| **Drone flight / pickup depth** | how far your drones fly for a load and how deep the scrap lies there (used when the save has no measured drone rate) |
| **Refinery: Suggest** | the planner picks the number of refineries: it adds them one at a time while your drums last and the simulated factory gets better. Untick it to set the number yourself. |
| **Drums per hour** | full drums you can bring to the refineries. Unticked, it is calculated from your upgrades. |
| **Buy upgrades when they pay** | spends part of the budget on upgrade levels when that gives a better factory than spending it all on buildings. Only levels of upgrades you can see, and only ones that change numbers (speeds, loads, counts, room), never ones that unlock something new. Untick to spend everything on buildings (`--no-upgrades`). |
| **Roadmap** | with *Max coins*: the next upgrades and factory sizes to save for, in order, with how long each takes at your income. |
</details>

<details>
<summary><b>Writing the plan into your save</b></summary>
<br>

**Write to save** does what you would do by hand, in one step:

1. checks that Lost Bitcoin is closed (the game would overwrite the file at its next autosave)
   and that no vault you are tearing down still holds finds;
2. copies the save to `save.json.before-planner-<time>` next to it;
3. demolishes the old buildings for their full price, buys the upgrade levels under *Buy first*
   at the game's prices, and places the new buildings, each paid at its price;
4. sets every crane's filter and drones, sorter directions and machine jobs;
5. reads the new file back and only then replaces the save. Everything else in the file
   (the yard, your inventory, stats) stays exactly as the game wrote it.

**Undo last write** restores the newest backup. With Steam Cloud on, Steam may ask which copy
to keep the next time the game starts: pick the local one.
</details>

## Spoiler protection

The planner rebuilds the game's unlock dependency graph and splits everything into three
groups:

| Group | Shown? |
|---|---|
| Upgrades, machines and scrap types you **own** | yes |
| **Available to Unlock**: upgrades whose prerequisites you already have | yes, in their own section, and can be hidden with one checkbox (`--hide-available` on the command line) |
| Everything further down the tree | **never**: not in the UI, the layouts, the explanations, the CLI output or the JSON |

The test suite checks this: it solves for early, mid and late progress states and fails if
the name of anything hidden appears anywhere in the output.

> [!TIP]
> The repository's `data/game_data.json` and the test files *do* contain the full game data.
> If you want to stay unspoiled, use the release download and don't browse those files.

## How it works

<p align="center">
  <img src="docs/images/how-it-works.png" alt="Read your save, filter spoilers, plan and lay out, simulate and explain" width="100%">
</p>

1. **Read the save.** Upgrade levels, coins, price level, placed buildings and each crane's
   drone history are read from the JSON save. The game data (buildings, recipes, upgrade costs
   and effects) is built into the exe.
2. **Filter.** Stats are computed from the levels you own. Only owned and next-step content
   continues.
3. **Plan.** For every combination of crane count, crane filters and processing depth, the
   planner works out the machine ratios. Machine counts are the smallest that keep each stage
   under saturation. Drones go to the cranes whose loads are worth the most.
4. **Lay out.** Cranes go on the deck edge. Machine banks are placed as rigid modules with
   splitter feeds and collector belts, then connected by A\* belt routing. All of it respects
   masts, the landing pad and the deck zones you have opened.
5. **Simulate.** Each candidate runs through the exact factory simulation (300 s warm-up, then
   600 s measured). Saturated stages get another machine until the simulation shows no backlog.
   The best measured layout wins.

### Accuracy

Two factories written by the planner were run in the game and compared:

| Factory | Game | Planner, with the rates the game measured |
|---|---|---|
| 6 filtered cranes, 7 drones, metal lines | 81,996 /min | 82,426 /min |
| 6 unfiltered cranes, 7 drones, sorted lines | 64,522 /min | 63,058 /min |

The same runs calibrated the drone flight model: real flights take about 1.75 times the
straight climb, cruise and descent (detours around cranes and hooks, speeding up and slowing
down). With that, the planner predicted 81,481 /min for the first factory from the save alone,
before it was built. What the planner cannot know in advance:

- **What lies in the yard.** Unfiltered cranes take metal, plastic and the rest in turn, as in
  the game. Drones pick whatever lies near their crane, so their category mix and rate come
  from the history in your save. Without a measured rate, the planner calculates one from your
  drone upgrades, the flight distance and the loading and unloading times.
- **Filtered cranes** only find their category if it is on top of the heap. Lower the
  *filter hit rate* if your cranes dig a lot.
- **Game updates** can change numbers. The data was extracted for save format v38.

## Command line

Every GUI feature also works in the terminal. Without `--cli`, the objective and goal options
preselect those settings in the window.

```powershell
# plan with the newest save, print the ASCII map and the reasoning
lost_bitcoin_planner.exe --cli --auto-save

# measure the factory you have built
lost_bitcoin_planner.exe --cli --auto-save --analyze-save

# best payback within 50,000 coins, at most 20 machines, JSON blueprint
lost_bitcoin_planner.exe --cli --auto-save --objective roi --budget 50000 --machines 20 --json plan.json

# fill the tool forge's current stage, with one refinery helping out
lost_bitcoin_planner.exe --cli --auto-save --objective forge --refineries 1

# combine goals: always catch finds, fill the forge on the side, sell the rest
lost_bitcoin_planner.exe --cli --auto-save --mix "finds=always,forge=normal,coins=high"

# catch finds with room for 8 hours, never use assembly plants
lost_bitcoin_planner.exe --cli --auto-save --objective finds --vault-hours 8 --no-assembly

# print the guide for your progress
lost_bitcoin_planner.exe --cli --auto-save --guide

# plan, buy the upgrades that pay and build it all in the save (close the game first)
lost_bitcoin_planner.exe --cli --auto-save --write-save

# changed your mind: put the old save back
lost_bitcoin_planner.exe --cli --auto-save --restore-backup

# open the GUI and solve right away, without the "Available to Unlock" section
lost_bitcoin_planner.exe --auto-save --solve --hide-available
```

<details>
<summary><b>All options</b></summary>
<br>

| Option | Meaning |
|---|---|
| `--cli` | run in the terminal instead of opening the window |
| `--save <file>` / `--auto-save` | import a save file / the newest save |
| `--state <file>` / `--export-state <file>` | load / write upgrade levels as JSON (for manual editing) |
| `--objective coins\|scrap\|roi\|finds\|assembly\|forge\|mix` | optimisation objective (default `coins`) |
| `--mix <goal=priority,...>` | combine goals (`coins`, `finds`, `forge`, `assembly`, `scrap`) with priorities (`off`, `low`, `normal`, `high`, `always`) |
| `--no-vault` / `--vault-hours <h>` | sell finds instead of keeping them / vault room for this many hours of finds (default 4) |
| `--no-assembly` / `--assembly-job <n>` | never use assembly plants / require this recipe (1-based, as in the guide) |
| `--forge` | feed the tool forge's current stage (always on with `--objective forge`) |
| `--refineries <n\|auto>` / `--refinery-mode auto\|granulate\|fuel` | refineries to run (default `auto`: suggest a number) and what they make |
| `--drums-per-hour <n>` | full drums you can bring to refineries (default: calculated from your upgrades) |
| `--drone-distance <m>` / `--drone-depth <m>` | how far drones fly for a load (default 10) and how far below ground it lies (default 2); flights take 1.75 times the straight path, as measured in the game |
| `--guide` | print the guide for your progress and exit |
| `--no-upgrades` | spend the whole budget on buildings, buy no upgrades |
| `--write-save` | write the plan into the save (game closed; backed up first) |
| `--restore-backup` | put back the save as it was before the last `--write-save` |
| `--budget <coins>` / `--no-budget` | budget; default with a save is coins + refund |
| `--machines <n>` | maximum number of processing machines |
| `--cranes <n>` | use exactly this many cranes |
| `--keep-cranes` | keep the save's cranes in place |
| `--filter-hit <0..1>` | share of a filtered crane's lifts that match its filter |
| `--hide-available` | also hide upgrades that are unlockable next |
| `--json <file>` | write the blueprint as JSON |
| `--analyze-save` | simulate the save's current factory |
| `--fps <n>` / `--measure <s>` | simulation frame rate / measured seconds |
| `--candidates <n>` | number of candidates to lay out and simulate |
| `--solve` / `--current` | GUI: solve on start / open on the current-factory view |
</details>

The ASCII map shows north at the top. A legend under the map lists only the buildings that
appear in it.

## Troubleshooting

<details>
<summary><b>"No save file found"</b></summary>
<br>

The game writes `save.json` to
`%USERPROFILE%\AppData\LocalLow\DefaultCompany\Scrap Fortune\`. Save once in the game, or paste
the full path of a save file into the path field (or pass `--save <file>`).
</details>

<details>
<summary><b>"The factory is not unlocked in this progress state"</b></summary>
<br>

The planner only designs factories you can actually build. Keep playing until the factory is
available, then load your save again.
</details>

<details>
<summary><b>The simulated income differs from the game</b></summary>
<br>

- Let the factory run for a few minutes in the game first. The game's income meter averages
  over 5 minutes.
- Crane and drone rates come from the save. Save again after the factory has been running so
  the measured rates are current.
- Still off? Open a [bug report](https://github.com/JannickDEV/lost-bitcoin-planner/issues/new?template=bug_report.yml)
  with both numbers and your save attached.
</details>

<details>
<summary><b>"Lost Bitcoin is running" when writing the save</b></summary>
<br>

Quit the game to the desktop first. While it runs, it saves every two minutes and would
overwrite what the planner wrote.
</details>

<details>
<summary><b>The window doesn't open</b></summary>
<br>

The GUI needs OpenGL 2 or newer. Update your graphics driver, or use `--cli`.
</details>

## Building

```powershell
git clone https://github.com/JannickDEV/lost-bitcoin-planner
cd lost-bitcoin-planner
cargo build --release
cargo test
```

The exe ends up in `target\release\lost_bitcoin_planner.exe`. Stable Rust is enough.
`data/game_data.json` is embedded at compile time.

### Game data

`extractor/` holds the read-only Python scripts that produced `data/game_data.json` from
the game's assets and code. The raw dumps they read are not part of this repository; see
[`extractor/README.md`](extractor/README.md).

## License

[MIT](LICENSE). Lost Bitcoin and its content belong to their respective owners.
