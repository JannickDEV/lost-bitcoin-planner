//! Analytic rate model and candidate-plan enumeration.
//!
//! Everything here is derived from the extracted simulation (see `sim/`):
//! * crane cycle `max(0.5, CraneSeconds)`, one load (value `craneLoadValue`) per cycle;
//! * drone deliveries per crane (see `sim::drones`);
//! * machine cycle `seconds(def, setting) * MachineTime`, output value `valueFactor * input`
//!   (printers: job price);
//! * sale value `Cents(FurnaceEfficiency * value)` per item.
//!
//! The plan only decides *what* to build (terminal stage per category, machine counts, crane
//! filters and drone assignment). `layout` turns a plan into coordinates and `sim` measures it.

use crate::data::{cents, stat, GameData, MachineType};
use crate::progression::{PlayerState, Progression};
use crate::sim::drones::DroneModel;
use crate::sim::RawMix;
use serde::Serialize;

pub const CAT_METAL: usize = 0;
pub const CAT_PLASTIC: usize = 1;
pub const CAT_REST: usize = 2;
pub const CAT_NAMES: [&str; 3] = ["Metal", "Plastic", "Rest"];

/// Target utilisation used to size machine banks (the simulation confirms the result).
pub const TARGET_UTIL: f64 = 0.92;
/// Fraction of the belt capacity a single trunk/feed line may carry.
pub const BELT_FILL: f64 = 0.85;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Objective {
    /// Maximise coins per second.
    Coins,
    /// Maximise delivered scrap loads per second.
    Scrap,
    /// Best return on investment inside the budget (and next-upgrade payback).
    Roi,
}

impl Objective {
    pub fn label(self) -> &'static str {
        match self {
            Objective::Coins => "Max Coins/s",
            Objective::Scrap => "Max Scrap Throughput/s",
            Objective::Roi => "Best ROI / Next-Upgrade Payback",
        }
    }
}

/// Inputs of the rate model, all taken from the player's computed stats.
#[derive(Debug, Clone, Serialize)]
pub struct Rates {
    pub crane_period: f64,
    pub machine_time: f64,
    pub belt_speed: f64,
    pub furnace_eff: f64,
    pub raw_value: f64,
    pub max_cranes: usize,
    pub open_zones: i32,
    pub filter: bool,
    pub splitters: bool,
    pub mergers: bool,
    pub drones: DroneModel,
    pub mix: RawMix,
    /// Category mix of drone loads on unfiltered cranes (from the save's drone history when
    /// known; drones take what lies near the crane, so this is rarely even).
    pub drone_mix: RawMix,
    /// Share of a filtered crane's lifts that match its filter (the rest is put aside). This is a
    /// property of the heap around the crane, not a game constant; 1.0 = matching scrap on top.
    pub filter_hit: f64,
}

impl Rates {
    pub fn from_state(
        data: &GameData,
        prog: &Progression,
        st: &PlayerState,
        stats: &[f32],
    ) -> Rates {
        let fs = prog.factory_settings(stats);
        Rates {
            crane_period: (data.factory.sim.crane_min_period.max(fs.crane_seconds)) as f64,
            machine_time: fs.machine_time as f64,
            belt_speed: fs.belt_speed as f64,
            furnace_eff: stats[stat::FURNACE_EFFICIENCY] as f64,
            raw_value: data.factory.sim.raw_value,
            max_cranes: prog.max_cranes(stats).max(0) as usize,
            open_zones: prog.open_zones(stats),
            filter: prog.crane_filter_available(stats),
            splitters: prog.usable_kind(st, stats, crate::data::Kind::Splitter),
            mergers: prog.usable_kind(st, stats, crate::data::Kind::Merger),
            drones: DroneModel::from_stats(data, stats, st.drones_parked, st.drone_rate_measured),
            mix: RawMix::default(),
            drone_mix: st
                .drone_mix
                .map(|m| RawMix {
                    metal: m[0],
                    plastic: m[1],
                    rest: m[2],
                    aside: 0.0,
                })
                .unwrap_or_default(),
            filter_hit: 1.0,
        }
    }

