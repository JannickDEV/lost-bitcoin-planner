//! Faithful port of the game's `ScrapFortune.Factory.FactorySim` (IL2CPP, recovered from disassembly).
//! Comments reference the original method names.

pub mod drones;
pub mod feed;

use crate::data::{group_code, GameData, Kind, MachineType};
use crate::progression::FactorySettings;
pub use feed::{CraneFeed, MixFeed, RawMix};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DIR_X: [i32; 4] = [0, 1, 0, -1];
pub const DIR_Z: [i32; 4] = [1, 0, -1, 0];
pub const PASS_SECONDS: f32 = 0.4;
pub const CRANE_GRAB_PHASE: f32 = 0.45;
pub const CRANE_SETS_DOWN: f32 = 0.5;
pub const VAULT_PASS_SECONDS: f32 = 0.6;
pub const MAX_STEP: f32 = 0.05;
pub const REFINERY_TANK: f32 = 3.0;

#[inline]
pub fn right(d: i32) -> i32 {
    (d + 1) & 3
}
#[inline]
pub fn left(d: i32) -> i32 {
    (d + 3) & 3
}
#[inline]
pub fn opposite(d: i32) -> i32 {
    (d + 2) & 3
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Cargo {
    pub stage: i32,
    pub group: i32,
    pub variant: i32,
    pub scrap: i32,
    pub value: f64,
}

impl Cargo {
    pub fn raw(group: i32, value: f64) -> Cargo {
        Cargo {
            stage: 0,
            group,
            variant: 0,
            scrap: -1,
            value,
        }
    }
    /// `scrap` marker of synthetic hands-only finds (no real scrap type index is negative).
    pub const FIND_SCRAP: i32 = -2;

    pub fn golden(&self) -> bool {
        self.stage == 0 && self.variant == 1
    }
}

/// `Category.Of(group)`: 0 Metal, 1 Plastic, 2 Rest (incl. Mixed).
pub fn category_of(group: i32) -> usize {
    match group {
        0 => 0,
        2 => 1,
        _ => 2,
    }
}

/// Static description of a building type as the sim needs it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimDef {
    pub id: String,
    pub kind: Kind,
    pub machine: MachineType,
    pub size_x: i32,
    pub size_z: i32,
    pub seconds: f32,
    pub value_factor: f32,
    pub cost: f64,
}

