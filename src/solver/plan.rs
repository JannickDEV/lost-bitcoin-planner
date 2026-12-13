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

use super::goals;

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
    /// Catch as many finds as possible in vaults (then coins).
    Finds,
    /// Make as many assembled parts as possible (then coins).
    Assembly,
    /// Finish the tool forge's current stage as fast as possible (then coins).
    Forge,
    /// Several goals at once, each with its own priority (`Goals::mix`).
    Mix,
}

impl Objective {
    pub fn label(self) -> &'static str {
        match self {
            Objective::Coins => "Max Coins/s",
            Objective::Scrap => "Max Scrap Throughput/s",
            Objective::Roi => "Best ROI / Next-Upgrade Payback",
            Objective::Finds => "Catch Finds",
            Objective::Assembly => "Max Assembled Parts",
            Objective::Forge => "Fill the Tool Forge",
            Objective::Mix => "Combined Goals",
        }
    }
}

/// What happens to assembly plants in the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum AssemblyGoal {
    Off,
    /// Use one when it helps the objective.
    Auto,
    /// Require this assembly job.
    Job(usize),
}

/// What refineries make.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum RefineryMode {
    /// Pick the best product for the objective.
    Auto,
    /// Granulate, processed further by the plastic chain where that pays.
    Granulate,
    /// Fuel drums for sale.
    Fuel,
}

/// How much one goal counts in a combined plan (`Objective::Mix`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Priority {
    Off,
    Low,
    Normal,
    High,
    /// Decided before all other goals: only plans that (nearly) reach its best value compete.
    First,
}

impl Priority {
    pub const ALL: [Priority; 5] = [
        Priority::Off,
        Priority::Low,
        Priority::Normal,
        Priority::High,
        Priority::First,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Priority::Off => "Off",
            Priority::Low => "Low",
            Priority::Normal => "Normal",
            Priority::High => "High",
            Priority::First => "Always",
        }
    }

    /// Exponent of the goal in the combined score.
    pub fn weight(self) -> f64 {
        match self {
            Priority::Off | Priority::First => 0.0,
            Priority::Low => 0.4,
            Priority::Normal => 1.0,
            Priority::High => 2.5,
        }
    }
}

/// One goal of a combined plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum MixGoal {
    Coins,
    Finds,
    Forge,
    Assembly,
    Scrap,
}

impl MixGoal {
    pub const ALL: [MixGoal; 5] = [
        MixGoal::Coins,
        MixGoal::Finds,
        MixGoal::Forge,
        MixGoal::Assembly,
        MixGoal::Scrap,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MixGoal::Coins => "Sell for coins",
            MixGoal::Finds => "Catch finds",
            MixGoal::Forge => "Fill the tool forge",
            MixGoal::Assembly => "Assembled parts",
            MixGoal::Scrap => "Scrap throughput",
        }
    }

    /// Whether the player has the building this goal is about.
    pub fn unlocked(self, ctx: &Ctx) -> bool {
        match self {
            MixGoal::Coins | MixGoal::Scrap => true,
            MixGoal::Finds => ctx.has("vault"),
            MixGoal::Forge => ctx.forge.is_some(),
            MixGoal::Assembly => ctx.has("assembly") && !ctx.assembly_jobs.is_empty(),
        }
    }
}

/// Priorities of a combined plan, indexed by `MixGoal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Mix(pub [Priority; 5]);

impl Default for Mix {
    /// Finds are always caught, the forge is filled on the side, everything else is sold.
    fn default() -> Self {
        Mix([
            Priority::High,
            Priority::First,
            Priority::Normal,
            Priority::Off,
            Priority::Off,
        ])
    }
}

impl Mix {
    pub fn get(&self, g: MixGoal) -> Priority {
        self.0[g as usize]
    }

    pub fn set(&mut self, g: MixGoal, p: Priority) {
        self.0[g as usize] = p;
    }

    /// Goals that are switched on and whose building the player has.
    pub fn active(&self, ctx: &Ctx) -> Vec<(MixGoal, Priority)> {
        MixGoal::ALL
            .into_iter()
            .map(|g| (g, self.get(g)))
            .filter(|&(g, p)| p != Priority::Off && g.unlocked(ctx))
            .collect()
    }
}

/// What a plan reaches for each `MixGoal` (higher is better).
pub type Metrics = [f64; 5];

/// Goals beyond the objective. Each only applies when the machine it needs is unlocked.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Goals {
    /// Put a vault in front of every seller that receives Rest scrap from unfiltered cranes.
    pub catch_finds: bool,
    /// Vault places for at least this many hours of finds (more vaults behind a splitter).
    pub vault_hours: f64,
    pub assembly: AssemblyGoal,
    /// Tap lines whose product the tool forge's current stage still needs.
    pub forge: bool,
    /// Number of refineries to run (ignored with `refinery_auto`).
    pub refineries: usize,
    /// Let the planner choose how many refineries pay off with the drums available.
    pub refinery_auto: bool,
    /// Full drums per hour the player can supply (None = calculated from the upgrades).
    pub drums_per_hour: Option<f64>,
    pub refinery_mode: RefineryMode,
    /// Priorities for `Objective::Mix`.
    pub mix: Mix,
}

impl Goals {
    /// Switch the tap and vault options to what the objective asks for.
    pub fn follow(&mut self, obj: Objective) {
        match obj {
            Objective::Forge => self.forge = true,
            Objective::Mix => {
                self.forge = self.mix.get(MixGoal::Forge) != Priority::Off;
                self.catch_finds |= self.mix.get(MixGoal::Finds) != Priority::Off;
                if self.mix.get(MixGoal::Assembly) != Priority::Off
                    && self.assembly == AssemblyGoal::Off
                {
                    self.assembly = AssemblyGoal::Auto;
                }
            }
            _ => {}
        }
    }
}