    /// Sale value of one item of `value` (`Cents(FurnaceEfficiency * value)`).
    pub fn sale(&self, value: f64) -> f64 {
        cents(self.furnace_eff * value)
    }

    /// Loads per second delivered by one crane with `drones` assigned.
    pub fn crane_rate(&self, drones: i32) -> f64 {
        1.0 / self.crane_period + self.drones.loads_per_second(drones)
    }

    /// Loads per second per category (Metal, Plastic, Rest) of one crane with `drones` assigned.
    /// `filter` = the crane's category filter; filtered cranes put mismatches aside
    /// (`filter_hit`), drones only ever pick matching items.
    pub fn crane_flows(&self, drones: i32, filter: Option<usize>) -> [f64; 3] {
        let own = 1.0 / self.crane_period;
        let dr = self.drones.loads_per_second(drones);
        match filter {
            Some(cat) => {
                let mut f = [0.0; 3];
                f[cat.min(2)] = own * self.filter_hit + dr;
                f
            }
            None => {
                let m = self.mix.normalized();
                let ms = (m[0] + m[1] + m[2]).max(1e-12);
                let d = self.drone_mix.normalized();
                let ds = (d[0] + d[1] + d[2]).max(1e-12);
                [0, 1, 2].map(|i| own * m[i] / ms + dr * d[i] / ds)
            }
        }
    }

    /// Belt throughput in items per second (one item per cell transit).
    pub fn belt_capacity(&self) -> f64 {
        self.belt_speed
    }
}

/// One processing stage (a bank of identical machines).
#[derive(Debug, Clone, Serialize)]
pub struct StagePlan {
    pub def: String,
    pub setting: i32,
    pub count: usize,
    /// Seconds per item for one machine.
    pub cycle: f64,
    /// Items per second entering the stage.
    pub in_rate: f64,
    /// Planned utilisation `in_rate * cycle / count`.
    pub util: f64,
    /// Value of the item leaving the stage.
    pub out_value: f64,
}

/// A processing line for one scrap category (or a raw-sale line).
#[derive(Debug, Clone, Serialize)]
pub struct LinePlan {
    pub cat: usize,
    pub stages: Vec<StagePlan>,
    pub rate: f64,
    /// Value of the product leaving the line (before the furnace-efficiency sale factor).
    pub value: f64,
    /// Product key (stage, group, variant) as sold.
    pub product: (i32, i32, i32),
}

/// A trunk: a set of cranes whose loads share one belt, optionally sorted into per-category lines.
#[derive(Debug, Clone, Serialize)]
pub struct GroupPlan {
    /// Indices into `Plan::cranes`.
    pub cranes: Vec<usize>,
    /// Category filter shared by the group's cranes (None = mixed trunk with a sorter).
    pub filter: Option<usize>,
    pub lines: Vec<LinePlan>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CranePlan {
    pub drones: i32,
    pub filter: Option<usize>,
    /// Fixed position (x, z, rot) for cranes that must stay where they are.
    pub fixed: Option<(i32, i32, i32)>,
}

impl CranePlan {
    /// Building setting the game stores for this crane (filter in the low byte, drones << 8).
    pub fn setting(&self) -> i32 {
        let f = match self.filter {
            Some(CAT_METAL) => 1,
            Some(CAT_PLASTIC) => 2,
            _ => 0,
        };
        f | (self.drones.max(0) << 8)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub label: String,
    pub cranes: Vec<CranePlan>,
    pub groups: Vec<GroupPlan>,
    /// Analytic coins per second.
    pub income: f64,
    /// Analytic delivered loads per second.
    pub scrap_rate: f64,
    /// Building cost (cranes included) at the player's price level.
    pub cost: f64,
    pub machines: usize,
}

/// Recipe chain of one category: (building id, setting) per stage, in order.
pub fn chain(cat: usize) -> &'static [(&'static str, i32)] {
    match cat {
        CAT_METAL => &[("shredder", 0), ("smelter", 0), ("mill", 0)],
        CAT_PLASTIC => &[
            ("shredder", 1),
            ("former", 0),
            ("extruder", 0),
            ("printer", 0),
        ],
        _ => &[],
    }
}

