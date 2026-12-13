//! Integration tests: spoiler filtering, exact upgrade/stat math, solver validity.

use planner::data::{stat, GameData, Kind};
use planner::progression::{PlayerState, Progression, Visibility};
use planner::solver::plan::Objective;
use planner::solver::{self, Options};
use std::collections::HashSet;

fn data() -> GameData {
    GameData::load_embedded().unwrap()
}

fn state(d: &GameData, levels: &[(&str, i32)]) -> PlayerState {
    let p = Progression::new(d);
    let mut st = PlayerState::default();
    for &(id, l) in levels {
        p.set_level(&mut st, id, l)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    st
}

fn early(d: &GameData) -> PlayerState {
    state(d, &[("factory", 1)])
}

fn mid(d: &GameData) -> PlayerState {
    state(
        d,
        &[
            ("factory", 1),
            ("fab_logistics", 1),
            ("fab_smelter", 1),
            ("fab_mill", 1),
            ("fab_former", 1),
            ("fab_extruder", 1),
            ("crane_speed", 3),
            ("deck_zone", 2),
            ("crane_count", 1),
            ("fab_belt_speed", 1),
        ],
    )
}

fn late(d: &GameData) -> PlayerState {
    let mut st = state(
        d,
        &[
            ("factory", 1),
            ("fab_logistics", 1),
            ("fab_smelter", 1),
            ("fab_mill", 1),
            ("fab_former", 1),
            ("fab_extruder", 1),
            ("crane_speed", 5),
            ("deck_zone", 4),
            ("crane_count", 3),
            ("crane_filter", 1),
            ("fab_belt_speed", 3),
            ("robots", 4),
            ("factory_drones", 1),
        ],
    );
    st.drone_rate_measured = Some(0.2);
    st
}

fn quick_opts(obj: Objective) -> Options {
    let mut o = Options::default();
    o.constraints.objective = obj;
    o.sim.warmup = 120.0;
    o.sim.measure = 300.0;
    o.candidates = 3;
    o.upgrade_roi = true;
    o
}

// ------------------------------------------------------------------------------ spoilers

/// Names of everything the spoiler filter must hide for `st`.
fn hidden_names(d: &GameData, st: &PlayerState, show_available: bool) -> Vec<String> {
    let p = Progression::new(d);
    let vis = p.visible_ids(st, show_available);
    let mut v = Vec::new();
    for u in &d.upgrades {
        if !vis.contains(&u.id) {
            v.push(u.name.clone());
        }
    }
    for b in &d.buildings {
        if !vis.contains(&b.id) {
            v.push(b.name.clone());
        }
    }
    let visible_names: HashSet<String> = d
        .upgrades
        .iter()
        .filter(|u| vis.contains(&u.id))
        .map(|u| u.name.clone())
        .chain(
            d.buildings
                .iter()
                .filter(|b| vis.contains(&b.id))
                .map(|b| b.name.clone()),
        )
        .collect();
    // a hidden entity that shares its display name with a visible one is not a leak
    v.retain(|n| n.len() > 3 && !visible_names.contains(n));
    v
}

#[test]
fn visible_upgrades_are_owned_or_next_step_only() {
    let d = data();
    let p = Progression::new(&d);
    for st in [PlayerState::default(), early(&d), mid(&d), late(&d)] {
        for i in p.visible_upgrades(&st, true) {
            let vis = p.visibility(&st, i);
            assert!(matches!(vis, Visibility::Owned | Visibility::Available));
            if vis == Visibility::Available {
                assert!(
                    p.is_unlocked(&st, i),
                    "available upgrade {} has unmet prerequisites",
                    d.upgrades[i].id
                );
            }
        }
        for i in p.visible_upgrades(&st, false) {
            assert_eq!(p.visibility(&st, i), Visibility::Owned);
        }
        // everything else is hidden
        let vis: HashSet<usize> = p.visible_upgrades(&st, true).into_iter().collect();
        for i in 0..d.upgrades.len() {
            if !vis.contains(&i) {
                assert_eq!(p.visibility(&st, i), Visibility::Hidden);
            }
        }
    }
}

#[test]
fn prerequisites_cannot_be_violated() {
    let d = data();
    let p = Progression::new(&d);
    let mut st = PlayerState::default();
    // buying something whose prerequisite is missing is refused
    assert!(p.set_level(&mut st, "fab_mill", 1).is_err());
    assert!(p.set_level(&mut st, "crane_filter", 1).is_err());
    // removing a prerequisite cascades
    let mut st = mid(&d);
    p.set_level(&mut st, "fab_smelter", 0).unwrap();
    assert_eq!(p.level(&st, "fab_mill"), 0);
    assert!(p.validate(&st).is_empty());
}

#[test]
fn solver_output_never_mentions_locked_things() {
    let d = data();
    for st in [early(&d), mid(&d), late(&d)] {
        let p = Progression::new(&d);
        let stats = p.stats(&st);
        let usable = p.usable_buildings(&st, &stats);
        let sol = solver::solve(&d, &st, &quick_opts(Objective::Coins)).unwrap();
        for it in &sol.blueprint.items {
            assert!(
                usable.contains(&it.def),
                "layout uses locked building {}",
                it.def
            );
        }
        let visible: HashSet<String> = p.visible_ids(&st, true);
        for u in &sol.upgrades {
            assert!(visible.contains(&u.id), "ROI lists hidden upgrade {}", u.id);
        }
        let mut text = sol.explanation.join("\n");
        text.push_str(&solver::explain::roadmap(&sol.roadmap).join("\n"));
        text.push_str(&planner::report::json(&d, &sol));
        let deck = solver::deck_for(&d, &p, &st);
        text.push_str(&planner::report::ascii(&d, &deck, &sol.blueprint));
        for name in hidden_names(&d, &st, true) {
            assert!(!text.contains(&name), "output leaks hidden name '{name}'");
        }
    }
}

// ------------------------------------------------------------------------------ math

fn costs(d: &GameData, id: &str, pct: i32) -> Vec<f64> {
    let p = Progression::new(d);
    let u = d.upgrades.iter().find(|u| u.id == id).unwrap();
    let mut st = state(
        d,
        &[
            ("factory", 1),
            ("crane_speed", 1),
            ("deck_zone", 1),
            ("crane_count", 0),
        ],
    );
    st.levels.retain(|k, _| k != id);
    st.price_percent = pct;
    let idx = d.upgrade_index()[id];
    let mut v = Vec::new();
    for l in 0..u.max_level {
        if l > 0 {
            st.levels.insert(id.to_string(), l);
        } else {
            st.levels.remove(id);
        }
        v.push(p.next_cost(&st, idx).unwrap());
    }
    v
}

#[test]
fn upgrade_costs_match_game() {
    let d = data();
    assert_eq!(
        costs(&d, "deck_zone", 100),
        vec![
            10000.0, 13000.0, 16900.0, 22000.0, 28600.0, 37100.0, 48300.0, 62700.0, 81600.0,
            106000.0, 138000.0, 179000.0
        ]
    );
    assert_eq!(
        costs(&d, "crane_count", 100),
        vec![8000.0, 13600.0, 23100.0, 39300.0, 66800.0]
    );
    assert_eq!(
        costs(&d, "fab_belt_speed", 100),
        vec![4000.0, 6000.0, 9000.0, 13500.0, 20200.0]
    );
    // difficulty price level: Priced = RoundPrice(pct * p / 100)
    assert_eq!(costs(&d, "crane_count", 150)[0], 12000.0);
    assert_eq!(costs(&d, "crane_count", 150)[1], 20400.0);
}

#[test]
fn stats_match_game() {
    let d = data();
    let p = Progression::new(&d);
    let expect = [7.5f32, 6.6666665, 6.0, 5.4545455, 5.0, 4.6153846];
    for (l, e) in expect.iter().enumerate() {
        let st = state(&d, &[("factory", 1), ("crane_speed", l as i32)]);
        let s = p.stats(&st)[stat::CRANE_SECONDS];
        assert!((s - e).abs() < 1e-5, "crane_speed {l}: {s} vs {e}");
    }
    for l in 0..=5 {
        let mut lv = vec![("factory", 1), ("fab_logistics", 1)];
        lv.push(("fab_belt_speed", l));
        let st = state(&d, &lv);
        let s = p.stats(&st)[stat::BELT_SPEED];
        assert!((s - 1.5 * (1.0 + 0.2 * l as f32)).abs() < 1e-5);
    }
    // multiplicative stacking order: (base + add) * (1 + pct) * mul
    let st = state(&d, &[("furnace_efficiency", 3)]);
    assert!((p.stats(&st)[stat::FURNACE_EFFICIENCY] - 1.45).abs() < 1e-6);
    let mut st = state(&d, &[("factory", 1), ("crane_speed", 1)]);
    assert!(p.set_level(&mut st, "crane_count", 2).is_err()); // needs deck_zone first
    assert_eq!(p.max_cranes(&p.stats(&st)), 1);
}

#[test]
fn sale_value_uses_cents_of_efficiency_times_value() {
    let d = data();
    let p = Progression::new(&d);
    let st = state(&d, &[("factory", 1), ("furnace_efficiency", 1)]);
    let ctx = planner::solver::plan::Ctx::new(&d, &p, &st);
    assert_eq!(ctx.rates.sale(30.0), 34.5);
    assert_eq!(ctx.rates.sale(45.0), 51.75);
}

// ------------------------------------------------------------------------------ solver

fn assert_valid(d: &GameData, st: &PlayerState, obj: Objective) -> solver::Solution {
    let sol = solver::solve(d, st, &quick_opts(obj)).unwrap();
    assert!(
        sol.violations.is_empty(),
        "violations: {:?}",
        sol.violations
    );
    // no overlapping cells
    let mut seen = HashSet::new();
    for it in &sol.blueprint.items {
        let b = d.building(&it.def).unwrap();
        let (fx, fz) = if it.rot & 1 == 1 {
            (b.size_z, b.size_x)
        } else {
            (b.size_x, b.size_z)
        };
        for z in it.z..it.z + fz {
            for x in it.x..it.x + fx {
                assert!(seen.insert((x, z)), "overlap at ({x},{z})");
            }
        }
    }
    // nothing refused / no crane backlog: the layout delivers what the plan promises
    let refused: f64 = sol.eval.items.iter().map(|i| i.refused).sum();
    assert!(refused < 1e-9, "a machine refused cargo");
    // Drones hand over at the crane's own exit cell, so a crane may wait a few frames for its
    // first belt cell (also in the game); that may not cost throughput beyond the 3 % below.
    assert!(
        sol.eval.max_crane_blocked < 0.10,
        "crane blocked {}",
        sol.eval.max_crane_blocked
    );
    let rel = (sol.eval.scrap - sol.plan.scrap_rate).abs() / sol.plan.scrap_rate;
    assert!(
        rel < 0.03,
        "sim scrap {} vs plan {}",
        sol.eval.scrap,
        sol.plan.scrap_rate
    );
    let rel = (sol.eval.income - sol.plan.income).abs() / sol.plan.income;
    assert!(
        rel < 0.05,
        "sim income {} vs plan {}",
        sol.eval.income,
        sol.plan.income
    );
    sol
}

#[test]
fn early_game_layout_is_valid() {
    let d = data();
    let sol = assert_valid(&d, &early(&d), Objective::Coins);
    assert_eq!(sol.blueprint.count("crane"), 1);
}

#[test]
fn mid_game_sorted_layout_is_valid() {
    let d = data();
    let sol = assert_valid(&d, &mid(&d), Objective::Coins);
    assert!(
        sol.blueprint.items.iter().any(|i| i.kind == Kind::Sorter),
        "mixed trunk needs a sorter"
    );
    assert!(sol.blueprint.count("mill") >= 1);
}

#[test]
fn late_game_with_filters_and_drones_is_valid() {
    let d = data();
    let st = late(&d);
    let sol = assert_valid(&d, &st, Objective::Coins);
    let drones: i32 = sol.plan.cranes.iter().map(|c| c.drones).sum();
    assert_eq!(drones, 4);
    assert!(sol.eval.drone_loads > 0.0);
    // scrap objective never delivers less than the coins objective
    let s2 = assert_valid(&d, &st, Objective::Scrap);
    assert!(s2.eval.scrap + 1e-6 >= sol.eval.scrap * 0.99);
}

#[test]
fn budget_is_respected() {
    let d = data();
    let st = mid(&d);
    let mut o = quick_opts(Objective::Roi);
    o.constraints.budget = Some(30000.0);
    let sol = solver::solve(&d, &st, &o).unwrap();
    assert!(sol.cost <= 30000.0);
    assert!(sol.violations.is_empty());
}

#[test]
fn simulation_matches_machine_math() {
    // one crane straight into one shredder and a seller: throughput = 1 / crane period
    let d = data();
    let st = early(&d);
    let sol = assert_valid(&d, &st, Objective::Coins);
    let period = 7.5;
    assert!(
        (sol.eval.crane_loads - 1.0 / period).abs() < 0.01,
        "{}",
        sol.eval.crane_loads
    );
}

#[test]
fn hiding_available_hides_them_everywhere() {
    let d = data();
    let st = mid(&d);
    let p = Progression::new(&d);
    let mut o = quick_opts(Objective::Coins);
    o.show_available = false;
    let sol = solver::solve(&d, &st, &o).unwrap();
    for u in &sol.upgrades {
        assert!(
            p.level(&st, &u.id) > 0,
            "available upgrade {} listed while hidden",
            u.id
        );
    }
    let text = sol.explanation.join("\n");
    for i in p.visible_upgrades(&st, true) {
        if p.visibility(&st, i) == Visibility::Available {
            assert!(
                !text.contains(&d.upgrades[i].name),
                "explanation names a hidden next-step upgrade"
            );
        }
    }
}

#[test]
fn imported_drone_history_is_replayed() {
    // The game's forecast replays each crane's last drone loads at its measured rate.
    use planner::sim::drones::DroneLog;
    let d = data();
    let st = late(&d);
    let sol = solver::solve(&d, &st, &quick_opts(Objective::Coins)).unwrap();
    let with_log = |group: i32| {
        let mut bp = sol.blueprint.clone();
        let mut total = 0.0;
        for it in bp.items.iter_mut().filter(|i| i.kind == Kind::Crane) {
            let n = it.setting >> 8;
            if n > 0 {
                it.drone_log = Some(DroneLog {
                    rate: 0.05 * n as f64,
                    assigned: n,
                    groups: vec![group; 32],
                    next: 0,
                });
                total += 0.05 * n as f64;
            }
        }
        let (ev, _) =
            solver::analyze_blueprint(&d, &st, &bp, &quick_opts(Objective::Coins)).unwrap();
        (ev, total)
    };
    let (metal, total) = with_log(0);
    assert!(total > 0.0);
    assert!(
        (metal.drone_loads - total).abs() / total < 0.03,
        "drone loads {} vs measured {}",
        metal.drone_loads,
        total
    );
    // raw rest scrap is worth less than processed metal
    let (rest, _) = with_log(3);
    assert!(
        metal.income > rest.income,
        "{} vs {}",
        metal.income,
        rest.income
    );
}

#[test]
fn metal_rich_drone_mix_is_planned_and_simulated() {
    let d = data();
    let mut st = mid(&d);
    st.levels.insert("robots".into(), 4);
    st.levels.insert("factory_drones".into(), 1);
    st.drone_rate_measured = Some(0.1);
    st.drone_mix = Some([30.0, 1.0, 1.0]);
    let sol = assert_valid(&d, &st, Objective::Coins);
    assert!(sol.eval.drone_loads > 0.0);
}

// ------------------------------------------------------------------------------ goals + guide

/// Buy `id` at `level`, buying its prerequisites first.
fn buy(d: &GameData, st: &mut PlayerState, id: &str, level: i32) {
    let p = Progression::new(d);
    if p.level(st, id) >= level {
        return;
    }
    let u = d
        .upgrades
        .iter()
        .find(|u| u.id == id)
        .unwrap_or_else(|| panic!("unknown upgrade {id}"))
        .clone();
    if u.needs_factory && id != "factory" {
        buy(d, st, "factory", 1);
    }
    if let Some(r) = u.requires.as_deref().filter(|r| !r.is_empty()) {
        buy(d, st, r, u.requires_level.max(1));
    }
    if let Some(r) = u.also_requires.as_deref().filter(|r| !r.is_empty()) {
        buy(d, st, r, 1);
    }
    p.set_level(st, id, level)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// Late state plus the machines beyond the basic chains (printer, assembly, vault, refinery, forge).
fn machines(d: &GameData) -> PlayerState {
    let mut st = late(d);
    for id in [
        "fab_printer",
        "fab_assembly",
        "fab_vault",
        "fab_refinery",
        "fab_forge",
    ] {
        buy(d, &mut st, id, 1);
    }
    st
}

/// Product names the state cannot make (stage >= 1), plus every forge stage but the current one.
fn hidden_goods(d: &GameData, st: &PlayerState) -> Vec<String> {
    use planner::data::MachineType;
    use planner::solver::plan::{chain, CAT_METAL, CAT_PLASTIC};
    let p = Progression::new(d);
    let stats = p.stats(st);
    let usable = p.usable_buildings(st, &stats);
    let mut ok: HashSet<String> = HashSet::new();
    let key_name = |k: (i32, &str, i32)| {
        d.products
            .iter()
            .find(|x| x.stage == k.0 && x.group == k.1 && x.variant == k.2)
            .map(|x| x.name.clone())
    };
    for (cat, g) in [(CAT_METAL, "Metal"), (CAT_PLASTIC, "Plastic")] {
        for (n, (id, _)) in chain(cat).iter().enumerate() {
            if !usable.contains(*id) {
                break;
            }
            if *id != "printer" {
                ok.extend(key_name((n as i32 + 1, g, 0)));
            }
        }
    }
    for m in [
        MachineType::Printer,
        MachineType::Assembly,
        MachineType::Hightech,
    ] {
        for j in p.usable_jobs(st, &stats, m) {
            let job = &d.factory.job_lists.for_machine(m)[j];
            ok.extend(d.product(&job.product).map(|x| x.name.clone()));
            for i in &job.inputs {
                ok.extend(d.product(&i.product).map(|x| x.name.clone()));
            }
        }
    }
    if usable.contains("refinery") {
        ok.extend(key_name((1, "Plastic", 0)));
        ok.extend(key_name((3, "Rest", 0)));
    }
    let mut v: Vec<String> = d
        .products
        .iter()
        .filter(|x| x.stage >= 1 && !ok.contains(&x.name))
        .map(|x| x.name.clone())
        .collect();
    let cur = st
        .forge
        .as_ref()
        .map(|f| f.stage.max(0) as usize)
        .unwrap_or(0);
    for (i, s) in d.factory.forge.stages.iter().enumerate() {
        if i != cur || !usable.contains("forge") {
            v.push(s.name.clone());
        }
    }
    v.retain(|n| n.len() > 3 && !ok.contains(n));
    v
}

#[test]
fn guide_never_mentions_locked_things() {
    let d = data();
    for st in [early(&d), mid(&d), late(&d), machines(&d)] {
        let g = planner::guide::build(&d, &st);
        assert!(!g.is_empty());
        let text = planner::guide::text(&g);
        for name in hidden_names(&d, &st, true)
            .into_iter()
            .chain(hidden_goods(&d, &st))
        {
            for s in &g {
                for (i, r) in s.rows.iter().enumerate() {
                    if r.text.contains(&name) || r.head.contains(&name) {
                        eprintln!(
                            "LEAK in section '{}' row {} (head {})",
                            s.title,
                            i,
                            r.head.contains(&name)
                        );
                    }
                }
            }
            assert!(!text.contains(&name), "guide leaks a hidden name");
        }
        // the building list only shows buildings the player can place
        let p = Progression::new(&d);
        let usable = p.usable_buildings(&st, &p.stats(&st));
        let names: HashSet<String> = d
            .buildings
            .iter()
            .filter(|b| usable.contains(&b.id))
            .map(|b| b.name.clone())
            .collect();
        let sec = g.iter().find(|s| s.title == "Your buildings").unwrap();
        for r in &sec.rows {
            assert!(names.contains(&r.head), "guide lists a locked building");
        }
    }
}

fn goal_opts(obj: Objective) -> Options {
    let mut o = quick_opts(obj);
    o.constraints.goals.forge = obj == Objective::Forge;
    o
}

#[test]
fn goal_objectives_are_valid_and_spoiler_free() {
    let d = data();
    let st = machines(&d);
    let p = Progression::new(&d);
    let stats = p.stats(&st);
    let usable = p.usable_buildings(&st, &stats);
    for obj in [Objective::Finds, Objective::Assembly, Objective::Forge] {
        let mut o = goal_opts(obj);
        if obj == Objective::Forge {
            o.constraints.goals.refineries = 1;
            o.constraints.goals.refinery_auto = false;
        }
        let sol = solver::solve(&d, &st, &o).unwrap();
        assert!(sol.violations.is_empty(), "{obj:?}: {:?}", sol.violations);
        for it in &sol.blueprint.items {
            assert!(usable.contains(&it.def), "layout uses a locked building");
        }
        let refused: f64 = sol.eval.items.iter().map(|i| i.refused).sum();
        assert!(refused < 1e-9, "{obj:?}: a machine refused cargo");
        let mut text = sol.explanation.join("\n");
        text.push_str(&solver::explain::roadmap(&sol.roadmap).join("\n"));
        text.push_str(&planner::report::json(&d, &sol));
        for name in hidden_names(&d, &st, true)
            .into_iter()
            .chain(hidden_goods(&d, &st))
        {
            assert!(!text.contains(&name), "{obj:?} output leaks '{name}'");
        }
        if obj == Objective::Finds && sol.plan.extras.finds_per_hour > 0.0 {
            assert!(sol.plan.extras.vaults > 0, "no vault planned");
            assert!(sol.eval.finds_sold < 1e-9, "a find reached a seller");
        }
        if obj == Objective::Assembly && sol.plan.assembly.is_some() {
            assert!(sol.eval.assembled > 0.0, "assembly bank never produced");
        }
        if obj == Objective::Forge && sol.plan.extras.forge_covered > 0 {
            let took: f64 = sol.eval.forge_took.iter().sum();
            assert!(took > 0.0, "forge never accepted a part");
        }
    }
}

fn mix_opts(prio: [planner::solver::plan::Priority; 5]) -> Options {
    let mut o = quick_opts(Objective::Mix);
    o.constraints.goals.mix = planner::solver::plan::Mix(prio);
    o.constraints.goals.follow(Objective::Mix);
    o
}

#[test]
fn combined_goals_are_met_together() {
    use planner::solver::plan::Priority::{First, High, Normal, Off};
    let d = data();
    let st = machines(&d);
    let mut o = mix_opts([High, First, High, Off, Off]);
    o.candidates = 6;
    let sol = solver::solve(&d, &st, &o).unwrap();
    assert!(sol.violations.is_empty(), "{:?}", sol.violations);
    assert_eq!(sol.tradeoff.len(), 3);
    // finds: every crane digs unfiltered into vaults, nothing reaches a seller
    let ex = &sol.plan.extras;
    assert!(ex.vaults > 0 && ex.filtered_cranes == 0);
    assert!(ex.finds_burned_per_hour < 1e-9 && sol.eval.finds_sold < 1e-9);
    // forge and income at the same time
    assert!(sol.eval.forge_took.iter().sum::<f64>() > 0.0);
    assert!(sol.eval.income > 0.0);
    assert!(sol.eval.income_filling.is_some());
    // everything on: still valid and spoiler free
    let sol = solver::solve(&d, &st, &mix_opts([High, First, Normal, Normal, Normal])).unwrap();
    assert!(sol.violations.is_empty(), "{:?}", sol.violations);
    let mut text = sol.explanation.join("\n");
    text.push_str(&planner::report::json(&d, &sol));
    for name in hidden_names(&d, &st, true)
        .into_iter()
        .chain(hidden_goods(&d, &st))
    {
        assert!(!text.contains(&name), "combined output leaks '{name}'");
    }
}

#[test]
fn combined_goals_ignore_locked_buildings() {
    use planner::solver::plan::{MixGoal, Priority::First};
    let d = data();
    let st = mid(&d);
    let sol = solver::solve(&d, &st, &mix_opts([First; 5])).unwrap();
    assert!(sol.violations.is_empty(), "{:?}", sol.violations);
    for t in &sol.tradeoff {
        assert!(matches!(t.goal, MixGoal::Coins | MixGoal::Scrap));
    }
    // only locked goals asked for: falls back to income
    use planner::solver::plan::Priority::Off;
    let sol = solver::solve(&d, &st, &mix_opts([Off, First, First, First, Off])).unwrap();
    assert_eq!(sol.tradeoff.len(), 1);
    assert_eq!(sol.tradeoff[0].goal, MixGoal::Coins);
}

#[test]
fn forge_taps_do_not_lower_long_run_income() {
    let d = data();
    let st = machines(&d);
    let base = solver::solve(&d, &st, &quick_opts(Objective::Coins)).unwrap();
    let mut o = quick_opts(Objective::Coins);
    o.constraints.goals.forge = true;
    let sol = solver::solve(&d, &st, &o).unwrap();
    assert!(sol.violations.is_empty(), "{:?}", sol.violations);
    assert!(sol.plan.extras.forge_covered > 0);
    assert!(sol.eval.income > 0.9 * base.eval.income);
}

#[test]
fn forge_stage_filled_under_old_needs_is_ready() {
    use planner::progression::ForgeProgress;
    use planner::solver::plan::Ctx;
    let d = data();
    let mut st = machines(&d);
    // an update lowered the needs: this save delivered more than the stage asks for now
    let mut delivered = vec![0; 11];
    for n in &d.factory.forge.stages[0].needs {
        delivered[n.good as usize] = n.count + 10;
    }
    st.forge = Some(ForgeProgress {
        stage: 0,
        delivered,
        ready: false,
    });
    let p = Progression::new(&d);
    let target = Ctx::new(&d, &p, &st).forge.unwrap();
    assert!(target.line.ready);
    assert_eq!(target.total_remaining(), 0);
    assert!(target.needs.iter().all(|n| n.delivered == n.needed));
    // the forge objective still gives a valid plan, without feeding the finished stage
    let sol = solver::solve(&d, &st, &goal_opts(Objective::Forge)).unwrap();
    assert!(sol.violations.is_empty(), "{:?}", sol.violations);
    assert!(sol.eval.forge_took.iter().sum::<f64>() < 1e-9);
}

// ------------------------------------------------------------------------ drones + refineries

#[test]
fn drone_upgrades_raise_planned_income() {
    let d = data();
    let mut st = late(&d);
    st.drone_rate_measured = None;
    let base = assert_valid(&d, &st, Objective::Coins);
    buy(&d, &mut st, "robot_speed", 3);
    buy(&d, &mut st, "robot_capacity", 1);
    let up = assert_valid(&d, &st, Objective::Coins);
    assert!(up.drone_rate > base.drone_rate * 2.0);
    assert!(up.eval.drone_loads > base.eval.drone_loads * 1.5);
    assert!(up.eval.income > base.eval.income * 1.1);
}

#[test]
fn upgrades_that_do_not_matter_have_no_payback() {
    let d = data();
    let mut st = late(&d);
    buy(&d, &mut st, "backpack", 1);
    let mut o = quick_opts(Objective::Coins);
    o.constraints.budget = Some(60_000.0);
    let sol = solver::solve(&d, &st, &o).unwrap();
    assert!(!sol.upgrades.is_empty());
    assert!(
        sol.upgrades.iter().all(|u| u.id != "backpack"),
        "an upgrade that does not touch the factory gets credit"
    );
}

#[test]
fn refineries_are_suggested_within_the_drum_supply() {
    use planner::solver::RefineryLimit;
    let d = data();
    let st = machines(&d);
    let solve = |drums: Option<f64>| {
        let mut o = goal_opts(Objective::Coins);
        o.constraints.goals.drums_per_hour = drums;
        let s = solver::solve(&d, &st, &o).unwrap();
        assert!(s.violations.is_empty(), "{:?}", s.violations);
        s
    };
    let none = solve(None);
    let a = none.refinery.as_ref().unwrap();
    assert_eq!((a.count, a.limit), (0, RefineryLimit::NoDrums));
    assert!(!a.supply.automatic);

    let one = solve(Some(a.drums_each * 1.5));
    let b = one.refinery.as_ref().unwrap();
    assert!(b.count <= 1 && one.plan.extras.refineries == b.count);
    assert!(one.plan.extras.drums_per_hour <= a.drums_each * 1.5 + 1e-9);

    let many = solve(Some(1000.0));
    let c = many.refinery.as_ref().unwrap();
    assert!(c.count >= 1, "refineries pay off with plenty of drums");
    assert_eq!(many.plan.extras.refineries, c.count);
    assert!(many.eval.income > none.eval.income);
    let best = c
        .steps
        .iter()
        .filter_map(|s| s.income)
        .fold(0.0f64, f64::max);
    assert!(many.eval.income > best * 0.99, "the best number is chosen");
}

// --------------------------------------------------------------------- shop + save writer

#[test]
fn upgrades_are_bought_when_they_leave_a_better_factory() {
    let d = data();
    let mut st = late(&d);
    st.drone_rate_measured = None;
    let p = Progression::new(&d);
    let mut o = quick_opts(Objective::Coins);
    o.constraints.budget = Some(400_000.0);
    o.show_available = false;
    let with = solver::solve(&d, &st, &o).unwrap();
    o.buy_upgrades = false;
    let without = solver::solve(&d, &st, &o).unwrap();
    assert!(with.violations.is_empty(), "{:?}", with.violations);
    let shop = with.shopping.as_ref().expect("nothing bought");
    assert!(!shop.purchases.is_empty());
    assert!(with.cost + shop.spent <= 400_000.0 + 1e-6);
    // only upgrades the player already owns (Available to Unlock is hidden here)
    for b in &shop.purchases {
        assert_eq!(
            p.visibility(&st, d.upgrade_index()[&b.id]),
            Visibility::Owned
        );
    }
    // never content the player has not unlocked
    let after = with.state(&st);
    assert_eq!(
        p.usable_buildings(&st, &p.stats(&st)),
        p.usable_buildings(&after, &p.stats(&after))
    );
    assert!(
        with.eval.income > without.eval.income,
        "{} vs {}",
        with.eval.income,
        without.eval.income
    );
    // the roadmap goes up
    assert!(!with.roadmap.is_empty());
    let mut last = 0.0;
    for r in &with.roadmap {
        assert!(r.income > last);
        last = r.income;
    }
}

/// A minimal v38 save with these upgrade levels and no buildings.
fn minimal_save(st: &PlayerState, coins: f64) -> String {
    let ups: Vec<serde_json::Value> = st
        .levels
        .iter()
        .map(|(id, l)| serde_json::json!({"id": id, "level": l}))
        .collect();
    format!(
        "{{\"wrecks\":[],\"version\":38,\"savedAt\":\"2026-12-13 12:00:00\",\"seed\":7,\"coins\":{coins},\"pricePercent\":100,\"deckOrder\":2,\"dronesParked\":0,\"upgrades\":{},\"lowered\":[],\"pieces\":[{{\"type\":\"x\",\"position\":{{\"x\":1.5,\"y\":2.25,\"z\":0.1}}}}],\"buildings\":[],\"factorySoldCoins\":12.5}}",
        serde_json::to_string(&ups).unwrap()
    )
}

#[test]
fn plans_are_written_into_the_save_and_can_be_undone() {
    use planner::save::{self, write};
    let d = data();
    let mut st = late(&d);
    st.drone_rate_measured = None;
    let dir = std::env::temp_dir().join(format!("lbp_write_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("save.json");
    let original = minimal_save(&st, 400_000.0);
    std::fs::write(&path, &original).unwrap();

    let s = save::read_save(&path).unwrap();
    let st = save::player_state(&d, &s);
    let mut o = quick_opts(Objective::Coins);
    o.constraints.budget = Some(s.coins);
    o.show_available = false;
    o.roadmap = false;
    let sol = solver::solve(&d, &st, &o).unwrap();
    let r = write::apply(&d, &path, &sol).unwrap();
    let spent = sol.cost + sol.shopping.as_ref().map_or(0.0, |s| s.spent);
    assert!((r.coins_after - (400_000.0 - spent)).abs() < 0.01);
    assert_eq!(r.placed, sol.blueprint.items.len());

    // the game reads it back as the plan: same buildings, coins and levels
    let w = save::read_save(&path).unwrap();
    let st2 = save::player_state(&d, &w);
    assert_eq!(st2.levels, sol.state(&st).levels);
    assert!((w.coins - r.coins_after).abs() < 0.01);
    let bp = save::blueprint(&d, &w);
    assert_eq!(bp.items.len(), sol.blueprint.items.len());
    for (a, b) in bp.items.iter().zip(&sol.blueprint.items) {
        assert_eq!((&a.def, a.x, a.z, a.rot & 3), (&b.def, b.x, b.z, b.rot & 3));
        assert_eq!(a.setting, b.first_setting.unwrap_or(b.setting));
    }
    // everything else is untouched, byte for byte
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(r#""pieces":[{"type":"x","position":{"x":1.5,"y":2.25,"z":0.1}}]"#));
    assert!(text.ends_with(r#""factorySoldCoins":12.5}"#));
    // the planned factory, read back from the save, earns what the plan said
    let (ev, notes) = solver::analyze_blueprint(&d, &st2, &bp, &o).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert!((ev.income - sol.eval.income).abs() / sol.eval.income < 0.02);

    // undo puts the original back
    write::restore_latest(&path).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    std::fs::remove_dir_all(&dir).ok();
}