impl Default for Goals {
    fn default() -> Self {
        Goals {
            catch_finds: true,
            vault_hours: 4.0,
            assembly: AssemblyGoal::Auto,
            forge: false,
            refineries: 0,
            refinery_auto: true,
            drums_per_hour: None,
            refinery_mode: RefineryMode::Auto,
            mix: Mix::default(),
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
    /// Finds per crane lift (see `goals::FindModel`).
    pub finds_per_lift: f64,
    /// Tool forge acceptance state (None = no forge goal / nothing needed).
    pub forge_line: Option<goals::ForgeLine>,
    /// Drums the player's upgrades fill, and whether they reach refineries automatically.
    pub drums: goals::DrumSupply,
}

impl Rates {
    pub fn from_state(
        data: &GameData,
        prog: &Progression,
        st: &PlayerState,
        stats: &[f32],
    ) -> Rates {
        let fs = prog.factory_settings(stats);
        // stats at the time the game measured the drones
        let then = st.drone_rate_measured.map(|_| {
            if st.drone_rate_levels.is_empty() {
                stats.to_vec()
            } else {
                let mut s = st.clone();
                s.levels = st.drone_rate_levels.clone();
                prog.stats(&s)
            }
        });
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
            drones: DroneModel::from_stats(
                stats,
                st.drones_parked,
                st.drone_trip,
                st.drone_rate_measured.zip(then.as_deref()),
            ),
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
            finds_per_lift: goals::find_model(data, stats).per_lift,
            forge_line: goals::forge_target(data, prog, st, stats).map(|t| t.line),
            drums: goals::drum_supply(stats, None),
        }
    }

    /// Share of Rest lifts that are finds for the synthetic crane feed.
    pub fn find_share(&self) -> f64 {
        let rest = self.mix.normalized()[2];
        if rest > 1e-12 {
            (self.finds_per_lift / rest).min(1.0)
        } else {
            0.0
        }
    }

    /// Sale value of one item of `value` (`Cents(FurnaceEfficiency * value)`).
    pub fn sale(&self, value: f64) -> f64 {
        cents(self.furnace_eff * value)
    }

    /// Loads per second delivered by one crane with `drones` assigned.
    pub fn crane_rate(&self, drones: i32) -> f64 {
        1.0 / self.crane_period + self.drone_flow(drones)
    }

    /// Loads per second `drones` add to one crane. They hand over on the crane's own drop cell, so
    /// together with the crane they cannot bring more than the belt takes away.
    pub fn drone_flow(&self, drones: i32) -> f64 {
        let room = (self.belt_capacity() * BELT_FILL - 1.0 / self.crane_period).max(0.0);
        self.drones.loads_per_second(drones).min(room)
    }

    /// Loads per second per category (Metal, Plastic, Rest) of one crane with `drones` assigned.
    /// `filter` = the crane's category filter; filtered cranes put mismatches aside
    /// (`filter_hit`), drones only ever pick matching items.
    pub fn crane_flows(&self, drones: i32, filter: Option<usize>) -> [f64; 3] {
        let own = 1.0 / self.crane_period;
        let dr = self.drone_flow(drones);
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
    /// Setting to start with while the tool forge fills (printers only); `setting` comes after.
    pub first_setting: Option<i32>,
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

/// Where a line's product goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Sink {
    Seller,
    /// Input `slot` (0 metal, 1 plastic) of the plan's assembly bank; overflow is sold.
    Assembly(usize),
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
    pub sink: Sink,
    /// A splitter at the end of the line sends part of the product to the tool forge.
    pub forge_tap: bool,
    /// Stages (indices into `stages`) whose output passes a splitter that feeds the tool forge
    /// before the rest goes on to the next stage.
    pub mid_taps: Vec<usize>,
}

impl LinePlan {
    /// Product key at the end of the line while the tool forge fills.
    pub fn first_product(&self) -> (i32, i32, i32) {
        match self.stages.last().and_then(|s| s.first_setting) {
            Some(j) => (self.product.0, self.product.1, j),
            None => self.product,
        }
    }

    /// Product key behind stage index `s`.
    pub fn product_after(&self, s: usize) -> (i32, i32, i32) {
        if s + 1 >= self.stages.len() {
            return self.product;
        }
        let left = (self.stages.len() - 1 - s) as i32;
        (self.product.0 - left, self.product.1, 0)
    }
}

/// A trunk: a set of cranes whose loads share one belt, optionally sorted into per-category lines.
#[derive(Debug, Clone, Serialize)]
pub struct GroupPlan {
    /// Indices into `Plan::cranes`.
    pub cranes: Vec<usize>,
    /// Category filter shared by the group's cranes (None = mixed trunk with a sorter).
    pub filter: Option<usize>,
    pub lines: Vec<LinePlan>,
    pub source: Source,
}

/// What feeds a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Source {
    Cranes,
    /// `count` refineries with this setting (0 granulate, 1 fuel); they need no input belt.
    Refinery {
        count: usize,
        setting: i32,
    },
}

/// A bank of assembly plants fed by a metal line and a plastic printer line.
#[derive(Debug, Clone, Serialize)]
pub struct AssemblyPlan {
    pub job: usize,
    pub count: usize,
    /// Seconds per part per plant.
    pub cycle: f64,
    /// (group, line) of the metal and the plastic feed.
    pub metal: (usize, usize),
    pub plastic: (usize, usize),
    /// Parts per second (planned).
    pub rate: f64,
    pub value: f64,
    pub product: (i32, i32, i32),
    pub forge_tap: bool,
}

/// Tool forge supply of one needed good.
#[derive(Debug, Clone, Serialize)]
pub struct ForgeFeed {
    pub good: i32,
    pub remaining: i32,
    pub per_hour: f64,
    /// Product the plan sends for it (None = the plan makes nothing that fits).
    pub product: Option<(i32, i32, i32)>,
}

/// Goal metrics of a plan (all per hour unless noted).
#[derive(Debug, Clone, Serialize, Default)]
pub struct PlanExtras {
    /// Finds unfiltered cranes put on the belts.
    pub finds_per_hour: f64,
    pub sticks_per_hour: f64,
    pub finds_caught_per_hour: f64,
    pub finds_burned_per_hour: f64,
    pub vaults: usize,
    pub vault_places: i32,
    /// Hours until every vault is full (then the vault line stops until you empty it).
    pub vault_full_hours: Option<f64>,
    /// Filtered cranes set their finds aside next to the crane.
    pub filtered_cranes: usize,
    pub assembled_per_hour: f64,
    pub forge: Vec<ForgeFeed>,
    pub forge_eta_hours: Option<f64>,
    pub forge_covered: usize,
    pub forge_goods: usize,
    pub refineries: usize,
    pub drums_per_hour: f64,
    /// Income once the forge stage is full and taps sell everything again.
    pub income_after_forge: f64,
}

/// Refinery option attached to a crane plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefineryOption {
    pub count: usize,
    pub setting: i32,
    /// Plastic stages after the refinery (granulate only) and the printer job.
    pub stages: usize,
    pub job: i32,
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
    pub assembly: Option<AssemblyPlan>,
    pub extras: PlanExtras,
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
    pub assembly_jobs: Vec<usize>,
    pub price_percent: i32,
    pub finds: goals::FindModel,
    pub forge: Option<goals::ForgeTarget>,
    pub vault_places: i32,
}