/// Everything the enumerator needs to know about unlocks and prices.
pub struct Ctx<'a> {
    pub data: &'a GameData,
    pub rates: Rates,
    pub usable: std::collections::HashSet<String>,
    pub printer_jobs: Vec<usize>,
    pub price_percent: i32,
}

impl<'a> Ctx<'a> {
    pub fn new(data: &'a GameData, prog: &Progression<'a>, st: &PlayerState) -> Ctx<'a> {
        let stats = prog.stats(st);
        Ctx {
            data,
            rates: Rates::from_state(data, prog, st, &stats),
            usable: prog.usable_buildings(st, &stats),
            printer_jobs: prog.usable_jobs(st, &stats, MachineType::Printer),
            price_percent: st.price_percent,
        }
    }

    pub fn cost_of(&self, id: &str) -> f64 {
        // `FactoryManager.PriceOf` = `Upgrades.Priced(def.cost)` (difficulty price level), no
        // scaling with the number owned (factory_build.md §3).
        let c = self.data.building(id).map(|b| b.cost).unwrap_or(0.0);
        if self.price_percent == 100 || c <= 0.0 {
            c
        } else {
            crate::data::round_price(self.price_percent as f64 * c / 100.0)
        }
    }

    fn def_seconds(&self, id: &str, setting: i32) -> f64 {
        let b = self.data.building(id).unwrap();
        if b.machine == MachineType::Printer {
            let j = &self.data.factory.job_lists.printer[setting.max(0) as usize];
            if j.seconds > 0.0 {
                return j.seconds as f64 * self.rates.machine_time;
            }
        }
        b.seconds as f64 * self.rates.machine_time
    }

    /// Terminal options per category: (number of stages, printer job or -1).
    pub fn terminal_options(&self, cat: usize) -> Vec<(usize, i32)> {
        let ch = chain(cat);
        let mut v = vec![(0usize, -1)];
        for (n, (id, _)) in ch.iter().enumerate() {
            if !self.usable.contains(*id) {
                break;
            }
            if *id == "printer" {
                for &j in &self.printer_jobs {
                    v.push((n + 1, j as i32));
                }
            } else {
                v.push((n + 1, -1));
            }
        }
        v
    }

    /// Build a line for `cat` processing `rate` loads/s up to `stages` stages.
    pub fn line(&self, cat: usize, rate: f64, stages: usize, job: i32) -> LinePlan {
        let raw = self.rates.raw_value;
        let group = match cat {
            CAT_METAL => 0,
            CAT_PLASTIC => 2,
            _ => 3,
        };
        let mut value = raw;
        let mut out = Vec::new();
        let mut product = (0, group, 0);
        for (n, (id, setting)) in chain(cat).iter().enumerate().take(stages) {
            let setting = if *id == "printer" {
                job.max(0)
            } else {
                *setting
            };
            let b = self.data.building(id).unwrap();
            let cycle = self.def_seconds(id, setting);
            value = if *id == "printer" {
                self.data.factory.job_lists.printer[setting as usize].price
            } else {
                b.value_factor as f64 * value
            };
            let count = ((rate * cycle / TARGET_UTIL).ceil() as usize).max(1);
            out.push(StagePlan {
                def: id.to_string(),
                setting,
                count,
                cycle,
                in_rate: rate,
                util: rate * cycle / count as f64,
                out_value: value,
            });
            product = (
                n as i32 + 1,
                group,
                if *id == "printer" { setting } else { 0 },
            );
        }
        LinePlan {
            cat,
            stages: out,
            rate,
            value,
            product,
        }
    }
}

/// Split `total` cranes' worth of rate into trunks that each fit on one belt.
fn trunk_split(n: usize, per_crane: f64, cap: f64) -> usize {
    if n == 0 {
        return 0;
    }
    let per_trunk = ((cap * BELT_FILL / per_crane.max(1e-9)).floor() as usize).max(1);
    n.div_ceil(per_trunk)
}

