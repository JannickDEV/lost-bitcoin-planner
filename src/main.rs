//! Lost Bitcoin factory planner: GUI by default, `--cli` for text / JSON output.

// No console window for the GUI; the CLI re-attaches to the parent console (see below).
#![cfg_attr(windows, windows_subsystem = "windows")]

use anyhow::{bail, Context, Result};
use clap::{Parser, ValueEnum};
use planner::data::GameData;
use planner::progression::{PlayerState, Progression};
use planner::solver::plan::Objective;
use planner::solver::{self, Options};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Obj {
    Coins,
    Scrap,
    Roi,
    /// Catch finds in vaults.
    Finds,
    /// Most assembled parts.
    Assembly,
    /// Fill the tool forge's current stage.
    Forge,
    /// Combine goals; set their priorities with --mix.
    Mix,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum RefMode {
    Auto,
    Granulate,
    Fuel,
}

#[derive(Parser, Debug)]
#[command(
    name = "lost_bitcoin_planner",
    about = "Spoiler-safe optimal factory planner for Lost Bitcoin"
)]
struct Args {
    /// Run in the terminal instead of opening the GUI.
    #[arg(long)]
    cli: bool,
    /// Save file to import (JSON save of the game).
    #[arg(long)]
    save: Option<PathBuf>,
    /// Import the newest save from the game's save folder.
    #[arg(long)]
    auto_save: bool,
    /// Optimisation objective.
    #[arg(long, value_enum, default_value = "coins")]
    objective: Obj,
    /// Budget in coins (default: coins on hand + refund of existing buildings when a save is loaded).
    #[arg(long)]
    budget: Option<f64>,
    /// Ignore the budget entirely.
    #[arg(long)]
    no_budget: bool,
    /// Maximum number of processing machines.
    #[arg(long)]
    machines: Option<usize>,
    /// Use exactly this many cranes.
    #[arg(long)]
    cranes: Option<usize>,
    /// Keep the cranes of the imported save where they are.
    #[arg(long)]
    keep_cranes: bool,
    /// Write the JSON blueprint to this file.
    #[arg(long)]
    json: Option<PathBuf>,
    /// Simulate the save's current factory instead of planning a new one.
    #[arg(long)]
    analyze_save: bool,
    /// Simulation frame rate (the game steps at <= 0.05 s per sub-step).
    #[arg(long, default_value_t = 60.0)]
    fps: f32,
    /// Simulated seconds measured after a 300 s warm-up.
    #[arg(long, default_value_t = 600.0)]
    measure: f64,
    /// Hide "Available to Unlock" upgrades in the output.
    #[arg(long)]
    hide_available: bool,
    /// Share of a filtered crane's lifts that match its filter (heap dependent; 1.0 = ideal).
    #[arg(long, default_value_t = 1.0)]
    filter_hit: f64,
    /// Progress file (JSON, as written by --export-state). Overrides the progress of --save.
    #[arg(long)]
    state: Option<PathBuf>,
    /// Write the current progress (from --save / --state) to a JSON file you can edit.
    #[arg(long)]
    export_state: Option<PathBuf>,
    /// GUI: solve immediately after start.
    #[arg(long)]
    solve: bool,
    /// GUI: open on the "Current factory" view (simulates the save's factory on start).
    #[arg(long)]
    current: bool,
    /// Number of analytic candidates to lay out and simulate.
    #[arg(long, default_value_t = 6)]
    candidates: usize,
    /// Do not put vaults in front of the sellers that get Rest scrap (finds are then sold).
    #[arg(long)]
    no_vault: bool,
    /// Vault room for at least this many hours of finds.
    #[arg(long, default_value_t = 4.0)]
    vault_hours: f64,
    /// Never use assembly plants.
    #[arg(long)]
    no_assembly: bool,
    /// Require this assembly job (1-based, as listed in the guide).
    #[arg(long)]
    assembly_job: Option<usize>,
    /// Tap lines into the tool forge for its current stage (on by default with --objective forge).
    #[arg(long)]
    forge: bool,
    /// Number of refineries to run, or "auto" for a suggestion.
    #[arg(long, default_value = "auto")]
    refineries: String,
    /// Full drums per hour you can bring to refineries (default: calculated from your upgrades).
    #[arg(long)]
    drums_per_hour: Option<f64>,
    /// Metres between the cranes' belts and the scrap your drones pick up.
    #[arg(long)]
    drone_distance: Option<f64>,
    /// Metres the scrap surface there lies below ground level.
    #[arg(long)]
    drone_depth: Option<f64>,
    /// What the refineries make.
    #[arg(long, value_enum, default_value = "auto")]
    refinery_mode: RefMode,
    /// Priorities for --objective mix, e.g. "finds=always,forge=normal,coins=high". Goals: coins,
    /// finds, forge, assembly, scrap. Priorities: off, low, normal, high, always. Goals that are
    /// not named are off. Implies --objective mix.
    #[arg(long)]
    mix: Option<String>,
    /// Print the spoiler-safe machine guide for the current progress and exit.
    #[arg(long)]
    guide: bool,
    /// Do not buy upgrades as part of the plan (spend the whole budget on buildings).
    #[arg(long)]
    no_upgrades: bool,
    /// Write the plan into the save: refund the old buildings, buy the planned upgrades and place
    /// the new factory. The game must be closed; the save is backed up first.
    #[arg(long)]
    write_save: bool,
    /// Put back the save as it was before the last --write-save, then exit.
    #[arg(long)]
    restore_backup: bool,
}