impl<'a> Ctx<'a> {
    pub fn new(data: &'a GameData, prog: &Progression<'a>, st: &PlayerState) -> Ctx<'a> {
        let stats = prog.stats(st);
        Ctx {
            data,
            rates: Rates::from_state(data, prog, st, &stats),
            usable: prog.usable_buildings(st, &stats),
            printer_jobs: prog.usable_jobs(st, &stats, MachineType::Printer),
            assembly_jobs: prog.usable_jobs(st, &stats, MachineType::Assembly),
            price_percent: st.price_percent,
            finds: goals::find_model(data, &stats),
            forge: goals::forge_target(data, prog, st, &stats),
            vault_places: goals::vault_places(&stats),
        }
    }

    pub fn has(&self, id: &str) -> bool {
        self.usable.contains(id)
    }

    /// Seconds per refinery product (`StepRefinery`).
    pub fn refinery_cycle(&self, setting: i32) -> f64 {
        let b = self
            .data
            .building("refinery")
            .map(|b| b.seconds)
            .unwrap_or(3.75);
        let s = if setting == 1 {
            self.data.factory.sim.fuel_seconds
        } else {
            self.data.factory.sim.refinery_min_seconds.max(b)
        };
        s as f64 * self.rates.machine_time
    }

    /// Seconds per assembled part for `job`.
    pub fn assembly_cycle(&self, job: usize) -> f64 {
        let j = &self.data.factory.job_lists.assembly[job];
        let s = if j.seconds > 0.0 {
            j.seconds
        } else {
            self.data
                .building("assembly")
                .map(|b| b.seconds)
                .unwrap_or(15.0)
        };
        s as f64 * self.rates.machine_time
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
        self.line_from(cat, rate, 0, stages, job, self.rates.raw_value)
    }

    /// A line whose items enter the chain of `cat` at stage index `first` (worth `in_value`) and
    /// run through `stages` further stages.
    pub fn line_from(
        &self,
        cat: usize,
        rate: f64,
        first: usize,
        stages: usize,
        job: i32,
        in_value: f64,
    ) -> LinePlan {
        let group = match cat {
            CAT_METAL => 0,
            CAT_PLASTIC => 2,
            _ => 3,
        };
        let mut value = in_value;
        let mut out = Vec::new();
        let mut product = (first as i32, group, 0);
        for (n, (id, setting)) in chain(cat).iter().enumerate().skip(first).take(stages) {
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
                first_setting: None,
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
            sink: Sink::Seller,
            forge_tap: false,
            mid_taps: vec![],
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
    pub goals: Goals,
}

impl Default for Constraints {
    fn default() -> Self {
        Constraints {
            objective: Objective::Coins,
            budget: None,
            max_machines: None,
            fixed_cranes: vec![],
            crane_count: None,
            goals: Goals::default(),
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
/// the crane's filter), spreading evenly inside a class and respecting what one crane can take.
/// Cranes are indexed metal-filtered first, then plastic-filtered, then unfiltered.
pub fn assign_drones(
    ctx: &Ctx,
    n: usize,
    n_metal: usize,
    n_plastic: usize,
    term_m: (usize, i32),
    term_p: (usize, i32),
    limit: i32,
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
    for _ in 0..r.drones.total.min(limit).max(0) {
        let best = (0..n)
            .filter(|&i| d[i] < r.drones.per_crane_cap)
            .map(|i| (i, r.drone_flow(d[i] + 1) - r.drone_flow(d[i])))
            .filter(|&(_, more)| more > 1e-9)
            .max_by(|&(a, ma), &(b, mb)| {
                round6(value(a) * ma)
                    .total_cmp(&round6(value(b) * mb))
                    .then(d[b].cmp(&d[a]))
                    .then(b.cmp(&a))
            });
        match best {
            Some((i, _)) => d[i] += 1,
            None => break,
        }
    }
    d
}

/// Enumerate candidate plans, best first for the chosen objective.
pub fn enumerate(ctx: &Ctx, cons: &Constraints) -> Vec<Plan> {
    let ref_opts = refinery_options(ctx, &cons.goals);
    enumerate_with(ctx, cons, &ref_opts)
}

/// `enumerate` with these refinery options.
pub fn enumerate_with(
    ctx: &Ctx,
    cons: &Constraints,
    ref_opts: &[Option<RefineryOption>],
) -> Vec<Plan> {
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
    let asm_opts = assembly_options(ctx, cons);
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
                    // with a budget, a factory for all the drones' loads may not be affordable:
                    // then take drones off (the least valuable first) until one fits
                    let mut limit = r.drones.total.max(0);
                    loop {
                        let drones = assign_drones(ctx, n, nm, np, (sm, jm), (sp, jp), limit);
                        let used: i32 = drones.iter().sum();
                        let Some(base) =
                            build_plan(ctx, cons, n, &drones, nm, np, (sm, jm), (sp, jp))
                        else {
                            break;
                        };
                        let mut fits = false;
                        for &asm in &asm_opts {
                            for &ro in ref_opts {
                                if let Some(p) = finalize(ctx, cons, base.clone(), asm, ro) {
                                    fits |= cons.budget.is_none_or(|b| p.cost <= b + 1e-6);
                                    plans.push(p);
                                }
                            }
                        }
                        if fits || used == 0 {
                            break;
                        }
                        limit = used - 1;
                    }
                }
            }
        }
    }
    plans.retain(|p| cons.budget.map(|b| p.cost <= b + 1e-6).unwrap_or(true));
    plans.retain(|p| cons.max_machines.map(|m| p.machines <= m).unwrap_or(true));
    let score = Score::new(ctx, cons, &plans);
    sort_plans(&mut plans, &score);
    plans
}