/// Inputs of the enumerator besides the player state.
#[derive(Debug, Clone, Serialize)]
pub struct Constraints {
    pub objective: Objective,
    pub budget: Option<f64>,
    pub max_machines: Option<usize>,
    /// Existing cranes that must stay (x, z, rot, drones, setting).
    pub fixed_cranes: Vec<(i32, i32, i32, i32, i32)>,
    /// Use exactly this many cranes (None = up to the unlocked maximum).
    pub crane_count: Option<usize>,
}

impl Default for Constraints {
    fn default() -> Self {
        Constraints {
            objective: Objective::Coins,
            budget: None,
            max_machines: None,
            fixed_cranes: vec![],
            crane_count: None,
        }
    }
}

/// Distribute `total` drones over `n` cranes (round-robin, respecting the per-crane cap).
pub fn spread_drones(total: i32, n: usize, cap: i32) -> Vec<i32> {
    let mut v = vec![0; n];
    if n == 0 {
        return v;
    }
    let mut left = total.max(0);
    let mut i = 0;
    let mut stuck = 0;
    while left > 0 && stuck < n {
        if v[i] < cap {
            v[i] += 1;
            left -= 1;
            stuck = 0;
        } else {
            stuck += 1;
        }
        i = (i + 1) % n;
    }
    v
}

/// Sale value of one raw load of each category at the chosen terminal stages.
pub fn load_values(ctx: &Ctx, term_m: (usize, i32), term_p: (usize, i32)) -> [f64; 3] {
    let r = &ctx.rates;
    [
        r.sale(ctx.line(CAT_METAL, 0.0, term_m.0, term_m.1).value),
        r.sale(ctx.line(CAT_PLASTIC, 0.0, term_p.0, term_p.1).value),
        r.sale(r.raw_value),
    ]
}

/// Drone assignment: drones are worth the same number of loads on every crane, so each drone goes
/// to the crane whose loads are worth most (filtered cranes carry only their category; drones use
/// the crane's filter), spreading evenly inside a class and respecting the per-crane unload limit.
/// Cranes are indexed metal-filtered first, then plastic-filtered, then unfiltered.
pub fn assign_drones(
    ctx: &Ctx,
    n: usize,
    n_metal: usize,
    n_plastic: usize,
    term_m: (usize, i32),
    term_p: (usize, i32),
) -> Vec<i32> {
    let r = &ctx.rates;
    let v = load_values(ctx, term_m, term_p);
    // value of one drone load: drones follow the filter and never put items aside
    let mix = r.drone_mix.normalized();
    let mixed =
        (mix[0] * v[0] + mix[1] * v[1] + mix[2] * v[2]) / (mix[0] + mix[1] + mix[2]).max(1e-12);
    let value = |i: usize| {
        if i < n_metal {
            v[0]
        } else if i < n_metal + n_plastic {
            v[1]
        } else {
            mixed
        }
    };
    let mut d = vec![0i32; n];
    for _ in 0..r.drones.total.max(0) {
        let best = (0..n)
            .filter(|&i| d[i] < r.drones.per_crane_cap)
            .max_by(|&a, &b| {
                value(a)
                    .partial_cmp(&value(b))
                    .unwrap()
                    .then(d[b].cmp(&d[a]))
                    .then(b.cmp(&a))
            });
        match best {
            Some(i) => d[i] += 1,
            None => break,
        }
    }
    d
}