type Loaded = (
    PlayerState,
    Option<planner::save::SaveData>,
    Option<PathBuf>,
);

fn save_path(args: &Args) -> Result<Option<PathBuf>> {
    Ok(if let Some(p) = &args.save {
        Some(p.clone())
    } else if args.auto_save {
        Some(
            planner::save::find_saves()
                .into_iter()
                .next()
                .context("no save file found in the game's save folder")?,
        )
    } else {
        None
    })
}

fn load_state(data: &GameData, args: &Args) -> Result<Loaded> {
    let path = save_path(args)?;
    let (mut st, save) = match &path {
        Some(p) => {
            let s = planner::save::read_save(p)?;
            (planner::save::player_state(data, &s), Some(s))
        }
        None => (PlayerState::default(), None),
    };
    if let Some(p) = &args.state {
        st = read_state(p)?;
    }
    if let Some(d) = args.drone_distance {
        st.drone_trip.distance = d.max(0.0);
    }
    if let Some(d) = args.drone_depth {
        st.drone_trip.depth = d.max(0.0);
    }
    Ok((st, save, path))
}

fn parse_mix(txt: &str) -> Result<planner::solver::plan::Mix> {
    use planner::solver::plan::{Mix, MixGoal, Priority};
    let mut m = Mix([Priority::Off; 5]);
    for part in txt.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (g, p) = part.split_once('=').unwrap_or((part, "normal"));
        let goal = match g.trim().to_lowercase().as_str() {
            "coins" => MixGoal::Coins,
            "finds" => MixGoal::Finds,
            "forge" => MixGoal::Forge,
            "assembly" => MixGoal::Assembly,
            "scrap" => MixGoal::Scrap,
            o => bail!("unknown goal '{o}' in --mix (coins, finds, forge, assembly, scrap)"),
        };
        let prio = match p.trim().to_lowercase().as_str() {
            "off" => Priority::Off,
            "low" => Priority::Low,
            "normal" => Priority::Normal,
            "high" => Priority::High,
            "always" => Priority::First,
            o => bail!("unknown priority '{o}' in --mix (off, low, normal, high, always)"),
        };
        m.set(goal, prio);
    }
    if m.0.iter().all(|&p| p == Priority::Off) {
        bail!("--mix needs at least one goal that is not off");
    }
    Ok(m)
}