impl SimDef {
    /// `BuildingDef.Turn`: local cell -> offset from the placed origin (minimum corner).
    pub fn turn(&self, lx: i32, lz: i32, rot: i32) -> (i32, i32) {
        match rot & 3 {
            0 => (lx, lz),
            1 => (lz, self.size_x - 1 - lx),
            2 => (self.size_x - 1 - lx, self.size_z - 1 - lz),
            _ => (self.size_z - 1 - lz, lx),
        }
    }
    pub fn footprint(&self, rot: i32) -> (i32, i32) {
        if rot & 1 != 0 {
            (self.size_z, self.size_x)
        } else {
            (self.size_x, self.size_z)
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PrintJob {
    pub inputs: Vec<Cargo>,
    pub price: f64,
    pub seconds: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BuildingMetrics {
    pub working: f64,
    pub blocked: f64,
    pub occupied: f64,
    pub refused: f64,
    pub starved: f64,
    pub produced: u64,
    pub handed: u64,
    pub sold_count: u64,
    pub sold_value: f64,
    pub received: u64,
    /// Loads handed over by drones assigned to this crane.
    pub drone_loads: u64,
}

#[derive(Debug, Clone)]
pub struct Placed {
    pub def: usize,
    pub id: i32,
    pub x: i32,
    pub z: i32,
    pub rot: i32,
    pub paid: f64,
    pub inp: [Cargo; 3],
    pub has_in: [bool; 3],
    pub out: Cargo,
    pub has_out: bool,
    pub progress: f32,
    pub progress2: f32,
    pub from: i32,
    pub from2: i32,
    pub turn: i32,
    pub asked: Option<[i64; 3]>,
    pub setting: i32,
    pub working: bool,
    pub blocked: bool,
    pub refused: bool,
    pub refused_load: Cargo,
    pub phase: f32,
    pub holding: bool,
    pub starved: bool,
    pub retry: f32,
    pub aside: bool,
    pub kept: Vec<Cargo>,
    pub fuel: f32,
    pub drums_coming: i32,
    pub pair: Option<usize>,
    pub span: Vec<Cargo>,
    pub span_has: Vec<bool>,
    pub span_at: Vec<f32>,
    pub metrics: BuildingMetrics,
}

impl Placed {
    fn new(def: usize, id: i32, x: i32, z: i32, rot: i32) -> Placed {
        Placed {
            def,
            id,
            x,
            z,
            rot: rot & 3,
            paid: 0.0,
            inp: [Cargo::default(); 3],
            has_in: [false; 3],
            out: Cargo::default(),
            has_out: false,
            progress: 0.0,
            progress2: 0.0,
            from: 0,
            from2: 0,
            turn: 0,
            asked: None,
            setting: 0,
            working: false,
            blocked: false,
            refused: false,
            refused_load: Cargo::default(),
            phase: 0.0,
            holding: false,
            starved: false,
            retry: 0.0,
            aside: false,
            kept: Vec::new(),
            fuel: 0.0,
            drums_coming: 0,
            pair: None,
            span: Vec::new(),
            span_has: Vec::new(),
            span_at: Vec::new(),
            metrics: BuildingMetrics::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SoldKind {
    pub count: u64,
    pub value: f64,
}

pub struct Sim {
    pub size_x: i32,
    pub size_z: i32,
    pub settings: FactorySettings,
    pub defs: Vec<SimDef>,
    pub prints: Vec<PrintJob>,
    pub builds: Vec<PrintJob>,
    pub devices: Vec<PrintJob>,
    pub raw_value: f64,
    pub fuel_value: f64,
    pub endless_fuel: bool,
    pub forge_seconds: f32,
    /// `Allowed(x,z)` delegate as a per-cell mask (None = everything allowed).
    pub allowed: Option<Vec<bool>>,
    pub buildings: Vec<Placed>,
    cells: Vec<Option<usize>>,
    span_over: Vec<Option<usize>>,
    order: Vec<usize>,
    order_dirty: bool,
    next_id: i32,
    pub step_count: i64,
    pub clock: f64,
    pub sold_count: u64,
    pub sold_value: f64,
    pub sold_by_kind: BTreeMap<(i32, i32, i32), SoldKind>,
    pub feed: Box<dyn CraneFeed + Send>,
    /// Active drones available to cranes, dealt in building order (see `drones`).
    pub drones_active: i32,
    /// Loads/s per assigned drone (`CraneLog.DroneRate` model).
    pub drone_per_drone: f64,
    /// Max drone loads/s per crane (one unloading drone at a time).
    pub drone_unload_cap: f64,
    drone_due: Vec<f64>,
    /// Per-crane drone history imported from a save (rate and replayed cargo groups).
    pub drone_logs: std::collections::HashMap<usize, drones::DroneLog>,
    /// `ForgeWants` / `ForgeTook` state of the tool forge (None = the forge accepts nothing).
    pub forge_line: Option<crate::solver::goals::ForgeLine>,
    /// Items taken by forges per forge good (metrics).
    pub forge_took: [u64; crate::solver::goals::FORGE_GOODS],
    /// Clock time of the last item taken per forge good (metrics).
    pub forge_last: [f64; crate::solver::goals::FORGE_GOODS],
    /// Finds kept by vaults and finds burned at sellers (metrics).
    pub finds_kept: u64,
    pub finds_sold: u64,
}

impl Sim {
    pub fn new(data: &GameData, settings: FactorySettings, feed: Box<dyn CraneFeed + Send>) -> Sim {
        let defs = data
            .buildings
            .iter()
            .map(|b| SimDef {
                id: b.id.clone(),
                kind: b.kind,
                machine: b.machine,
                size_x: b.size_x,
                size_z: b.size_z,
                seconds: b.seconds,
                value_factor: b.value_factor,
                cost: b.cost,
            })
            .collect();
        let conv = |list: &[crate::data::JobDef]| -> Vec<PrintJob> {
            list.iter()
                .map(|j| PrintJob {
                    inputs: j
                        .inputs
                        .iter()
                        .map(|i| Cargo {
                            stage: i.stage,
                            group: group_code(&i.group),
                            variant: i.variant,
                            scrap: -1,
                            value: 0.0,
                        })
                        .collect(),
                    price: j.price,
                    seconds: j.seconds,
                })
                .collect()
        };
        let sx = data.factory.sim.size_x;
        let sz = data.factory.sim.size_z;
        Sim {
            size_x: sx,
            size_z: sz,
            settings,
            defs,
            prints: conv(&data.factory.job_lists.printer),
            builds: conv(&data.factory.job_lists.assembly),
            devices: conv(&data.factory.job_lists.hightech),
            raw_value: data.factory.sim.raw_value,
            fuel_value: data.factory.sim.fuel_value,
            endless_fuel: false,
            forge_seconds: data.factory.sim.forge_seconds,
            allowed: None,
            buildings: Vec::new(),
            cells: vec![None; (sx * sz) as usize],
            span_over: vec![None; (sx * sz) as usize],
            order: Vec::new(),
            order_dirty: true,
            next_id: 1,
            step_count: 0,
            clock: 0.0,
            sold_count: 0,
            sold_value: 0.0,
            sold_by_kind: BTreeMap::new(),
            feed,
            drones_active: 0,
            drone_per_drone: drones::DEFAULT_PER_DRONE,
            drone_unload_cap: 1.0 / drones::UNLOAD_SECONDS,
            drone_due: Vec::new(),
            drone_logs: std::collections::HashMap::new(),
            forge_line: None,
            forge_took: [0; crate::solver::goals::FORGE_GOODS],
            forge_last: [0.0; crate::solver::goals::FORGE_GOODS],
            finds_kept: 0,
            finds_sold: 0,
        }
    }

    pub fn def_index(&self, id: &str) -> Option<usize> {
        self.defs.iter().position(|d| d.id == id)
    }

    #[inline]
    fn idx(&self, x: i32, z: i32) -> usize {
        (z * self.size_x + x) as usize
    }
    #[inline]
    pub fn in_bounds(&self, x: i32, z: i32) -> bool {
        (x as u32) < self.size_x as u32 && (z as u32) < self.size_z as u32
    }
    pub fn at(&self, x: i32, z: i32) -> Option<usize> {
        if self.in_bounds(x, z) {
            self.cells[self.idx(x, z)]
        } else {
            None
        }
    }
    pub fn span_over_at(&self, x: i32, z: i32) -> Option<usize> {
        if self.in_bounds(x, z) {
            self.span_over[self.idx(x, z)]
        } else {
            None
        }
    }

    pub fn kind(&self, b: usize) -> Kind {
        self.defs[self.buildings[b].def].kind
    }
    pub fn defn(&self, b: usize) -> &SimDef {
        &self.defs[self.buildings[b].def]
    }

    /// `Placed.Cell(lx,lz)`.
    pub fn cell(&self, b: usize, lx: i32, lz: i32) -> (i32, i32) {
        let p = &self.buildings[b];
        let (ox, oz) = self.defs[p.def].turn(lx, lz, p.rot);
        (p.x + ox, p.z + oz)
    }

    /// `OutLane`.
    fn out_lane(def: &SimDef) -> i32 {
        match def.kind {
            Kind::Assembler | Kind::Crane | Kind::Refinery => def.size_x / 2,
            _ => 0,
        }
    }
    /// `Lane(b)`.
    pub fn lane(&self, b: usize) -> i32 {
        let d = self.defn(b);
        if d.kind == Kind::Vault && self.buildings[b].setting == 1 {
            d.size_x - 1
        } else {
            Self::out_lane(d)
        }
    }
    pub fn exit_cell(&self, b: usize) -> (i32, i32) {
        let lz = self.defn(b).size_z - 1;
        self.cell(b, self.lane(b), lz)
    }
    pub fn output_cell(&self, b: usize) -> (i32, i32) {
        let lz = self.defn(b).size_z;
        self.cell(b, self.lane(b), lz)
    }

    pub fn jobs_for(&self, def: usize) -> &[PrintJob] {
        match self.defs[def].machine {
            MachineType::Assembly => &self.builds,
            MachineType::Hightech => &self.devices,
            MachineType::Printer => &self.prints,
            _ => &[],
        }
    }

    // ---------------------------------------------------------------- placement
    pub fn can_place(
        &self,
        def: usize,
        x: i32,
        z: i32,
        rot: i32,
        moving: Option<usize>,
    ) -> Result<(), &'static str> {
        let (fx, fz) = self.defs[def].footprint(rot);
        for cz in z..z + fz {
            for cx in x..x + fx {
                if !self.in_bounds(cx, cz) {
                    return Err("Das ragt über das Deck hinaus");
                }
                if let Some(a) = &self.allowed {
                    if !a[self.idx(cx, cz)] {
                        return Err("Hier darf nicht gebaut werden");
                    }
                }
                if let Some(o) = self.cells[self.idx(cx, cz)] {
                    if Some(o) != moving {
                        return Err("Hier steht schon etwas");
                    }
                }
            }
        }
        Ok(())
    }

    /// `FactorySim.Place`.
    pub fn place(&mut self, def: usize, x: i32, z: i32, rot: i32) -> Result<usize, &'static str> {
        let rot = rot & 3;
        self.can_place(def, x, z, rot, None)?;
        let id = self.next_id;
        self.next_id += 1;
        let mut p = Placed::new(def, id, x, z, rot);
        p.paid = self.defs[def].cost;
        let bi = self.buildings.len();
        let (fx, fz) = self.defs[def].footprint(rot);
        for cz in z..z + fz {
            for cx in x..x + fx {
                let i = self.idx(cx, cz);
                self.cells[i] = Some(bi);
            }
        }
        self.buildings.push(p);
        self.order_dirty = true;
        Ok(bi)
    }

    pub fn set_setting(&mut self, b: usize, setting: i32) {
        self.buildings[b].setting = setting;
        self.order_dirty = true;
    }

    // ---------------------------------------------------------------- ports
    /// `FactorySim.Enters`: input slot index or -1.
    pub fn enters(&self, t: usize, x: i32, z: i32, dir: i32) -> i32 {
        let p = &self.buildings[t];
        let d = &self.defs[p.def];
        let rot = p.rot;
        match d.kind {
            Kind::Belt | Kind::Merger => {
                if dir != opposite(rot) {
                    0
                } else {
                    -1
                }
            }
            Kind::Splitter | Kind::Sorter => {
                if dir == rot {
                    0
                } else {
                    -1
                }
            }
            Kind::Crossing => dir & 1,
            Kind::Machine | Kind::Vault => {
                if dir == rot && (x, z) == self.cell(t, self.lane(t), 0) {
                    0
                } else {
                    -1
                }
            }
            Kind::Assembler | Kind::Forge => {
                if dir == right(rot) && (x, z) == self.cell(t, 0, d.size_z / 2) {
                    0
                } else if dir == left(rot) && (x, z) == self.cell(t, d.size_x - 1, d.size_z / 2) {
                    1
                } else if (d.kind == Kind::Forge || d.machine == MachineType::Hightech)
                    && dir == rot
                    && (x, z) == self.cell(t, d.size_x / 2, 0)
                {
                    2
                } else {
                    -1
                }
            }
            Kind::Crane | Kind::Unused | Kind::Refinery => -1,
            Kind::Seller => 0,
            Kind::Bridge => {
                if p.setting == 0 && dir == rot {
                    0
                } else {
                    -1
                }
            }
        }
    }

    /// Cells (and travel directions) a building may hand cargo into (`Feeds` semantics).
    pub fn feed_targets(&self, b: usize) -> Vec<(i32, i32, i32)> {
        let p = &self.buildings[b];
        let d = &self.defs[p.def];
        match d.kind {
            Kind::Splitter => [p.rot, right(p.rot), left(p.rot)]
                .iter()
                .map(|&r| (p.x + DIR_X[r as usize], p.z + DIR_Z[r as usize], r))
                .collect(),
            Kind::Sorter => [p.rot, right(p.rot), left(p.rot)]
                .iter()
                .map(|&r| (p.x + DIR_X[r as usize], p.z + DIR_Z[r as usize], r))
                .collect(),
            Kind::Crossing => (0..4)
                .map(|r| (p.x + DIR_X[r as usize], p.z + DIR_Z[r as usize], r))
                .collect(),
            Kind::Seller | Kind::Forge => vec![],
            Kind::Bridge if p.setting == 0 => vec![],
            _ => {
                let (ox, oz) = self.output_cell(b);
                vec![(ox, oz, p.rot)]
            }
        }
    }

    fn held(&self, t: usize) -> Vec<Cargo> {
        let p = &self.buildings[t];
        (0..3).filter(|&i| p.has_in[i]).map(|i| p.inp[i]).collect()
    }

    fn job_of(&self, t: usize) -> Option<PrintJob> {
        let p = &self.buildings[t];
        let jobs = self.jobs_for(p.def);
        if jobs.is_empty() {
            None
        } else {
            Some(jobs[p.setting.clamp(0, jobs.len() as i32 - 1) as usize].clone())
        }
    }

    /// `FactorySim.Accepts`.
    fn accepts(&self, t: usize, c: &Cargo) -> bool {
        let p = &self.buildings[t];
        if self.defs[p.def].kind == Kind::Machine {
            recipes::takes(&self.defs[p.def], p.setting, c)
        } else {
            recipes::fit_in(self.job_of(t).as_ref(), &[*c])
        }
    }

    /// `FactorySim.IsFind` (game delegate): raw cargo that is golden or of a hands-only scrap
    /// type. The synthetic feed marks hands-only finds with `scrap == Cargo::FIND_SCRAP`.
    pub fn is_find(&self, c: &Cargo) -> bool {
        c.stage == 0 && (c.variant == 1 || c.scrap == Cargo::FIND_SCRAP)
    }

    /// `FactorySim.Offer`: the single transfer primitive.
    pub fn offer(
        &mut self,
        source: usize,
        fx: i32,
        fz: i32,
        dir: i32,
        c: Cargo,
        start: f32,
    ) -> bool {
        let x = fx + DIR_X[dir as usize];
        let z = fz + DIR_Z[dir as usize];
        if !self.in_bounds(x, z) {
            return false;
        }
        let t = match self.cells[self.idx(x, z)] {
            Some(t) if t != source => t,
            _ => return false,
        };
        let mut input = self.enters(t, x, z, dir);
        if input < 0 {
            return false;
        }
        let kind = self.kind(t);
        if kind == Kind::Seller {
            if self.is_find(&c) {
                self.finds_sold += 1;
            }
            self.sold_count += 1;
            self.sold_value += c.value;
            let e = self
                .sold_by_kind
                .entry((c.stage, c.group, c.variant))
                .or_default();
            e.count += 1;
            e.value += c.value;
            let m = &mut self.buildings[t].metrics;
            m.sold_count += 1;
            m.sold_value += c.value;
            return true;
        }
        let mut side: i32 = -1;
        let mut refuse = false;
        let mut ask = false;
        match kind {
            Kind::Machine | Kind::Assembler => {
                if !self.accepts(t, &c) {
                    refuse = true;
                } else if kind == Kind::Assembler {
                    let mut held = self.held(t);
                    held.push(c);
                    let job = self.job_of(t);
                    if !recipes::fit_in(job.as_ref(), &held) {
                        return false;
                    }
                    let p = &self.buildings[t];
                    if p.has_in[input as usize] {
                        let m = self.defs[p.def].machine;
                        let n = if m == MachineType::Hightech {
                            3
                        } else if m == MachineType::Assembly {
                            2
                        } else {
                            1
                        };
                        match (0..n).find(|&i| !p.has_in[i]) {
                            Some(i) => input = i as i32,
                            None => return false,
                        }
                    }
                }
            }
            Kind::Forge => {
                // ForgeWants(forge, c) = Wants(c, Waiting(forge, ForgeGoods.Of(c)))
                let good = crate::solver::goals::forge_good_of(c.stage, c.group);
                let p = &self.buildings[t];
                let waiting = (0..3)
                    .filter(|&i| {
                        p.has_in[i]
                            && crate::solver::goals::forge_good_of(p.inp[i].stage, p.inp[i].group)
                                == good
                    })
                    .count() as i32;
                let ok = self
                    .forge_line
                    .as_ref()
                    .map(|f| f.wants(c.stage, c.group, c.variant, waiting))
                    .unwrap_or(false);
                if !ok {
                    refuse = true;
                }
            }
            Kind::Vault => {
                if self.buildings[t].kept.len() as i32 >= self.settings.vault_places.max(1)
                    && self.is_find(&c)
                {
                    refuse = true;
                }
            }
            Kind::Merger => {
                let rot = self.buildings[t].rot;
                side = if dir == rot {
                    0
                } else if dir == right(rot) {
                    1
                } else {
                    2
                };
                let p = &self.buildings[t];
                if p.has_in[0] {
                    ask = true;
                } else if p.turn != 0 {
                    if let Some(asked) = p.asked {
                        for k in 1..=3 {
                            let s = (p.turn - 1 + k).rem_euclid(3);
                            if s == side {
                                break;
                            }
                            if asked[s as usize] > 0 && asked[s as usize] >= self.step_count - 1 {
                                ask = true;
                                break;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        if refuse {
            let p = &mut self.buildings[t];
            p.refused = true;
            p.refused_load = c;
            return false;
        }
        if ask {
            let sc = self.step_count;
            let p = &mut self.buildings[t];
            let a = p.asked.get_or_insert([0; 3]);
            a[side as usize] = sc;
            return false;
        }
        let p = &mut self.buildings[t];
        match input {
            0 => {
                if p.has_in[0] {
                    return false;
                }
                p.inp[0] = c;
                p.has_in[0] = true;
                p.from = dir;
                if matches!(
                    kind,
                    Kind::Belt
                        | Kind::Splitter
                        | Kind::Sorter
                        | Kind::Crossing
                        | Kind::Merger
                        | Kind::Bridge
                ) {
                    p.progress = start;
                }
                if side >= 0 {
                    p.turn = side + 1;
                    if let Some(a) = p.asked.as_mut() {
                        a[side as usize] = 0;
                    }
                }
            }
            1 => {
                if p.has_in[1] {
                    return false;
                }
                p.inp[1] = c;
                p.has_in[1] = true;
                p.from2 = dir;
                if matches!(
                    kind,
                    Kind::Belt | Kind::Splitter | Kind::Sorter | Kind::Crossing | Kind::Merger
                ) {
                    p.progress2 = start;
                }
            }
            2 => {
                if p.has_in[2] {
                    return false;
                }
                p.inp[2] = c;
                p.has_in[2] = true;
            }
            _ => return false,
        }
        p.metrics.received += 1;
        true
    }

    // ---------------------------------------------------------------- tick
    /// `FactorySim.Tick`: at most 10 equal sub-steps of <= 0.05 s.
    pub fn tick(&mut self, dt: f32) {
        let n = ((dt / MAX_STEP) as f64).ceil() as i32;
        let n = n.clamp(1, 10);
        let total = dt.min(n as f32 * MAX_STEP);
        let sub = total / n as f32;
        for _ in 0..n {
            self.step(sub);
        }
    }

    /// Run for `seconds` of game time at a fixed frame rate.
    pub fn run(&mut self, seconds: f64, fps: f32) {
        let dt = 1.0 / fps;
        let frames = (seconds * fps as f64).round() as i64;
        for _ in 0..frames {
            self.tick(dt);
        }
    }

    pub fn reset_metrics(&mut self) {
        for b in &mut self.buildings {
            b.metrics = BuildingMetrics::default();
        }
        self.sold_by_kind.clear();
        self.sold_count = 0;
        self.sold_value = 0.0;
        self.forge_took = [0; crate::solver::goals::FORGE_GOODS];
        self.forge_last = [0.0; crate::solver::goals::FORGE_GOODS];
        self.finds_kept = 0;
        self.finds_sold = 0;
        self.clock = 0.0;
    }

    /// Drone deliveries (ForecastFeed model): `due = min(due + rate*dt, 3)`, hand over one load
    /// at the crane's exit cell (start 0.5) whenever `due >= 1`.
    fn step_drones(&mut self, dt: f32) {
        if self.drones_active <= 0 {
            return;
        }
        if self.drone_due.len() < self.buildings.len() {
            self.drone_due.resize(self.buildings.len(), 0.0);
        }
        let mut left = self.drones_active;
        for c in 0..self.buildings.len() {
            if self.kind(c) != Kind::Crane {
                continue;
            }
            let want = (self.buildings[c].setting >> 8).clamp(0, drones::MAX_PER_CRANE);
            let n = want.min(left);
            left -= n;
            if n <= 0 {
                continue;
            }
            let rate = self
                .drone_logs
                .get(&c)
                .and_then(|l| l.rate_for(n))
                .unwrap_or_else(|| (n as f64 * self.drone_per_drone).min(self.drone_unload_cap));
            let due = (self.drone_due[c] + rate * dt as f64).min(drones::DUE_CAP);
            self.drone_due[c] = due;
            if due < 1.0 {
                continue;
            }
            let replay = self
                .drone_logs
                .get(&c)
                .filter(|l| !l.groups.is_empty())
                .map(|l| l.groups[l.next % l.groups.len()]);
            let cargo = match replay {
                Some(g) => Cargo::raw(g, self.raw_value),
                None => {
                    let p = &self.buildings[c];
                    self.feed.drone_cargo(c, p)
                }
            };
            let (ex, ez) = self.exit_cell(c);
            let rot = self.buildings[c].rot;
            if self.offer(c, ex, ez, rot, cargo, CRANE_SETS_DOWN) {
                self.drone_due[c] -= 1.0;
                self.buildings[c].metrics.drone_loads += 1;
                if let Some(l) = self.drone_logs.get_mut(&c) {
                    l.next += 1;
                }
            }
        }
    }

    fn step(&mut self, dt: f32) {
        self.step_count += 1;
        self.step_drones(dt);
        self.clock += dt as f64;
        if self.order_dirty {
            self.reorder();
        }
        let order = std::mem::take(&mut self.order);
        for &b in &order {
            match self.kind(b) {
                Kind::Belt | Kind::Merger => self.step_belt(b, dt),
                Kind::Splitter => self.step_splitter(b, dt),
                Kind::Sorter => self.step_sorter(b, dt),
                Kind::Crossing => self.step_crossing(b, dt),
                Kind::Machine => self.step_machine(b, dt),
                Kind::Assembler => self.step_assembler(b, dt),
                Kind::Crane => self.step_crane(b, dt),
                Kind::Vault => self.step_vault(b, dt),
                Kind::Forge => self.step_forge(b, dt),
                Kind::Bridge => self.step_bridge(b, dt),
                Kind::Refinery => self.step_refinery(b, dt),
                Kind::Seller | Kind::Unused => {}
            }
            let p = &mut self.buildings[b];
            let dtd = dt as f64;
            if p.working {
                p.metrics.working += dtd;
            }
            if p.blocked {
                p.metrics.blocked += dtd;
            }
            if p.refused {
                p.metrics.refused += dtd;
            }
            if p.has_in[0] || p.has_in[1] || p.has_in[2] {
                p.metrics.occupied += dtd;
            }
            if p.starved {
                p.metrics.starved += dtd;
            }
        }
        self.order = order;
    }

    fn children(&self, b: usize) -> Vec<usize> {
        let p = &self.buildings[b];
        let mut v = Vec::new();
        match self.kind(b) {
            Kind::Belt | Kind::Merger => {
                if let Some(c) = self.at(p.x + DIR_X[p.rot as usize], p.z + DIR_Z[p.rot as usize]) {
                    v.push(c);
                }
            }
            Kind::Splitter | Kind::Sorter | Kind::Crossing => {
                for d in 0..4 {
                    if let Some(c) = self.at(p.x + DIR_X[d], p.z + DIR_Z[d]) {
                        v.push(c);
                    }
                }
            }
            Kind::Seller => {}
            Kind::Bridge => {
                if p.setting == 0 {
                    if let Some(c) = p.pair {
                        v.push(c);
                    }
                } else {
                    let (ox, oz) = self.output_cell(b);
                    if let Some(c) = self.at(ox, oz) {
                        v.push(c);
                    }
                }
            }
            _ => {
                let (ox, oz) = self.output_cell(b);
                if let Some(c) = self.at(ox, oz) {
                    v.push(c);
                }
            }
        }
        v
    }

    /// `FactorySim.Reorder` / `Visit`: DFS post-order (downstream first). Iterative to avoid deep recursion.
    fn reorder(&mut self) {
        self.order_dirty = false;
        self.link_bridges();
        let n = self.buildings.len();
        let mut visited = vec![false; n];
        let mut order = Vec::with_capacity(n);
        for root in 0..n {
            if visited[root] {
                continue;
            }
            visited[root] = true;
            let mut stack: Vec<(usize, Vec<usize>, usize)> = vec![(root, self.children(root), 0)];
            while let Some(top) = stack.last_mut() {
                if top.2 < top.1.len() {
                    let c = top.1[top.2];
                    top.2 += 1;
                    if !visited[c] {
                        visited[c] = true;
                        let ch = self.children(c);
                        stack.push((c, ch, 0));
                    }
                } else {
                    order.push(top.0);
                    stack.pop();
                }
            }
        }
        self.order = order;
    }

    // ---------------------------------------------------------------- steppers
    #[inline]
    fn advance(p: &mut f32, dt: f32, speed: f32) -> bool {
        *p = (*p + dt * speed).min(1.0);
        *p >= 1.0
    }

    fn step_belt(&mut self, b: usize, dt: f32) {
        let speed = self.settings.belt_speed;
        let p = &mut self.buildings[b];
        p.working = p.has_in[0];
        if !p.has_in[0] {
            return;
        }
        if !Self::advance(&mut p.progress, dt, speed) {
            return;
        }
        let (x, z, r, c) = (p.x, p.z, p.rot, p.inp[0]);
        let ok = self.offer(b, x, z, r, c, 0.0);
        let p = &mut self.buildings[b];
        p.blocked = !ok;
        if ok {
            p.has_in[0] = false;
        }
    }

    fn step_splitter(&mut self, b: usize, dt: f32) {
        let speed = self.settings.belt_speed;
        let p = &mut self.buildings[b];
        p.working = p.has_in[0];
        if !p.has_in[0] || !Self::advance(&mut p.progress, dt, speed) {
            return;
        }
        let (x, z, rot, c, turn) = (p.x, p.z, p.rot, p.inp[0], p.turn);
        for i in 0..3 {
            let k = (turn + i) % 3;
            let d = match k {
                0 => rot,
                1 => right(rot),
                _ => left(rot),
            };
            if self.offer(b, x, z, d, c, 0.0) {
                let p = &mut self.buildings[b];
                p.has_in[0] = false;
                p.blocked = false;
                p.turn = (k + 1) % 3;
                return;
            }
        }
        self.buildings[b].blocked = true;
    }

    /// `SorterWays.Get` -> exit direction.
    pub fn sorter_exit(rot: i32, setting: i32, c: &Cargo) -> i32 {
        let cat = category_of(c.group) as i32;
        let mut way = (setting >> (2 * cat)) & 3;
        if way > 2 {
            way = 0;
        }
        match way {
            1 => right(rot),
            2 => left(rot),
            _ => rot,
        }
    }

    fn step_sorter(&mut self, b: usize, dt: f32) {
        let speed = self.settings.belt_speed;
        let p = &mut self.buildings[b];
        p.working = p.has_in[0];
        if !p.has_in[0] || !Self::advance(&mut p.progress, dt, speed) {
            return;
        }
        let (x, z, c) = (p.x, p.z, p.inp[0]);
        let d = Self::sorter_exit(p.rot, p.setting, &c);
        let ok = self.offer(b, x, z, d, c, 0.0);
        let p = &mut self.buildings[b];
        p.blocked = !ok;
        if ok {
            p.has_in[0] = false;
        }
    }

    fn step_crossing(&mut self, b: usize, dt: f32) {
        let speed = self.settings.belt_speed;
        let mut fail_a = false;
        let mut fail_b = false;
        {
            let p = &mut self.buildings[b];
            p.working = p.has_in[0] || p.has_in[1];
        }
        if self.buildings[b].has_in[0] {
            let p = &mut self.buildings[b];
            if Self::advance(&mut p.progress, dt, speed) {
                let (x, z, d, c) = (p.x, p.z, p.from, p.inp[0]);
                let ok = self.offer(b, x, z, d, c, 0.0);
                fail_a = !ok;
                if ok {
                    self.buildings[b].has_in[0] = false;
                }
            }
        }
        if self.buildings[b].has_in[1] {
            let p = &mut self.buildings[b];
            if Self::advance(&mut p.progress2, dt, speed) {
                let (x, z, d, c) = (p.x, p.z, p.from2, p.inp[1]);
                let ok = self.offer(b, x, z, d, c, 0.0);
                fail_b = !ok;
                if ok {
                    self.buildings[b].has_in[1] = false;
                }
            }
        }
        self.buildings[b].blocked = fail_a || fail_b;
    }

    /// `FactorySim.Deliver`: push a finished output first.
    fn deliver(&mut self, m: usize) -> bool {
        if !self.buildings[m].has_out {
            return true;
        }
        let (ex, ez) = self.exit_cell(m);
        let (rot, out) = (self.buildings[m].rot, self.buildings[m].out);
        let ok = self.offer(m, ex, ez, rot, out, 0.0);
        let p = &mut self.buildings[m];
        p.blocked = !ok;
        if ok {
            p.has_out = false;
        }
        ok
    }

    fn step_machine(&mut self, m: usize, dt: f32) {
        self.buildings[m].refused = false;
        if !self.deliver(m) || !self.buildings[m].has_in[0] {
            self.buildings[m].working = false;
            return;
        }
        let def = self.buildings[m].def;
        let setting = self.buildings[m].setting;
        let inp = self.buildings[m].inp[0];
        let (res, need, made);
        if recipes::takes(&self.defs[def], setting, &inp) {
            let jobs = self.jobs_for(def);
            let mut value = self.defs[def].value_factor as f64 * inp.value;
            let mut variant = 0;
            if self.defs[def].machine == MachineType::Printer && !jobs.is_empty() {
                variant = setting.clamp(0, jobs.len() as i32 - 1);
                value = jobs[variant as usize].price;
            }
            res = Cargo {
                stage: inp.stage + 1,
                group: inp.group,
                variant,
                scrap: -1,
                value,
            };
            need = recipes::seconds(&self.defs[def], setting, jobs) * self.settings.machine_time;
            made = true;
            let p = &mut self.buildings[m];
            p.working = true;
            p.progress += dt;
        } else {
            res = inp;
            need = PASS_SECONDS;
            made = false;
            let p = &mut self.buildings[m];
            p.working = false;
            p.progress += dt;
        }
        let p = &mut self.buildings[m];
        if need > p.progress {
            return;
        }
        p.out = res;
        p.has_out = true;
        p.has_in[0] = false;
        p.progress = 0.0;
        p.working = false;
        if made {
            p.metrics.produced += 1;
        }
    }

    fn step_assembler(&mut self, m: usize, dt: f32) {
        {
            let p = &mut self.buildings[m];
            p.refused = false;
            p.working = false;
        }
        if !self.deliver(m) {
            return;
        }
        let def = self.buildings[m].def;
        let machine = self.defs[def].machine;
        let setting = self.buildings[m].setting;
        let held = self.held(m);
        let job = self.job_of(m);
        let jobs_len = self.jobs_for(def).len() as i32;
        if let Some(j) = &job {
            if matches!(machine, MachineType::Hightech | MachineType::Assembly)
                && !j.inputs.is_empty()
                && held.len() == j.inputs.len()
                && recipes::fit_in(Some(j), &held)
            {
                let res = Cargo {
                    stage: if machine == MachineType::Hightech {
                        5
                    } else {
                        4
                    },
                    group: 5,
                    variant: setting.clamp(0, (jobs_len - 1).max(0)),
                    scrap: -1,
                    value: j.price,
                };
                let need = recipes::seconds(&self.defs[def], setting, self.jobs_for(def))
                    * self.settings.machine_time;
                let p = &mut self.buildings[m];
                p.working = true;
                p.progress += dt;
                if need > p.progress {
                    return;
                }
                p.out = res;
                p.has_out = true;
                p.has_in = [false; 3];
                p.progress = 0.0;
                p.working = false;
                p.metrics.produced += 1;
                return;
            }
        }
        if recipes::fit_in(job.as_ref(), &held) {
            self.buildings[m].progress2 = 0.0;
            return;
        }
        let p = &self.buildings[m];
        let occupied: Vec<usize> = (0..3).filter(|&i| p.has_in[i]).collect();
        let reject = occupied
            .iter()
            .copied()
            .find(|&i| !recipes::fit_in(job.as_ref(), &[p.inp[i]]))
            .or_else(|| occupied.first().copied());
        let p = &mut self.buildings[m];
        let r = match reject {
            Some(r) => r,
            None => {
                p.progress2 = 0.0;
                return;
            }
        };
        p.progress2 += dt;
        if PASS_SECONDS > p.progress2 {
            return;
        }
        p.progress2 = 0.0;
        p.has_out = true;
        p.out = p.inp[r];
        p.has_in[r] = false;
    }

    fn step_crane(&mut self, c: usize, dt: f32) {
        let period = CRANE_MIN_PERIOD.max(self.settings.crane_seconds);
        {
            let p = &mut self.buildings[c];
            if p.phase <= 0.0 && !p.holding {
                p.retry -= dt;
                if p.retry > 0.0 {
                    return;
                }
                let ok = self.feed.choose(c, p);
                p.starved = !ok;
                if p.starved {
                    p.retry = 1.0;
                    return;
                }
            }
            if !p.holding {
                p.phase += dt / period;
                if CRANE_GRAB_PHASE > p.phase {
                    return;
                }
                match self.feed.take(c, p) {
                    Some(cg) => {
                        p.out = cg;
                        p.holding = true;
                    }
                    None => {
                        p.phase = 0.0;
                        return;
                    }
                }
            }
            p.phase = (p.phase + dt / period).min(1.0);
            if 1.0 > p.phase {
                return;
            }
        }
        if !self.buildings[c].aside {
            let (ex, ez) = self.exit_cell(c);
            let (rot, out) = (self.buildings[c].rot, self.buildings[c].out);
            let ok = self.offer(c, ex, ez, rot, out, CRANE_SETS_DOWN);
            self.buildings[c].blocked = !ok;
            if !ok {
                return;
            }
            self.buildings[c].metrics.handed += 1;
        } else {
            let p = &mut self.buildings[c];
            self.feed.put_aside(c, p);
            p.aside = false;
            p.blocked = false;
        }
        let p = &mut self.buildings[c];
        p.holding = false;
        p.phase = 0.0;
        p.retry = 0.0;
    }

    fn step_vault(&mut self, v: usize, dt: f32) {
        self.buildings[v].refused = false;
        if !self.deliver(v) || !self.buildings[v].has_in[0] {
            self.buildings[v].working = false;
            return;
        }
        let inp = self.buildings[v].inp[0];
        let places = self.settings.vault_places.max(1) as usize;
        if self.is_find(&inp) {
            let p = &mut self.buildings[v];
            p.working = false;
            if p.kept.len() >= places {
                return;
            }
            p.kept.push(inp);
            p.has_in[0] = false;
            self.finds_kept += 1;
            let p = &mut self.buildings[v];
            p.progress = 0.0;
            return;
        }
        let p = &mut self.buildings[v];
        p.working = true;
        p.progress += dt;
        if VAULT_PASS_SECONDS > p.progress {
            return;
        }
        p.out = p.inp[0];
        p.has_out = true;
        p.has_in[0] = false;
        p.progress = 0.0;
        p.working = false;
    }

    fn step_forge(&mut self, f: usize, dt: f32) {
        let fs = self.forge_seconds;
        let p = &mut self.buildings[f];
        p.refused = false;
        let slot = (0..3).find(|&i| p.has_in[i]);
        match slot {
            None => {
                p.working = false;
                p.progress = 0.0;
            }
            Some(s) => {
                p.working = true;
                p.progress += dt;
                if 0.05f32.max(fs) > p.progress {
                    return;
                }
                p.progress = 0.0;
                p.has_in[s] = false;
                // ForgeTook -> ForgeSystem.Took(cargo)
                let c = p.inp[s];
                if let Some(fl) = self.forge_line.as_mut() {
                    if let Some(g) = fl.took(c.stage, c.group, c.variant) {
                        self.forge_took[g] += 1;
                        self.forge_last[g] = self.clock;
                    }
                }
            }
        }
    }

    fn step_refinery(&mut self, r: usize, dt: f32) {
        self.buildings[r].refused = false;
        if !self.deliver(r) || !(self.buildings[r].fuel > 0.0) {
            self.buildings[r].working = false;
            return;
        }
        let def = self.buildings[r].def;
        let setting = self.buildings[r].setting;
        let need = if setting == 1 {
            15.0
        } else {
            0.2f32.max(self.defs[def].seconds)
        } * self.settings.machine_time;
        let vf = self.defs[def].value_factor as f64;
        let (raw, fuel_v, endless) = (self.raw_value, self.fuel_value, self.endless_fuel);
        let p = &mut self.buildings[r];
        p.working = true;
        p.progress += dt;
        if need > p.progress {
            return;
        }
        p.progress = 0.0;
        if !endless {
            let loads = if setting == 1 { 240.0 } else { 960.0 };
            p.fuel = (p.fuel - 1.0 / loads).max(0.0);
        }
        if p.fuel < 0.0001 {
            p.fuel = 0.0;
        }
        p.out = if setting == 1 {
            Cargo {
                stage: 3,
                group: 3,
                variant: 0,
                scrap: -1,
                value: fuel_v,
            }
        } else {
            Cargo {
                stage: 1,
                group: 2,
                variant: 0,
                scrap: -1,
                value: vf * raw,
            }
        };
        p.has_out = true;
        p.metrics.produced += 1;
    }

    // ---------------------------------------------------------------- bridges
    fn link_bridges(&mut self) {
        for s in self.span_over.iter_mut() {
            *s = None;
        }
        let n = self.buildings.len();
        for b in 0..n {
            if self.kind(b) == Kind::Bridge && self.buildings[b].setting != 0 {
                self.buildings[b].pair = None;
            }
        }
        for up in 0..n {
            if self.kind(up) != Kind::Bridge || self.buildings[up].setting != 0 {
                continue;
            }
            let (ux, uz, rot) = (
                self.buildings[up].x,
                self.buildings[up].z,
                self.buildings[up].rot,
            );
            let mut pair = None;
            let mut gap = 0;
            for d in 1..=5 {
                if let Some(p) = self.at(ux + d * DIR_X[rot as usize], uz + d * DIR_Z[rot as usize])
                {
                    if self.kind(p) == Kind::Bridge {
                        let pp = &self.buildings[p];
                        if pp.rot == rot && pp.setting != 0 && pp.pair.is_none() {
                            pair = Some(p);
                            gap = d;
                        }
                        break;
                    }
                }
            }
            self.buildings[up].pair = pair;
            if let Some(p) = pair {
                self.buildings[p].pair = Some(up);
            }
            let gap = if pair.is_some() { gap - 1 } else { 0 } as usize;
            if self.buildings[up].span.len() != gap {
                let u = &mut self.buildings[up];
                u.span = vec![Cargo::default(); gap];
                u.span_has = vec![false; gap];
                u.span_at = vec![0.0; gap];
            }
            for k in 1..=gap as i32 {
                let (cx, cz) = (ux + k * DIR_X[rot as usize], uz + k * DIR_Z[rot as usize]);
                if self.in_bounds(cx, cz) {
                    let i = self.idx(cx, cz);
                    self.span_over[i] = Some(up);
                }
            }
        }
    }

    fn give_down(&mut self, down: usize, c: Cargo) -> bool {
        let d = &mut self.buildings[down];
        if d.has_in[0] {
            return false;
        }
        d.inp[0] = c;
        d.has_in[0] = true;
        d.from = d.rot;
        d.progress = 0.0;
        d.blocked = false;
        true
    }

    fn step_bridge(&mut self, b: usize, dt: f32) {
        let speed = self.settings.belt_speed;
        if self.buildings[b].setting != 0 {
            let p = &mut self.buildings[b];
            if p.has_in[0] && Self::advance(&mut p.progress, dt, speed) {
                let (x, z, r, c) = (p.x, p.z, p.rot, p.inp[0]);
                let ok = self.offer(b, x, z, r, c, 0.0);
                let p = &mut self.buildings[b];
                p.blocked = !ok;
                if ok {
                    p.has_in[0] = false;
                }
            }
            let p = &mut self.buildings[b];
            p.working = p.has_in[0];
            return;
        }
        let n = self.buildings[b].span.len();
        let down = self.buildings[b].pair;
        let mut moved = false;
        for i in (0..n).rev() {
            if !self.buildings[b].span_has[i] {
                continue;
            }
            moved = true;
            {
                let p = &mut self.buildings[b];
                p.span_at[i] = (p.span_at[i] + dt * speed).min(1.0);
                if p.span_at[i] < 1.0 {
                    continue;
                }
            }
            if i != n - 1 {
                let p = &mut self.buildings[b];
                if p.span_has[i + 1] {
                    continue;
                }
                p.span[i + 1] = p.span[i];
                p.span_has[i + 1] = true;
                p.span_at[i + 1] = 0.0;
                p.span_has[i] = false;
            } else {
                let c = self.buildings[b].span[i];
                if let Some(d) = down {
                    if self.give_down(d, c) {
                        self.buildings[b].span_has[i] = false;
                    }
                }
            }
        }
        let has_in = self.buildings[b].has_in[0];
        self.buildings[b].working = moved || has_in;
        if !has_in {
            self.buildings[b].blocked = false;
            return;
        }
        if !Self::advance(&mut self.buildings[b].progress, dt, speed) {
            return;
        }
        let d = match down {
            None => {
                self.buildings[b].blocked = true;
                return;
            }
            Some(d) => d,
        };
        let c = self.buildings[b].inp[0];
        if n == 0 {
            let ok = self.give_down(d, c);
            let p = &mut self.buildings[b];
            p.blocked = !ok;
            if ok {
                p.has_in[0] = false;
            }
            return;
        }
        let p = &mut self.buildings[b];
        if p.span_has[0] {
            p.blocked = true;
            return;
        }
        p.span[0] = c;
        p.span_has[0] = true;
        p.span_at[0] = 0.0;
        p.blocked = false;
        p.has_in[0] = false;
    }
}

const CRANE_MIN_PERIOD: f32 = 0.5;

/// `ScrapFortune.Factory.Recipes` (static).
pub mod recipes {
    use super::{category_of, Cargo, PrintJob, SimDef};
    use crate::data::{Kind, MachineType};

    pub fn shredder_category(setting: i32) -> usize {
        if setting < 0 {
            0
        } else if setting >= 2 {
            1
        } else {
            setting as usize
        }
    }

    pub fn takes(def: &SimDef, setting: i32, c: &Cargo) -> bool {
        match def.machine {
            MachineType::Shredder => {
                c.stage == 0 && category_of(c.group) == shredder_category(setting)
            }
            MachineType::Smelter => c.stage == 1 && c.group == 0,
            MachineType::Former => c.stage == 1 && c.group == 2,
            MachineType::Mill => c.stage == 2 && c.group == 0,
            MachineType::Extruder => c.stage == 2 && c.group == 2,
            MachineType::Printer => c.stage == 3 && c.group == 2,
            _ => false,
        }
    }

    pub fn seconds(def: &SimDef, setting: i32, jobs: &[PrintJob]) -> f32 {
        if def.kind == Kind::Refinery {
            return if setting == 1 {
                15.0
            } else {
                0.2f32.max(def.seconds)
            };
        }
        if !jobs.is_empty() {
            let j = &jobs[setting.clamp(0, jobs.len() as i32 - 1) as usize];
            if j.seconds > 0.0 {
                return j.seconds;
            }
        }
        def.seconds
    }

    pub fn same_kind(a: &Cargo, b: &Cargo) -> bool {
        a.stage == b.stage && a.group == b.group && a.variant == b.variant && a.stage > 0
    }

    /// `Recipes.FitIn`: greedy distinct matching of loads to job inputs (values ignored).
    pub fn fit_in(job: Option<&PrintJob>, loads: &[Cargo]) -> bool {
        let job = match job {
            Some(j) => j,
            None => return false,
        };
        if loads.len() > job.inputs.len() {
            return false;
        }
        let mut used = vec![false; job.inputs.len()];
        for l in loads {
            match (0..job.inputs.len()).find(|&i| !used[i] && same_kind(l, &job.inputs[i])) {
                Some(i) => used[i] = true,
                None => return false,
            }
        }
        true
    }
}