pub fn sort_plans(plans: &mut Vec<Plan>, score: &Score) {
    let mut keyed: Vec<((f64, f64), Plan)> =
        plans.drain(..).map(|p| (score.plan_key(&p), p)).collect();
    keyed.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cost.partial_cmp(&b.1.cost).unwrap())
    });
    plans.extend(keyed.into_iter().map(|k| k.1));
}

/// Coins per second once the forge stage is full (the same as `income` without forge taps).
/// The stage fills once, the factory keeps running, so plans are compared by this.
pub fn long_run_income(p: &Plan) -> f64 {
    if p.extras.forge_covered > 0 {
        p.extras.income_after_forge
    } else {
        p.income
    }
}

/// Forge part of a combined score: share of the needed goods supplied, worth less the longer the
/// stage takes (half at one hour).
pub fn forge_fill(e: &PlanExtras) -> f64 {
    if e.forge_goods == 0 || e.forge_covered == 0 {
        return 0.0;
    }
    let eta = e
        .forge
        .iter()
        .filter(|f| f.per_hour > 0.0)
        .fold(0.0f64, |m, f| m.max(f.remaining as f64 / f.per_hour));
    let share = e.forge_covered as f64 / e.forge_goods as f64;
    share * share / (1.0 + eta)
}

/// Calculated metrics of a plan.
pub fn plan_metrics(p: &Plan) -> Metrics {
    [
        long_run_income(p),
        p.extras.finds_caught_per_hour,
        forge_fill(&p.extras),
        p.extras.assembled_per_hour,
        p.scrap_rate,
    ]
}

/// How plans are ranked: the objective, plus what combined goals need for comparison.
#[derive(Debug, Clone, Serialize)]
pub struct Score {
    pub objective: Objective,
    /// Active goals of a combined plan.
    pub goals: Vec<(MixGoal, Priority)>,
    /// Best calculated value of each metric over all plans that fit the constraints.
    pub best: Metrics,
}

impl Score {
    pub fn new(ctx: &Ctx, cons: &Constraints, plans: &[Plan]) -> Score {
        let mut goals = cons.goals.mix.active(ctx);
        if goals.is_empty() {
            goals.push((MixGoal::Coins, Priority::Normal));
        }
        let mut s = Score {
            objective: cons.objective,
            goals,
            best: [0.0; 5],
        };
        s.include(plans);
        s
    }

    /// Raise the best values to what these plans reach.
    pub fn include(&mut self, plans: &[Plan]) {
        for p in plans {
            for (b, m) in self.best.iter_mut().zip(plan_metrics(p)) {
                *b = b.max(m);
            }
        }
    }

    /// Share of the best possible value a metric reaches (1 when no plan can reach anything).
    pub fn ratio(&self, g: MixGoal, m: &Metrics) -> f64 {
        let b = self.best[g as usize];
        if b > 1e-12 {
            (m[g as usize] / b).max(0.0)
        } else {
            1.0
        }
    }

    /// Combined score. `Always` goals are compared first, in steps of 2 % so that a tiny edge
    /// does not outvote everything else. The other goals multiply: weight times the logarithm of
    /// what share of its best value each reaches. So doubling one goal is worth as much as
    /// halving another of the same priority, and a plan that drops a goal scores very low.
    pub fn mix_key(&self, m: &Metrics) -> (f64, f64) {
        const FLOOR: f64 = 0.01;
        let (mut first, mut rest) = (0.0, 0.0);
        for &(g, p) in &self.goals {
            let r = self.ratio(g, m).max(FLOOR);
            if p == Priority::First {
                first += ((r / 0.02).round() * 0.02).max(FLOOR).ln();
                rest += 0.01 * r.ln();
            } else {
                rest += p.weight() * r.ln();
            }
        }
        (round6(first), round6(rest))
    }

    /// Score used for ranking (higher is better).
    pub fn plan_key(&self, p: &Plan) -> (f64, f64) {
        match self.objective {
            Objective::Mix => self.mix_key(&plan_metrics(p)),
            o => plan_key(p, o),
        }
    }
}

