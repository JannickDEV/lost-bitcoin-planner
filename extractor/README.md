# Game data extractor

These read-only Python scripts produced `../data/game_data.json`, the one file the planner
embeds. They never write to the game's install folder.

| Script | Purpose |
|---|---|
| `export_defs.py` | Converts the game's ScriptableObject assets (exported with [AssetRipper](https://github.com/AssetRipper/AssetRipper)) and C# enums (from [Cpp2IL](https://github.com/SamboyCoding/Cpp2IL)) into structured JSON in `../data/raw/`. |
| `build_data.py` | Builds `../data/game_data.json` from `../data/raw/*.json` plus rules recovered from the game code (sale value, crane timing, deck zones, ...). |
| `annotate_isil.py` | Annotates Cpp2IL ISIL dumps with call targets and float constants, to read the game's methods. |
| `statinfo_build.py`, `stat_consumers.py` | Map the game's stat ids to where the code reads them. |
| `dag.py` | Prints the upgrade dependency graph and cost tables for checking. |
| `crane_scrap_tables.py` | Prints the scrap spawn tables per heap layer. |
| `inspect_save.py` | Prints the structure of a save file (factory sections only). |

The raw dumps (`../data/raw/`) and the decompiled-code notes are **not** in this repository,
because they are derived directly from the game's files. To regenerate the data, export the
game with AssetRipper and Cpp2IL from your own copy, then run:

```powershell
python -I export_defs.py <ExportedProject/Assets> <DiffableCs/ScrapFortune> ../data/raw
python -I build_data.py
```

> [!WARNING]
> The raw dumps and `game_data.json` contain every upgrade and building in the game,
> including late-game content. Don't open them if you want to stay unspoiled.