/// Enumerate candidate plans, best first for the chosen objective.
pub fn enumerate(ctx: &Ctx, cons: &Constraints) -> Vec<Plan> {
    let r = &ctx.rates;
    let max_c = r.max_cranes.max(cons.fixed_cranes.len());
    if max_c == 0 {
        return vec![];
    }
    let counts: Vec<usize> = match cons.crane_count {
        Some(c) => vec![c.clamp(cons.fixed_cranes.len().max(1), max_c)],
        None => (cons.fixed_cranes.len().max(1)..=max_c).collect(),
    };
    let term_m = ctx.terminal_options(CAT_METAL);
    let term_p = ctx.terminal_options(CAT_PLASTIC);
    let mut plans = Vec::new();
    for &n in &counts {
        // filter assignments: (#metal-filtered, #plastic-filtered); the rest are unfiltered
        let mut assigns = vec![(0usize, 0usize)];
        if r.filter {
            assigns.clear();
            for m in 0..=n {
                for p in 0..=(n - m) {
                    assigns.push((m, p));
                }
            }
        }
        for &(nm, np) in &assigns {
            for &(sm, jm) in &term_m {
                for &(sp, jp) in &term_p {
                    let drones = assign_drones(ctx, n, nm, np, (sm, jm), (sp, jp));
                    if let Some(p) = build_plan(ctx, cons, n, &drones, nm, np, (sm, jm), (sp, jp)) {
                        plans.push(p);
                    }
                }
            }
        }
    }
    plans.retain(|p| cons.budget.map(|b| p.cost <= b + 1e-6).unwrap_or(true));
    plans.retain(|p| cons.max_machines.map(|m| p.machines <= m).unwrap_or(true));
    sort_plans(&mut plans, cons.objective);
    plans
}

pub fn sort_plans(plans: &mut [Plan], obj: Objective) {
    plans.sort_by(|a, b| {
        let ka = plan_key(a, obj);
        let kb = plan_key(b, obj);
        kb.partial_cmp(&ka)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.cost.partial_cmp(&b.cost).unwrap())
    });
}

/// Score used for ranking (higher is better).
pub fn plan_key(p: &Plan, obj: Objective) -> (f64, f64) {
    match obj {
        Objective::Coins => (round6(p.income), -p.cost),
        Objective::Scrap => (round6(p.scrap_rate), round6(p.income)),
        Objective::Roi => {
            // income per coin invested, tie-broken by income
            (
                round6(p.income / p.cost.max(1.0) * 3600.0),
                round6(p.income),
            )
        }
    }
}

fn round6(x: f64) -> f64 {
    (x * 1e6).round() / 1e6
}