/// Score for a single objective (higher is better); combined goals rank through `Score`.
fn plan_key(p: &Plan, obj: Objective) -> (f64, f64) {
    match obj {
        Objective::Coins | Objective::Mix => (round6(long_run_income(p)), -p.cost),
        Objective::Scrap => (round6(p.scrap_rate), round6(p.income)),
        Objective::Roi => {
            // income per coin invested, tie-broken by income
            (
                round6(p.income / p.cost.max(1.0) * 3600.0),
                round6(p.income),
            )
        }
        Objective::Finds => (round6(p.extras.finds_caught_per_hour), round6(p.income)),
        Objective::Assembly => (round6(p.extras.assembled_per_hour), round6(p.income)),
        Objective::Forge => (forge_score(&p.extras), round6(long_run_income(p))),
    }
}

/// Forge ranking: every needed good covered beats partial coverage; then the shortest time.
pub fn forge_score(e: &PlanExtras) -> f64 {
    let eta = e
        .forge
        .iter()
        .filter(|f| f.per_hour > 0.0)
        .fold(0.0f64, |m, f| m.max(f.remaining as f64 / f.per_hour));
    round6(e.forge_covered as f64 * 1e5 - eta.min(9.9e4))
}

/// Assembly choices to try for these goals.
///
/// Each is (job, most plants). Plans with several goals need more room on the deck, so they also
/// try smaller banks.
pub fn assembly_options(ctx: &Ctx, cons: &Constraints) -> Vec<Option<(usize, usize)>> {
    if !ctx.has("assembly") || ctx.assembly_jobs.is_empty() {
        return vec![None];
    }
    let caps: &[usize] = if cons.objective == Objective::Mix || cons.goals.forge {
        &[MAX_ASSEMBLERS, 3, 2]
    } else {
        &[MAX_ASSEMBLERS]
    };
    let with = |j: usize| caps.iter().map(move |&c| Some((j, c)));
    match cons.goals.assembly {
        AssemblyGoal::Off => vec![None],
        AssemblyGoal::Auto => std::iter::once(None)
            .chain(ctx.assembly_jobs.iter().flat_map(|&j| with(j)))
            .collect(),
        AssemblyGoal::Job(j) if ctx.assembly_jobs.contains(&j) => with(j).collect(),
        AssemblyGoal::Job(_) => vec![None],
    }
}

/// Refinery choices to try for these goals.
pub fn refinery_options(ctx: &Ctx, g: &Goals) -> Vec<Option<RefineryOption>> {
    if g.refinery_auto || g.refineries == 0 || !ctx.has("refinery") {
        return vec![None];
    }
    refinery_products(ctx, g.refinery_mode, g.refineries)
        .into_iter()
        .map(Some)
        .collect()
}

/// Drums per hour one refinery uses (the same for both products).
pub fn drums_per_refinery(ctx: &Ctx, setting: i32) -> f64 {
    let r = &ctx.data.factory.refinery;
    let per_drum = if setting == 1 {
        r.fuel_per_drum
    } else {
        r.granulate_per_drum
    };
    3600.0 / (ctx.refinery_cycle(setting) * per_drum.max(1) as f64)
}

/// Income and cost a refinery option adds to a factory: it has its own line and seller, so both
/// simply add up.
pub fn refinery_value(ctx: &Ctx, o: &RefineryOption) -> Option<(f64, f64)> {
    let p = Plan {
        label: String::new(),
        cranes: vec![],
        groups: vec![],
        income: 0.0,
        scrap_rate: 0.0,
        cost: 0.0,
        machines: 0,
        assembly: None,
        extras: PlanExtras::default(),
    };
    let cons = Constraints::default();
    let p = finalize(ctx, &cons, p, None, Some(*o))?;
    Some((p.income, p.cost))
}

/// The refinery options worth trying for a suggestion: no other option earns more for less.
pub fn refinery_candidates(ctx: &Ctx, mode: RefineryMode, count: usize) -> Vec<RefineryOption> {
    let mut v: Vec<(f64, f64, RefineryOption)> = refinery_products(ctx, mode, count)
        .into_iter()
        .filter_map(|o| refinery_value(ctx, &o).map(|(inc, cost)| (inc, cost, o)))
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.total_cmp(&b.1)));
    let mut cheapest = f64::INFINITY;
    v.retain(|x| {
        let keep = x.1 < cheapest - 1e-6;
        cheapest = cheapest.min(x.1);
        keep
    });
    v.into_iter().map(|x| x.2).collect()
}

/// Every product `count` refineries can end in.
fn refinery_products(ctx: &Ctx, mode: RefineryMode, count: usize) -> Vec<RefineryOption> {
    let mut v = Vec::new();
    if mode != RefineryMode::Fuel {
        // granulate enters the plastic chain at the second stage
        v.push(RefineryOption {
            count,
            setting: 0,
            stages: 0,
            job: -1,
        });
        for (n, (id, _)) in chain(CAT_PLASTIC).iter().enumerate().skip(1) {
            if !ctx.has(id) {
                break;
            }
            if *id == "printer" {
                for &j in &ctx.printer_jobs {
                    v.push(RefineryOption {
                        count,
                        setting: 0,
                        stages: n,
                        job: j as i32,
                    });
                }
            } else {
                v.push(RefineryOption {
                    count,
                    setting: 0,
                    stages: n,
                    job: -1,
                });
            }
        }
    }
    if mode != RefineryMode::Granulate {
        v.push(RefineryOption {
            count,
            setting: 1,
            stages: 0,
            job: -1,
        });
    }
    v
}

/// Ports of the tool forge.
pub const FORGE_PORTS: usize = 3;