/// Objective and goals from the command line (also preselected when the window opens).
fn objective_and_goals(args: &Args) -> Result<(Objective, planner::solver::plan::Goals)> {
    use planner::solver::plan::{AssemblyGoal, Goals, RefineryMode};
    let mut objective = match args.objective {
        Obj::Coins => Objective::Coins,
        Obj::Scrap => Objective::Scrap,
        Obj::Roi => Objective::Roi,
        Obj::Finds => Objective::Finds,
        Obj::Assembly => Objective::Assembly,
        Obj::Forge => Objective::Forge,
        Obj::Mix => Objective::Mix,
    };
    let mut goals = Goals::default();
    if let Some(m) = &args.mix {
        objective = Objective::Mix;
        goals.mix = parse_mix(m)?;
    }
    let g = &mut goals;
    g.catch_finds = !args.no_vault;
    g.vault_hours = args.vault_hours.max(0.0);
    g.assembly = if args.no_assembly {
        AssemblyGoal::Off
    } else if let Some(j) = args.assembly_job {
        AssemblyGoal::Job(j.saturating_sub(1))
    } else {
        AssemblyGoal::Auto
    };
    g.forge = args.forge;
    g.refinery_auto = args.refineries.eq_ignore_ascii_case("auto");
    if !g.refinery_auto {
        g.refineries = args
            .refineries
            .parse()
            .context("--refineries needs a number or \"auto\"")?;
    }
    g.drums_per_hour = args.drums_per_hour.map(|d| d.max(0.0));
    g.refinery_mode = match args.refinery_mode {
        RefMode::Auto => RefineryMode::Auto,
        RefMode::Granulate => RefineryMode::Granulate,
        RefMode::Fuel => RefineryMode::Fuel,
    };
    g.follow(objective);
    Ok((objective, goals))
}

fn read_state(p: &std::path::Path) -> Result<PlayerState> {
    let txt = std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
    serde_json::from_str(&txt).with_context(|| format!("parsing progress file {}", p.display()))
}

/// Windows GUI-subsystem binaries have no console; reconnect to the one we were started from.
#[cfg(windows)]
fn attach_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(pid: u32) -> i32;
    }
    // ATTACH_PARENT_PROCESS
    unsafe {
        AttachConsole(u32::MAX);
    }
}
#[cfg(not(windows))]
fn attach_console() {}