#[allow(clippy::too_many_arguments)]
fn build_plan(
    ctx: &Ctx,
    cons: &Constraints,
    n: usize,
    drones: &[i32],
    n_metal: usize,
    n_plastic: usize,
    term_m: (usize, i32),
    term_p: (usize, i32),
) -> Option<Plan> {
    let r = &ctx.rates;
    // Cranes: fixed ones first (their stored filter/drones become plan variables unless fixed).
    let mut cranes = Vec::new();
    for i in 0..n {
        let filter = if i < n_metal {
            Some(CAT_METAL)
        } else if i < n_metal + n_plastic {
            Some(CAT_PLASTIC)
        } else {
            None
        };
        let fixed = cons
            .fixed_cranes
            .get(i)
            .map(|&(x, z, rot, _, _)| (x, z, rot));
        cranes.push(CranePlan {
            drones: drones[i],
            filter,
            fixed,
        });
    }
    // Skip filter assignments that send a category to a line that would only sell raw while an
    // unfiltered crane would do as well (keeps the search small without losing optima).
    if n_metal > 0 && term_m.0 == 0 {
        return None;
    }
    if n_plastic > 0 && term_p.0 == 0 {
        return None;
    }
    // A category nobody delivers needs no processing choice: keep only its first option.
    let mixed_cranes = n - n_metal - n_plastic;
    if n_metal == 0 && mixed_cranes == 0 && term_m.0 != 0 {
        return None;
    }
    if n_plastic == 0 && mixed_cranes == 0 && term_p.0 != 0 {
        return None;
    }
    let mut groups = Vec::new();
    let cap = r.belt_capacity();
    // Filtered groups (one category each) and the mixed group.
    let mut make_groups = |idx: Vec<usize>, filter: Option<usize>| {
        if idx.is_empty() {
            return;
        }
        let per = idx
            .iter()
            .map(|&i| r.crane_rate(cranes[i].drones))
            .sum::<f64>()
            / idx.len() as f64;
        let trunks = if r.splitters || idx.len() == 1 {
            trunk_split(idx.len(), per, cap)
        } else {
            idx.len()
        };
        let per_trunk = idx.len().div_ceil(trunks);
        for chunk in idx.chunks(per_trunk) {
            let mut flows = [0.0f64; 3];
            for &i in chunk {
                let f = r.crane_flows(cranes[i].drones, filter);
                for c in 0..3 {
                    flows[c] += f[c];
                }
            }
            let mut lines = Vec::new();
            match filter {
                Some(cat) => {
                    let t = if cat == CAT_METAL { term_m } else { term_p };
                    lines.push(ctx.line(cat, flows[cat], t.0, t.1));
                }
                None => {
                    for cat in 0..3 {
                        let cr = flows[cat];
                        if cr <= 1e-12 {
                            continue;
                        }
                        let t = match cat {
                            CAT_METAL => term_m,
                            CAT_PLASTIC => term_p,
                            _ => (0, -1),
                        };
                        lines.push(ctx.line(cat, cr, t.0, t.1));
                    }
                }
            }
            groups.push(GroupPlan {
                cranes: chunk.to_vec(),
                filter,
                lines,
            });
        }
    };
    make_groups((0..n_metal).collect(), Some(CAT_METAL));
    make_groups((n_metal..n_metal + n_plastic).collect(), Some(CAT_PLASTIC));
    make_groups((n_metal + n_plastic..n).collect(), None);

    // Without splitters a stage can only hold one machine per line.
    if !r.splitters
        && groups
            .iter()
            .any(|g| g.lines.iter().any(|l| l.stages.iter().any(|s| s.count > 1)))
    {
        // keep the plan but cap at one machine per stage: throughput is then capacity-limited
        for g in groups.iter_mut() {
            for l in g.lines.iter_mut() {
                let mut rate = l.rate;
                for s in l.stages.iter_mut() {
                    s.count = 1;
                    rate = rate.min(1.0 / s.cycle);
                    s.util = (s.in_rate * s.cycle).min(1.0);
                }
                l.rate = rate;
            }
        }
    }

    let mut income = 0.0;
    let mut scrap = 0.0;
    let mut machines = 0;
    let mut cost = 0.0;
    for g in &groups {
        // mixed trunk with a sorter; filtered trunks feed the line directly
        if g.filter.is_none() {
            cost += ctx.cost_of("sorter");
        }
        for l in &g.lines {
            income += l.rate * r.sale(l.value);
            scrap += l.rate;
            cost += ctx.cost_of("seller");
            for s in &l.stages {
                machines += s.count;
                cost += s.count as f64 * ctx.cost_of(&s.def);
                if s.count > 1 {
                    cost += s.count as f64 * (ctx.cost_of("splitter") + 3.0 * ctx.cost_of("belt"));
                }
            }
        }
    }
    // Filtered cranes put mismatches aside; those cycles deliver nothing.
    cost += n as f64 * ctx.cost_of("crane");
    cost -= cons.fixed_cranes.len().min(n) as f64 * ctx.cost_of("crane");
    cost += 20.0 * groups.len() as f64 * ctx.cost_of("belt");
    let mut label = format!("{} crane(s)", n);
    if n_metal + n_plastic > 0 {
        label += &format!(" ({}M/{}P filtered)", n_metal, n_plastic);
    }
    if n_metal + mixed_cranes > 0 {
        label += &format!(" | Metal {} stage(s)", term_m.0);
    }
    if n_plastic + mixed_cranes > 0 {
        label += &format!(" | Plastic {} stage(s)", term_p.0);
        if term_p.1 >= 0 {
            label += &format!(" job {}", term_p.1 + 1);
        }
    }
    Some(Plan {
        label,
        cranes,
        groups,
        income,
        scrap_rate: scrap,
        cost,
        machines,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drones_spread_round_robin() {
        assert_eq!(spread_drones(5, 3, 99), vec![2, 2, 1]);
        assert_eq!(spread_drones(5, 2, 2), vec![2, 2]);
        assert_eq!(spread_drones(0, 2, 2), vec![0, 0]);
    }
}