/// A printer's job can be changed at any time. When the forge needs a print that no line makes,
/// let the busiest printer line start with that job until the stage is full.
fn choose_first_jobs(ctx: &Ctx, p: &mut Plan, line: &goals::ForgeLine) {
    if line.pv < 0 || line.remaining(3) <= 0 || !ctx.printer_jobs.contains(&(line.pv as usize)) {
        return;
    }
    let is_printer =
        |l: &LinePlan| l.rate > 1e-12 && l.stages.last().is_some_and(|s| s.def == "printer");
    let lines = || p.groups.iter().flat_map(|g| &g.lines);
    if lines().any(|l| is_printer(l) && line.good_for(l.product.0, l.product.1, l.product.2) == 3) {
        return;
    }
    if let Some(l) = p
        .groups
        .iter_mut()
        .flat_map(|g| &mut g.lines)
        .filter(|l| is_printer(l))
        .max_by(|a, b| a.rate.total_cmp(&b.rate))
    {
        if let Some(s) = l.stages.last_mut() {
            s.first_setting = Some(line.pv);
        }
    }
}

/// Decide where the tool forge is fed from: the end of every line and of the assembly bank that
/// sells a needed part, then, for parts still missing, a line that only passes through them (a
/// tap in the middle of the line or in front of the assembly bank). At most one tap per port.
fn choose_taps(p: &mut Plan, line: &goals::ForgeLine) {
    #[derive(Clone, Copy)]
    enum At {
        End(usize, usize),
        Mid(usize, usize, usize),
        Bank,
    }
    let needed = |k: (i32, i32, i32)| {
        let g = line.good_for(k.0, k.1, k.2);
        (g >= 0 && line.remaining(g as usize) > 0).then_some(g as usize)
    };
    // (good, rate, place, sold here)
    let mut all: Vec<(usize, f64, At, bool)> = Vec::new();
    for (gi, g) in p.groups.iter().enumerate() {
        for (li, l) in g.lines.iter().enumerate() {
            if l.rate <= 1e-12 {
                continue;
            }
            if let Some(good) = needed(l.first_product()) {
                all.push((good, l.rate, At::End(gi, li), l.sink == Sink::Seller));
            }
            for s in 0..l.stages.len().saturating_sub(1) {
                if let Some(good) = needed(l.product_after(s)) {
                    all.push((good, l.rate, At::Mid(gi, li, s), false));
                }
            }
        }
    }
    if let Some(a) = &p.assembly {
        if let (Some(good), true) = (needed(a.product), a.rate > 0.0) {
            all.push((good, a.rate, At::Bank, true));
        }
    }
    all.sort_by(|a, b| b.3.cmp(&a.3).then(b.1.total_cmp(&a.1)));
    // the best tap of every good first, then further taps where the part is sold anyway
    let mut have = [false; goals::FORGE_GOODS];
    let mut pick = Vec::new();
    let mut extra = Vec::new();
    for t in all {
        if !have[t.0] {
            have[t.0] = true;
            pick.push(t.2);
        } else if t.3 {
            extra.push(t.2);
        }
    }
    pick.extend(extra);
    for at in pick.into_iter().take(FORGE_PORTS) {
        match at {
            At::End(g, l) => p.groups[g].lines[l].forge_tap = true,
            At::Mid(g, l, s) => {
                let m = &mut p.groups[g].lines[l].mid_taps;
                m.push(s);
                m.sort_unstable();
            }
            At::Bank => {
                if let Some(a) = p.assembly.as_mut() {
                    a.forge_tap = true;
                }
            }
        }
    }
}

/// Most assembly plants one bank holds.
pub const MAX_ASSEMBLERS: usize = 4;

