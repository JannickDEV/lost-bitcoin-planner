//! Static validation of a blueprint and its evaluation in the exact simulation.

use super::deck::Deck;
use super::layout::Blueprint;
use super::plan::Rates;
use crate::data::{cents, GameData, Kind};
use crate::progression::FactorySettings;
use crate::sim::{MixFeed, Sim};
use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct SimParams {
    pub warmup: f64,
    pub measure: f64,
    pub fps: f32,
}

impl Default for SimParams {
    fn default() -> Self {
        // Same horizon as the game's FactoryForecast (300 s warm-up, 600 s measured).
        SimParams {
            warmup: 300.0,
            measure: 600.0,
            fps: 60.0,
        }
    }
}

/// Build a simulation from a blueprint. Returns the sim and the building index per item.
pub fn build_sim(
    data: &GameData,
    deck: &Deck,
    settings: FactorySettings,
    rates: &Rates,
    bp: &Blueprint,
) -> Result<(Sim, Vec<usize>), String> {
    let feed = MixFeed::new(rates.mix, rates.filter, rates.raw_value)
        .with_drone_mix(rates.drone_mix)
        .with_find_share(rates.find_share());
    let mut sim = Sim::new(data, settings, Box::new(feed));
    sim.forge_line = rates.forge_line.clone();
    // a full tank, which lasts far longer than the measurement; drums that arrive keep it full
    sim.endless_fuel = rates.drums.automatic;
    sim.allowed = Some(deck.allowed_mask());
    sim.drones_active = rates.drones.total;
    sim.drone_per_drone = rates.drones.per_drone;
    sim.drone_unload_cap = rates.drones.unload_cap;
    let mut map = Vec::with_capacity(bp.items.len());
    for (i, it) in bp.items.iter().enumerate() {
        let def = sim
            .def_index(&it.def)
            .ok_or_else(|| format!("item {i}: unknown building"))?;
        let b = sim
            .place(def, it.x, it.z, it.rot)
            .map_err(|e| format!("item {i} ({}) at ({},{}): {e}", it.def, it.x, it.z))?;
        sim.set_setting(b, it.setting);
        if sim.kind(b) == Kind::Refinery {
            sim.buildings[b].fuel = data.factory.refinery.tank.max(1) as f32;
        }
        if let Some(l) = &it.drone_log {
            sim.drone_logs.insert(b, l.clone());
        }
        map.push(b);
    }
    Ok((sim, map))
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ItemStats {
    pub util: f64,
    pub blocked: f64,
    pub starved: f64,
    pub refused: f64,
    pub produced: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SoldLine {
    pub stage: i32,
    pub group: i32,
    pub variant: i32,
    pub per_second: f64,
    pub coins_per_second: f64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Eval {
    pub income: f64,
    pub scrap: f64,
    pub crane_loads: f64,
    pub drone_loads: f64,
    pub seconds: f64,
    pub items: Vec<ItemStats>,
    pub sold: Vec<SoldLine>,
    pub max_crane_blocked: f64,
    /// Assembled parts per second.
    pub assembled: f64,
    /// Finds per second kept by vaults / burned by sellers.
    pub finds_kept: f64,
    pub finds_sold: f64,
    /// Items per second the tool forge took, per forge good (while it still needed them).
    pub forge_took: Vec<f64>,
    /// Coins per second while the forge stage fills, when the layout feeds the forge. Every
    /// other value (except `forge_took`) describes the factory once the stage is full.
    pub income_filling: Option<f64>,
}

pub fn evaluate(
    data: &GameData,
    deck: &Deck,
    settings: FactorySettings,
    rates: &Rates,
    bp: &Blueprint,
    p: SimParams,
) -> Result<Eval, String> {
    let (mut sim, map) = build_sim(data, deck, settings, rates, bp)?;
    let feeds_forge = bp.items.iter().any(|i| i.kind == Kind::Forge)
        && rates.forge_line.as_ref().is_some_and(|l| !l.ready);
    if !feeds_forge {
        sim.run(p.warmup, p.fps);
        sim.reset_metrics();
        sim.run(p.measure, p.fps);
        return Ok(eval_of(&sim, &map, rates, p.measure.max(1e-9)));
    }
    for (it, &b) in bp.items.iter().zip(&map) {
        if let Some(s) = it.first_setting {
            sim.set_setting(b, s);
        }
    }
    sim.run(p.warmup, p.fps);
    sim.reset_metrics();
    // measure forge intake from the stage's real starting point
    sim.forge_line = rates.forge_line.clone();
    sim.run(p.measure, p.fps);
    let filling = eval_of(&sim, &map, rates, p.measure.max(1e-9));
    // the stage fills once; afterwards every tap refuses and the factory sells everything
    if let Some(l) = sim.forge_line.as_mut() {
        l.ready = true;
    }
    for (it, &b) in bp.items.iter().zip(&map) {
        if it.first_setting.is_some() {
            sim.set_setting(b, it.setting);
        }
    }
    sim.run(p.warmup, p.fps);
    sim.reset_metrics();
    sim.run(p.measure, p.fps);
    let mut e = eval_of(&sim, &map, rates, p.measure.max(1e-9));
    e.forge_took = filling.forge_took;
    e.income_filling = Some(filling.income);
    Ok(e)
}

pub fn eval_of(sim: &Sim, map: &[usize], rates: &Rates, t: f64) -> Eval {
    let mut e = Eval {
        seconds: t,
        ..Default::default()
    };
    for (&(stage, group, variant), k) in &sim.sold_by_kind {
        if k.count == 0 {
            continue;
        }
        let unit = k.value / k.count as f64;
        let coins = k.count as f64 * cents(rates.furnace_eff * unit);
        e.income += coins / t;
        e.sold.push(SoldLine {
            stage,
            group,
            variant,
            per_second: k.count as f64 / t,
            coins_per_second: coins / t,
        });
    }
    for &b in map {
        let m = &sim.buildings[b].metrics;
        if sim.kind(b) == Kind::Crane {
            e.crane_loads += m.handed as f64 / t;
            e.drone_loads += m.drone_loads as f64 / t;
            e.max_crane_blocked = e.max_crane_blocked.max(m.blocked / t);
        }
        e.items.push(ItemStats {
            util: m.working / t,
            blocked: m.blocked / t,
            starved: m.starved / t,
            refused: m.refused / t,
            produced: m.produced,
        });
    }
    for &b in map {
        if sim.kind(b) == Kind::Assembler {
            e.assembled += sim.buildings[b].metrics.produced as f64 / t;
        }
    }
    e.finds_kept = sim.finds_kept as f64 / t;
    e.finds_sold = sim.finds_sold as f64 / t;
    // a good that was complete before the end is averaged over the time it took, not the whole run
    e.forge_took = (0..sim.forge_took.len())
        .map(|g| {
            let full = sim.forge_line.as_ref().is_some_and(|l| l.remaining(g) == 0);
            let span = if full && sim.forge_last[g] > 1.0 {
                sim.forge_last[g].min(t)
            } else {
                t
            };
            sim.forge_took[g] as f64 / span
        })
        .collect();
    e.scrap = e.crane_loads + e.drone_loads;
    e
}

/// Static rule check. Returns a list of violations (empty = valid).
pub fn check(
    data: &GameData,
    deck: &Deck,
    settings: FactorySettings,
    rates: &Rates,
    bp: &Blueprint,
    max_cranes: usize,
) -> Vec<String> {
    let mut errs = Vec::new();
    let (sim, map) = match build_sim(data, deck, settings, rates, bp) {
        Ok(v) => v,
        Err(e) => return vec![e],
    };
    // masts / landing / zones per cell
    for (i, it) in bp.items.iter().enumerate() {
        let b = map[i];
        let def = sim.defn(b);
        let (fx, fz) = def.footprint(it.rot);
        for z in it.z..it.z + fz {
            for x in it.x..it.x + fx {
                if !deck.can_build(x, z) {
                    errs.push(format!(
                        "item {i} ({}) covers unbuildable cell ({x},{z})",
                        it.def
                    ));
                }
            }
        }
    }
    // cranes: edge, spacing, count
    let cranes: Vec<usize> = (0..bp.items.len())
        .filter(|&i| bp.items[i].kind == Kind::Crane)
        .collect();
    if cranes.len() > max_cranes {
        errs.push(format!(
            "{} cranes exceed the unlocked maximum {}",
            cranes.len(),
            max_cranes
        ));
    }
    let centres: Vec<(f32, f32)> = cranes
        .iter()
        .map(|&i| {
            let it = &bp.items[i];
            let (fx, fz) = sim.defn(map[i]).footprint(it.rot);
            if deck.crane_edge_ok(it.x, it.z, fx, fz).is_none() {
                errs.push(format!("crane {i} is too far from a deck edge"));
            }
            deck.world_center(it.x, it.z, fx, fz)
        })
        .collect();
    for a in 0..centres.len() {
        for b in a + 1..centres.len() {
            if deck.cranes_too_close(centres[a], centres[b]) {
                errs.push(format!(
                    "cranes {} and {} are closer than the minimum spacing",
                    cranes[a], cranes[b]
                ));
            }
        }
    }
    // Which scrap categories (bit 0 Metal, 1 Plastic, 2 Rest) can reach each building: start at
    // the cranes (their filter, if any) and follow every connected output; sorters pass each
    // category only to its own exit. Machines keep the category of what they process.
    let nb = map.iter().copied().max().map(|m| m + 1).unwrap_or(0);
    let mut reach = vec![0u8; nb];
    for (i, it) in bp.items.iter().enumerate() {
        if it.kind == Kind::Crane {
            reach[map[i]] = match it.setting & 0xFF {
                1 if rates.filter => 1,
                2 if rates.filter => 2,
                _ => 7,
            };
        }
    }
    let mut changed = true;
    let mut passes = 0;
    while changed && passes < 4 * nb + 8 {
        changed = false;
        passes += 1;
        for (i, it) in bp.items.iter().enumerate() {
            let b = map[i];
            let m = reach[b];
            if m == 0 {
                continue;
            }
            for (k, &(x, z, d)) in sim.feed_targets(b).iter().enumerate() {
                let pass = if it.kind == Kind::Sorter {
                    (0..3)
                        .filter(|&c| {
                            let w = (it.setting >> (2 * c)) & 3;
                            (if w > 2 { 0 } else { w }) as usize == k
                        })
                        .fold(0u8, |a, c| a | (1 << c))
                        & m
                } else {
                    m
                };
                if pass == 0 {
                    continue;
                }
                if let Some(t) = sim.at(x, z) {
                    if t != b
                        && t < nb
                        && sim.enters(t, x, z, d) >= 0
                        && reach[t] | pass != reach[t]
                    {
                        reach[t] |= pass;
                        changed = true;
                    }
                }
            }
        }
    }
    // port connectivity
    for (i, it) in bp.items.iter().enumerate() {
        let b = map[i];
        let kind = sim.kind(b);
        if matches!(kind, Kind::Seller | Kind::Forge) {
            continue;
        }
        let targets = sim.feed_targets(b);
        let accepts = |&(x, z, d): &(i32, i32, i32)| -> bool {
            let fx = x - crate::sim::DIR_X[d as usize];
            let fz = z - crate::sim::DIR_Z[d as usize];
            let _ = (fx, fz);
            match sim.at(x, z) {
                Some(t) if t != b => sim.enters(t, x, z, d) >= 0,
                _ => false,
            }
        };
        match kind {
            Kind::Splitter | Kind::Sorter => {
                let ok: Vec<bool> = targets.iter().map(accepts).collect();
                if !ok.iter().any(|&x| x) {
                    errs.push(format!(
                        "item {i} ({}) at ({},{}) has no connected output",
                        it.def, it.x, it.z
                    ));
                }
                // A splitter skips outputs that refuse (round-robin over the others), so only a
                // sorter exit that some arriving category is routed to must be connected.
                if kind == Kind::Sorter {
                    for cat in 0..3 {
                        if reach[b] & (1 << cat) == 0 {
                            continue;
                        }
                        let way = (it.setting >> (2 * cat)) & 3;
                        let k = if way > 2 { 0 } else { way as usize };
                        if !ok[k] {
                            errs.push(format!(
                                "sorter {i}: {} scrap is routed to an exit that leads nowhere",
                                ["Metal", "Plastic", "Rest"][cat]
                            ));
                        }
                    }
                }
            }
            _ => {
                for t in &targets {
                    // a crossing only passes items on in the direction they arrive in
                    if kind == Kind::Crossing {
                        let (cx, cz) = (
                            t.0 - crate::sim::DIR_X[t.2 as usize],
                            t.1 - crate::sim::DIR_Z[t.2 as usize],
                        );
                        let (sx, sz) = (
                            cx - crate::sim::DIR_X[t.2 as usize],
                            cz - crate::sim::DIR_Z[t.2 as usize],
                        );
                        let fed = match sim.at(sx, sz) {
                            Some(src) if src != b => sim
                                .feed_targets(src)
                                .iter()
                                .any(|&(x, z, d)| (x, z, d) == (cx, cz, t.2)),
                            _ => false,
                        };
                        if !fed {
                            continue;
                        }
                    }
                    if !accepts(t) {
                        errs.push(format!("item {i} ({}) at ({},{}) rot {} outputs into ({},{}) which does not accept it", it.def, it.x, it.z, it.rot, t.0, t.1));
                    }
                }
            }
        }
    }
    for &(x, z) in &bp.keepouts {
        if sim.at(x, z).is_some() {
            errs.push(format!("keep-out cell ({x},{z}) is occupied"));
        }
    }
    errs
}