fn main() -> Result<()> {
    if std::env::args_os().len() > 1 {
        attach_console();
    }
    let args = Args::parse();
    let data = GameData::load_embedded()?;
    if !args.cli {
        let state = match &args.state {
            Some(p) => Some(read_state(p)?),
            None => None,
        };
        return planner::ui::run(
            data,
            args.save.clone().or_else(|| {
                if args.auto_save {
                    planner::save::find_saves().into_iter().next()
                } else {
                    None
                }
            }),
            state,
            args.solve,
            args.current,
            !args.hide_available,
            objective_and_goals(&args)?,
        );
    }
    if args.restore_backup {
        let p = save_path(&args)?.context("--restore-backup needs --save or --auto-save")?;
        let b = planner::save::write::restore_latest(&p)?;
        println!("Restored {} from {}", p.display(), b.display());
        return Ok(());
    }
    let (st, save, path) = load_state(&data, &args)?;
    if args.write_save && (path.is_none() || args.state.is_some()) {
        bail!("--write-save needs --save or --auto-save (and no --state)");
    }
    if let Some(p) = &args.export_state {
        std::fs::write(p, serde_json::to_string_pretty(&st)?)?;
        println!("Progress written to {}", p.display());
        return Ok(());
    }
    let prog = Progression::new(&data);
    let mut st = st;
    let fixes = prog.sanitize(&mut st);
    if !fixes.is_empty() {
        println!(
            "Note: {} upgrade level(s) violated prerequisites and were lowered.",
            fixes.len()
        );
    }
    let stats = prog.stats(&st);
    if !prog.has_factory(&stats) {
        bail!("The factory is not unlocked in this progress state.");
    }
    if args.guide {
        print!(
            "{}",
            planner::guide::text(&planner::guide::build(&data, &st))
        );
        return Ok(());
    }
    let mut opt = Options::default();
    opt.sim.fps = args.fps;
    opt.sim.measure = args.measure;
    opt.filter_hit = args.filter_hit.clamp(0.05, 1.0);
    opt.candidates = args.candidates.max(1);
    opt.show_available = !args.hide_available;
    opt.buy_upgrades = !args.no_upgrades;
    (opt.constraints.objective, opt.constraints.goals) = objective_and_goals(&args)?;
    opt.constraints.max_machines = args.machines;
    opt.constraints.crane_count = args.cranes;
    let existing = save.as_ref().map(|s| planner::save::blueprint(&data, s));
    if args.keep_cranes {
        if let Some(bp) = &existing {
            opt.constraints.fixed_cranes = bp
                .items
                .iter()
                .filter(|i| i.def == "crane")
                .map(|i| (i.x, i.z, i.rot, i.setting >> 8, i.setting & 0xFF))
                .collect();
        }
    }
    // Demolishing refunds 100 % of the price paid (FactoryManager.Demolish), so the budget for a
    // rebuild is coins on hand plus everything that would be torn down.
    let refund: f64 = save
        .as_ref()
        .map(|s| {
            s.buildings
                .iter()
                .filter(|b| !(args.keep_cranes && b.kind_id == "crane"))
                .map(|b| b.paid)
                .sum()
        })
        .unwrap_or(0.0);
    opt.constraints.budget = if args.no_budget {
        None
    } else if let Some(b) = args.budget {
        Some(b)
    } else if save.is_some() {
        Some(st.coins + refund)
    } else {
        None
    };

    if args.analyze_save {
        let bp = existing.context("--analyze-save needs --save or --auto-save")?;
        let deck = solver::deck_for(&data, &prog, &st);
        println!("{}", planner::report::ascii(&data, &deck, &bp));
        let (ev, v) =
            solver::analyze_blueprint(&data, &st, &bp, &opt).map_err(anyhow::Error::msg)?;
        println!(
            "Current factory: {:.2} coins/s ({:.1}/min), {:.3} loads/s ({:.3} cranes + {:.3} drones), max crane blocked {:.1}%",
            ev.income,
            ev.income * 60.0,
            ev.scrap,
            ev.crane_loads,
            ev.drone_loads,
            ev.max_crane_blocked * 100.0
        );
        // per building type: how busy it is and how often it waits on the next one
        let mut kinds: Vec<(String, usize, f64, f64)> = Vec::new();
        for (it, s) in bp.items.iter().zip(&ev.items) {
            if matches!(
                it.kind,
                planner::data::Kind::Belt | planner::data::Kind::Splitter
            ) {
                continue;
            }
            match kinds.iter_mut().find(|k| k.0 == it.def) {
                Some(k) => {
                    k.1 += 1;
                    k.2 += s.util;
                    k.3 += s.blocked;
                }
                None => kinds.push((it.def.clone(), 1, s.util, s.blocked)),
            }
        }
        println!(
            "  {:<14} {:>5} {:>8} {:>9}",
            "building", "count", "busy", "blocked"
        );
        for (def, n, u, b) in &kinds {
            let name = data.building(def).map(|d| d.name.as_str()).unwrap_or(def);
            println!(
                "  {:<14} {:>5} {:>7.1}% {:>8.1}%",
                name,
                n,
                100.0 * u / *n as f64,
                100.0 * b / *n as f64
            );
        }
        for x in v {
            println!("  note: {x}");
        }
        return Ok(());
    }

    let t0 = std::time::Instant::now();
    let sol = solver::solve(&data, &st, &opt).map_err(anyhow::Error::msg)?;
    let deck = solver::deck_for(&data, &prog, &sol.state(&st));
    println!("{}", planner::report::ascii(&data, &deck, &sol.blueprint));
    for line in &sol.explanation {
        println!("{line}");
    }
    if sol.violations.is_empty() {
        println!(
            "Validation: all placement and connection rules hold ({} buildings).",
            sol.blueprint.items.len()
        );
    } else {
        println!("Validation problems:");
        for v in &sol.violations {
            println!("  - {v}");
        }
    }
    if !args.hide_available && !sol.upgrades.is_empty() {
        println!("Visible next upgrades by payback:");
        for u in sol.upgrades.iter().take(5) {
            println!(
                "  {:<32} cost {:>10.0}  +{:.2} coins/s  payback {}",
                u.name,
                u.cost,
                u.gain_per_second,
                solver::explain::fmt_secs(u.payback_seconds)
            );
        }
    }
    if !sol.roadmap.is_empty() {
        println!("Roadmap (calculated; rebuild the factory at each step):");
        for line in solver::explain::roadmap(&sol.roadmap) {
            println!("  {line}");
        }
    }
    println!("Solved in {:.1} s.", t0.elapsed().as_secs_f64());
    if let Some(p) = &args.json {
        std::fs::write(p, planner::report::json(&data, &sol))?;
        println!("Blueprint written to {}", p.display());
    }
    if args.write_save {
        let p = path.expect("checked above");
        let r = planner::save::write::apply(&data, &p, &sol)?;
        for line in planner::report::write_report(&r) {
            println!("{line}");
        }
    }
    Ok(())
}