/// Add the goals to a crane plan (vaults, assembly bank, refineries, forge taps) and tally its
/// income, cost and goal metrics. None = the combination makes no sense (e.g. assembly inputs
/// that the plan does not produce).
pub fn finalize(
    ctx: &Ctx,
    cons: &Constraints,
    mut p: Plan,
    asm: Option<(usize, usize)>,
    ro: Option<RefineryOption>,
) -> Option<Plan> {
    let r = &ctx.rates;
    let goals = &cons.goals;
    let mut ex = PlanExtras {
        vault_places: ctx.vault_places,
        ..Default::default()
    };
    // ---- refineries
    if let Some(o) = ro {
        let cyc = ctx.refinery_cycle(o.setting);
        let rate = o.count as f64 / cyc;
        let line = if o.setting == 1 {
            LinePlan {
                cat: CAT_REST,
                stages: vec![],
                rate,
                value: ctx.data.factory.sim.fuel_value,
                product: (3, 3, 0),
                sink: Sink::Seller,
                forge_tap: false,
                mid_taps: vec![],
            }
        } else {
            let vf = ctx
                .data
                .building("refinery")
                .map(|b| b.value_factor as f64)
                .unwrap_or(1.5);
            ctx.line_from(CAT_PLASTIC, rate, 1, o.stages, o.job, vf * r.raw_value)
        };
        p.groups.push(GroupPlan {
            cranes: vec![],
            filter: Some(line.cat),
            lines: vec![line],
            source: Source::Refinery {
                count: o.count,
                setting: o.setting,
            },
        });
        ex.refineries = o.count;
        ex.drums_per_hour = o.count as f64 * drums_per_refinery(ctx, o.setting);
    }
    // ---- finds and vaults
    let own = 1.0 / r.crane_period;
    let mut finds = 0.0;
    for g in p.groups.iter().filter(|g| g.source == Source::Cranes) {
        if g.filter.is_none() {
            finds += g.cranes.len() as f64 * own * ctx.finds.per_lift;
        }
    }
    ex.filtered_cranes = p.cranes.iter().filter(|c| c.filter.is_some()).count();
    ex.finds_per_hour = finds * 3600.0;
    ex.sticks_per_hour = if ctx.finds.per_lift > 0.0 {
        ex.finds_per_hour * ctx.finds.sticks_per_lift / ctx.finds.per_lift
    } else {
        0.0
    };
    let vault_on = goals.catch_finds && ctx.has("vault");
    let mut caught = 0.0;
    if vault_on {
        let vcyc = ctx.data.factory.sim.vault_pass_seconds as f64;
        for g in p.groups.iter_mut() {
            if g.source != Source::Cranes || g.filter.is_some() {
                continue;
            }
            let gf = g.cranes.len() as f64 * own * ctx.finds.per_lift;
            for l in g.lines.iter_mut() {
                if l.cat != CAT_REST || l.rate <= 1e-12 || !l.stages.is_empty() {
                    continue;
                }
                let for_rate = (l.rate * vcyc / TARGET_UTIL).ceil() as usize;
                let for_room = (gf * 3600.0 * goals.vault_hours.max(0.0)
                    / ctx.vault_places.max(1) as f64)
                    .ceil() as usize;
                let count = for_rate
                    .max(if r.splitters { for_room } else { 1 })
                    .clamp(1, 6);
                l.stages.push(StagePlan {
                    def: "vault".into(),
                    setting: 0,
                    first_setting: None,
                    count,
                    cycle: vcyc,
                    in_rate: l.rate,
                    util: l.rate * vcyc / count as f64,
                    out_value: l.value,
                });
                ex.vaults += count;
                caught += gf;
            }
        }
    }
    ex.finds_caught_per_hour = caught * 3600.0;
    ex.finds_burned_per_hour = (finds - caught).max(0.0) * 3600.0;
    if ex.vaults > 0 && ex.finds_caught_per_hour > 1e-9 {
        ex.vault_full_hours =
            Some((ex.vaults as f64 * ctx.vault_places.max(1) as f64) / ex.finds_caught_per_hour);
    }
    // ---- assembly bank
    if let Some((j, cap)) = asm {
        let job = ctx.data.factory.job_lists.assembly.get(j)?;
        if job.inputs.len() != 2 {
            return None;
        }
        let key = |i: &crate::data::JobInput| {
            let g = match i.group.as_str() {
                "Metal" => 0,
                "Plastic" => 2,
                "Rest" => 3,
                _ => 5,
            };
            (i.stage, g, i.variant)
        };
        let want: Vec<(i32, i32, i32)> = job.inputs.iter().map(key).collect();
        let find = |k: (i32, i32, i32), p: &Plan| -> Option<(usize, usize)> {
            let mut best: Option<((usize, usize), f64)> = None;
            for (gi, g) in p.groups.iter().enumerate() {
                for (li, l) in g.lines.iter().enumerate() {
                    if l.product == k
                        && l.sink == Sink::Seller
                        && l.rate > 1e-12
                        && best.map(|b| l.rate > b.1).unwrap_or(true)
                    {
                        best = Some(((gi, li), l.rate));
                    }
                }
            }
            best.map(|b| b.0)
        };
        let a0 = find(want[0], &p)?;
        let a1 = find(want[1], &p)?;
        if a0 == a1 {
            return None;
        }
        // slot 0 = the metal feed, slot 1 = the plastic feed (any order works in the game)
        let (m, pl) = if want[0].1 == 0 { (a0, a1) } else { (a1, a0) };
        let rm = p.groups[m.0].lines[m.1].rate;
        let rp = p.groups[pl.0].lines[pl.1].rate;
        let cyc = ctx.assembly_cycle(j);
        let want = ((rm.min(rp) * cyc / TARGET_UTIL).ceil() as usize).clamp(1, MAX_ASSEMBLERS);
        if cap < MAX_ASSEMBLERS && want <= cap {
            return None; // the same plan as with a larger cap
        }
        let count = want.min(cap);
        // each feed passes a splitter per plant; with every plant hungry 1/2^count leaks past
        let leak = 1.0 - 0.5f64.powi(count as i32);
        let asm_rate = (count as f64 / cyc).min(rm * leak).min(rp * leak);
        p.groups[m.0].lines[m.1].sink = Sink::Assembly(0);
        p.groups[pl.0].lines[pl.1].sink = Sink::Assembly(1);
        p.assembly = Some(AssemblyPlan {
            job: j,
            count,
            cycle: cyc,
            metal: m,
            plastic: pl,
            rate: asm_rate,
            value: job.price,
            product: (4, 5, j as i32),
            forge_tap: false,
        });
        ex.assembled_per_hour = asm_rate * 3600.0;
    }
    // ---- tool forge taps
    let mut diverted = 0.0;
    let mut forge_rates = [0.0f64; goals::FORGE_GOODS];
    let mut forge_products: [Option<(i32, i32, i32)>; goals::FORGE_GOODS] = Default::default();
    let forge_on = goals.forge && ctx.has("forge");
    if let (true, Some(ft)) = (forge_on, &ctx.forge) {
        if !ft.line.ready {
            choose_first_jobs(ctx, &mut p, &ft.line);
            choose_taps(&mut p, &ft.line);
            // value of what a line makes while the forge fills
            let first_value = |l: &LinePlan| match l.stages.last().and_then(|s| s.first_setting) {
                Some(j) => ctx.data.factory.job_lists.printer[j as usize].price,
                None => l.value,
            };
            let mut add = |k: (i32, i32, i32), rate: f64| {
                let good = ft.line.good_for(k.0, k.1, k.2);
                if good >= 0 {
                    forge_rates[good as usize] += rate;
                    forge_products[good as usize].get_or_insert(k);
                }
            };
            // every tap takes half of what passes it while the stage still needs the part
            let mut feed_left = [1.0f64; 2];
            for g in &p.groups {
                for l in &g.lines {
                    let mut left = 1.0;
                    for &s in &l.mid_taps {
                        left *= 0.5;
                        add(l.product_after(s), left * l.rate);
                    }
                    if l.forge_tap {
                        left *= 0.5;
                        add(l.first_product(), left * l.rate);
                    }
                    match l.sink {
                        Sink::Seller => {
                            diverted += l.rate * (r.sale(l.value) - left * r.sale(first_value(l)))
                        }
                        Sink::Assembly(slot) => feed_left[slot] = left,
                    }
                }
            }
            if let Some(a) = &p.assembly {
                let feeds = [a.metal, a.plastic].map(|(g, l)| &p.groups[g].lines[l]);
                let leak = 1.0 - 0.5f64.powi(a.count as i32);
                let mut rate = a.count as f64 / a.cycle;
                for (f, left) in feeds.iter().zip(feed_left) {
                    // the plants refuse a part they were not set up for
                    let fits = f.first_product() == f.product;
                    rate = rate.min(if fits { f.rate * left * leak } else { 0.0 });
                }
                let mut now = rate * r.sale(a.value);
                if a.forge_tap && rate > 0.0 {
                    add(a.product, 0.5 * rate);
                    now *= 0.5;
                }
                let mut later = a.rate * r.sale(a.value);
                for (f, left) in feeds.iter().zip(feed_left) {
                    now += (f.rate * left - rate).max(0.0) * r.sale(first_value(f));
                    later += (f.rate - a.rate).max(0.0) * r.sale(f.value);
                }
                diverted += later - now;
            }
            let mut eta = 0.0f64;
            for g in 0..goals::FORGE_GOODS {
                let rem = ft.line.remaining(g);
                if rem <= 0 {
                    continue;
                }
                ex.forge_goods += 1;
                let ph = forge_rates[g] * 3600.0;
                if ph > 0.0 {
                    ex.forge_covered += 1;
                    eta = eta.max(rem as f64 / ph);
                }
                ex.forge.push(ForgeFeed {
                    good: g as i32,
                    remaining: rem,
                    per_hour: ph,
                    product: forge_products[g],
                });
            }
            if ex.forge_goods > 0 && ex.forge_covered == ex.forge_goods {
                ex.forge_eta_hours = Some(eta);
            }
        }
    }
    // ---- tally
    let mut income = 0.0;
    let mut scrap = 0.0;
    let mut machines = 0;
    let mut cost = 0.0;
    let mut used_by_asm = [0.0f64; 2];
    if let Some(a) = &p.assembly {
        used_by_asm = [a.rate, a.rate];
    }
    for g in &p.groups {
        match g.source {
            Source::Cranes => {
                if g.filter.is_none() {
                    cost += ctx.cost_of("sorter");
                }
            }
            Source::Refinery { count, .. } => {
                cost += count as f64 * ctx.cost_of("refinery");
                machines += count;
            }
        }
        for l in &g.lines {
            let sold = match l.sink {
                Sink::Seller => l.rate,
                Sink::Assembly(s) => (l.rate - used_by_asm[s]).max(0.0),
            };
            income += sold * r.sale(l.value);
            if g.source == Source::Cranes {
                scrap += l.rate;
            }
            cost += ctx.cost_of("seller");
            for s in &l.stages {
                machines += s.count;
                cost += s.count as f64 * ctx.cost_of(&s.def);
                if s.count > 1 {
                    cost += s.count as f64 * (ctx.cost_of("splitter") + 3.0 * ctx.cost_of("belt"));
                }
            }
            for _ in 0..l.mid_taps.len() + l.forge_tap as usize {
                cost += ctx.cost_of("splitter") + 4.0 * ctx.cost_of("belt");
            }
        }
    }
    if let Some(a) = &p.assembly {
        income += a.rate * r.sale(a.value);
        machines += a.count;
        cost += a.count as f64
            * (ctx.cost_of("assembly")
                + 2.0 * ctx.cost_of("splitter")
                + ctx.cost_of("crossing")
                + 10.0 * ctx.cost_of("belt"));
        cost += 2.0 * ctx.cost_of("seller");
        if a.forge_tap {
            cost += ctx.cost_of("splitter") + 4.0 * ctx.cost_of("belt");
        }
    }
    if p.groups.iter().any(|g| {
        g.lines
            .iter()
            .any(|l| l.forge_tap || !l.mid_taps.is_empty())
    }) || p.assembly.as_ref().map(|a| a.forge_tap).unwrap_or(false)
    {
        cost += ctx.cost_of("forge");
    }
    // finds kept in vaults are not sold
    income -= caught * r.sale(r.raw_value);
    ex.income_after_forge = income;
    income -= diverted;
    let n = p.cranes.len();
    cost += n as f64 * ctx.cost_of("crane");
    cost -= cons.fixed_cranes.len().min(n) as f64 * ctx.cost_of("crane");
    cost += 20.0 * p.groups.len() as f64 * ctx.cost_of("belt");
    p.income = income;
    p.scrap_rate = scrap;
    p.cost = cost;
    p.machines = machines;
    // ---- label
    if ex.vaults > 0 {
        p.label += &format!(" | {} vault(s)", ex.vaults);
    }
    if let Some(a) = &p.assembly {
        p.label += &format!(" | assembly job {} x{}", a.job + 1, a.count);
    }
    if let Some(o) = ro {
        p.label += &format!(
            " | {} refiner{} {}",
            o.count,
            if o.count == 1 { "y" } else { "ies" },
            if o.setting == 1 {
                "fuel".to_string()
            } else {
                format!("granulate {} stage(s)", o.stages)
            }
        );
    }
    if ex.forge_covered > 0 {
        p.label += &format!(" | forge {}/{}", ex.forge_covered, ex.forge_goods);
    }
    p.extras = ex;
    Some(p)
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
                source: Source::Cranes,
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
        income: 0.0,
        scrap_rate: 0.0,
        cost: 0.0,
        machines: 0,
        assembly: None,
        extras: PlanExtras::default(),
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
