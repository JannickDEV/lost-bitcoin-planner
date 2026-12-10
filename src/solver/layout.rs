//! Spatial layout: turns a [`Plan`] into exact building coordinates.
//!
//! Approach:
//! 1. cranes go on legal deck edges (fixed cranes stay put);
//! 2. every functional unit is a rigid *module* (machine bank, sorter, seller) with declared
//!    input cells, output cells and keep-out cells (splitter/sorter outputs that must stay empty);
//! 3. modules are placed greedily in flow order, each next to its upstream output, and connected
//!    by A* belt routes that never touch another module's ports or keep-out cells.
//!
//! Correctness rules this relies on (from `FactorySim`): a belt only offers forward; splitters,
//! sorters, machines and cranes only offer into their declared output cells; a belt accepts from
//! every direction except head-on. Hence a route can only interact with its own endpoints.

use super::deck::Deck;
use super::plan::{
    AssemblyPlan, GroupPlan, LinePlan, Plan, Sink, Source, StagePlan, CAT_METAL, CAT_PLASTIC,
    CAT_REST,
};
use crate::data::{GameData, Kind};
use crate::sim::{left, opposite, right, DIR_X, DIR_Z};
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::collections::HashMap;

/// One building of a blueprint.
#[derive(Debug, Clone, Serialize)]
pub struct BpItem {
    pub def: String,
    pub kind: Kind,
    pub x: i32,
    pub z: i32,
    pub rot: i32,
    pub setting: i32,
    /// Printers: setting to start with until the tool forge stage is full, then `setting`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_setting: Option<i32>,
    /// Human-readable role (e.g. "line 1 stage 2 bank").
    pub role: String,
    /// Group / line / stage indices for highlighting (`usize::MAX` when not applicable).
    pub group: usize,
    pub line: usize,
    pub stage: usize,
    pub fixed: bool,
    /// Drone history of an imported crane (save analysis only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drone_log: Option<crate::sim::drones::DroneLog>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Blueprint {
    pub width: i32,
    pub height: i32,
    pub items: Vec<BpItem>,
    /// Cells that must stay empty (unused splitter / sorter outputs).
    pub keepouts: Vec<(i32, i32)>,
}

impl Blueprint {
    pub fn cost(&self, data: &GameData, price_percent: i32, skip_fixed: bool) -> f64 {
        self.items
            .iter()
            .filter(|i| !(skip_fixed && i.fixed))
            .map(|i| {
                let c = data.building(&i.def).map(|b| b.cost).unwrap_or(0.0);
                if price_percent == 100 || c <= 0.0 {
                    c
                } else {
                    crate::data::round_price(price_percent as f64 * c / 100.0)
                }
            })
            .sum()
    }
    pub fn count(&self, def: &str) -> usize {
        self.items.iter().filter(|i| i.def == def).count()
    }
}

// ------------------------------------------------------------------------------------- grid

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    Free,
    Blocked,
    Used(u32),
    Keep,
    /// Output target of a placed building; only that port's route may start here.
    Reserved(u32),
}

/// An output: the item leaves `from` moving `dir` into `cell`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutPort {
    pub cell: (i32, i32),
    pub dir: i32,
    pub id: u32,
}

/// Cells that accept an incoming item, with a bitmask of allowed travel directions.
#[derive(Debug, Clone, Default)]
pub struct InPort {
    pub cells: Vec<((i32, i32), u8)>,
}

impl InPort {
    fn accepts(&self, c: (i32, i32), dir: i32) -> bool {
        self.cells
            .iter()
            .any(|&(p, m)| p == c && m & (1 << dir) != 0)
    }
}

#[derive(Clone)]
struct Grid {
    w: i32,
    h: i32,
    cells: Vec<Cell>,
}

impl Grid {
    fn idx(&self, x: i32, z: i32) -> usize {
        (z * self.w + x) as usize
    }
    fn inb(&self, x: i32, z: i32) -> bool {
        x >= 0 && z >= 0 && x < self.w && z < self.h
    }
    fn get(&self, x: i32, z: i32) -> Cell {
        if self.inb(x, z) {
            self.cells[self.idx(x, z)]
        } else {
            Cell::Blocked
        }
    }
    fn set(&mut self, x: i32, z: i32, c: Cell) {
        if self.inb(x, z) {
            let i = self.idx(x, z);
            self.cells[i] = c;
        }
    }
}

// ------------------------------------------------------------------------------------ modules

#[derive(Debug, Clone)]
struct Part {
    def: &'static str,
    lx: i32,
    lz: i32,
    lrot: i32,
    setting: i32,
    sx: i32,
    sz: i32,
}

/// A rigid module in local coordinates (flow along local +z).
#[derive(Debug, Clone)]
struct Module {
    w: i32,
    h: i32,
    parts: Vec<Part>,
    keep: Vec<(i32, i32)>,
    /// (cell, allowed local directions mask)
    input: Vec<((i32, i32), u8)>,
    /// Second input set (assembly banks: the plastic feed).
    input2: Vec<((i32, i32), u8)>,
    /// Local cells in front of an input that is connected later; they must keep room to route.
    approach: Vec<(i32, i32)>,
    /// How many of `approach` must pass (all when 0).
    approach_min: usize,
    /// (exit target cell, local dir)
    outputs: Vec<((i32, i32), i32)>,
    role: String,
}

fn turn(sx: i32, sz: i32, lx: i32, lz: i32, r: i32) -> (i32, i32) {
    match r & 3 {
        0 => (lx, lz),
        1 => (lz, sx - 1 - lx),
        2 => (sx - 1 - lx, sz - 1 - lz),
        _ => (sz - 1 - lz, lx),
    }
}

fn rot_mask(m: u8, r: i32) -> u8 {
    let mut o = 0u8;
    for d in 0..4 {
        if m & (1 << d) != 0 {
            o |= 1 << ((d + r) & 3);
        }
    }
    o
}

const ALL_DIRS: u8 = 0b1111;

fn size_of(data: &GameData, id: &str) -> (i32, i32) {
    let b = data.building(id).expect("building");
    (b.size_x, b.size_z)
}

fn static_id(id: &str) -> &'static str {
    match id {
        "shredder" => "shredder",
        "smelter" => "smelter",
        "mill" => "mill",
        "former" => "former",
        "extruder" => "extruder",
        "printer" => "printer",
        "belt" => "belt",
        "splitter" => "splitter",
        "sorter" => "sorter",
        "seller" => "seller",
        "crane" => "crane",
        "merger" => "merger",
        "vault" => "vault",
        "assembly" => "assembly",
        "forge" => "forge",
        "refinery" => "refinery",
        "crossing" => "crossing",
        _ => "belt",
    }
}

/// Machine bank: k machines fed by a splitter column, collected by a belt column.
fn bank_module(data: &GameData, st: &StagePlan) -> Module {
    let id = static_id(&st.def);
    let (sx, sz) = size_of(data, id);
    let k = st.count.max(1) as i32;
    if k == 1 {
        // direct: machine in line, input at local (0,0) from behind, output ahead of (0, sz-1)
        return Module {
            w: sx,
            h: sz,
            parts: vec![Part {
                def: id,
                lx: 0,
                lz: 0,
                lrot: 0,
                setting: st.setting,
                sx,
                sz,
            }],
            keep: vec![],
            input: vec![((0, 0), 1 << 0)],
            input2: vec![],
            approach: vec![],
            approach_min: 0,
            outputs: vec![((0, sz), 0)],
            role: format!("{} x1", st.def),
        };
    }
    // machines face local +x (rot 1); with a 2x2 footprint the input is local (fx, z+1) from the
    // feed column, the exit is (fx+1, z+1) towards the collector column.
    assert!(sx == 2 && sz == 2, "bank modules assume 2x2 machines");
    let mut parts = Vec::new();
    let mut keep = Vec::new();
    for i in 0..k {
        parts.push(Part {
            def: "belt",
            lx: 1,
            lz: 2 * i,
            lrot: 0,
            setting: 0,
            sx: 1,
            sz: 1,
        });
        parts.push(Part {
            def: "splitter",
            lx: 1,
            lz: 2 * i + 1,
            lrot: 0,
            setting: 0,
            sx: 1,
            sz: 1,
        });
        parts.push(Part {
            def: id,
            lx: 2,
            lz: 2 * i,
            lrot: 1,
            setting: st.setting,
            sx,
            sz,
        });
        keep.push((0, 2 * i + 1));
    }
    for z in 1..2 * k {
        parts.push(Part {
            def: "belt",
            lx: 4,
            lz: z,
            lrot: 0,
            setting: 0,
            sx: 1,
            sz: 1,
        });
    }
    keep.push((1, 2 * k));
    Module {
        w: 5,
        h: 2 * k + 1,
        parts,
        keep,
        input: vec![((1, 0), 0b1011)], // from behind or either side (not head-on)
        input2: vec![],
        approach: vec![],
        approach_min: 0,
        outputs: vec![((4, 2 * k), 0)],
        role: format!("{} x{}", st.def, k),
    }
}

fn sorter_module(setting: i32) -> Module {
    Module {
        w: 3,
        h: 2,
        parts: vec![Part {
            def: "sorter",
            lx: 1,
            lz: 0,
            lrot: 0,
            setting,
            sx: 1,
            sz: 1,
        }],
        keep: vec![],
        input: vec![((1, 0), 1 << 0)],
        input2: vec![],
        approach: vec![],
        approach_min: 0,
        // ahead, right (+x), left (-x)
        outputs: vec![((1, 1), 0), ((2, 0), 1), ((0, 0), 3)],
        role: "sorter".into(),
    }
}

fn seller_module() -> Module {
    Module {
        w: 2,
        h: 2,
        parts: vec![Part {
            def: "seller",
            lx: 0,
            lz: 0,
            lrot: 0,
            setting: 0,
            sx: 2,
            sz: 2,
        }],
        keep: vec![],
        input: vec![
            ((0, 0), ALL_DIRS),
            ((1, 0), ALL_DIRS),
            ((0, 1), ALL_DIRS),
            ((1, 1), ALL_DIRS),
        ],
        input2: vec![],
        approach: vec![],
        approach_min: 0,
        outputs: vec![],
        role: "seller".into(),
    }
}

fn part(def: &'static str, lx: i32, lz: i32, lrot: i32, setting: i32, sx: i32, sz: i32) -> Part {
    Part {
        def,
        lx,
        lz,
        lrot,
        setting,
        sx,
        sz,
    }
}

/// Tool forge (3x3, rot 0): side ports at (0,1) from -x and (2,1) from +x, back port (1,0).
fn forge_module() -> Module {
    Module {
        w: 3,
        h: 3,
        parts: vec![part("forge", 0, 0, 0, 0, 3, 3)],
        keep: vec![],
        input: vec![((0, 1), 1 << 1), ((2, 1), 1 << 3), ((1, 0), 1 << 0)],
        input2: vec![],
        approach: vec![],
        approach_min: 0,
        outputs: vec![],
        role: "tool forge".into(),
    }
}

/// Forge tap: a splitter whose right output feeds the forge; ahead continues to the seller.
/// A splitter skips an output that refuses, so the line keeps selling once the stage is full.
fn tap_module() -> Module {
    Module {
        w: 3,
        h: 1,
        parts: vec![part("splitter", 1, 0, 0, 0, 1, 1)],
        keep: vec![(0, 0)],
        input: vec![((1, 0), 1 << 0)],
        input2: vec![],
        approach: vec![],
        approach_min: 0,
        outputs: vec![((1, 1), 0), ((2, 0), 1)],
        role: "forge tap".into(),
    }
}

/// Refinery (3x3, no input), output ahead of the middle lane.
fn refinery_module(setting: i32) -> Module {
    Module {
        w: 3,
        h: 3,
        parts: vec![part("refinery", 0, 0, 0, setting, 3, 3)],
        keep: vec![],
        input: vec![],
        input2: vec![],
        approach: vec![],
        approach_min: 0,
        outputs: vec![((1, 3), 0)],
        role: "refinery".into(),
    }
}

/// Assembly bank of `k` plants (rot +x) between a metal row (z=2) and a plastic row (z=6).
/// Each row has a splitter per plant whose side output enters the plant's port; whatever passes
/// every plant leaves the row as overflow. Products drop through a crossing on the metal row into
/// a collector row (z=0).
///
/// ```text
/// z=7  .  K  .  .  .  K  .  .      K = keep (unused splitter output)
/// z=6  >  S  >  >  >  S  >  >   -> plastic overflow
/// z=5  A  A  A  .  A  A  A  .
/// z=4  A  A  A  v  A  A  A  v      A = assembly plant, output at its +x side
/// z=3  A  A  A  v  A  A  A  v
/// z=2  >  S  >  X  >  S  >  X   -> metal overflow       X = crossing
/// z=1  .  K  .  v  .  K  .  v
/// z=0  .  .  .  >  >  >  >  >   -> products
/// ```
fn assembly_module(a: &AssemblyPlan) -> Module {
    let k = a.count.max(1) as i32;
    let job = a.job as i32;
    let mut parts = Vec::new();
    let mut keep = Vec::new();
    for i in 0..k {
        let x = 4 * i;
        parts.push(part("assembly", x, 3, 1, job, 3, 3));
        for (dx, def) in [(0, "belt"), (1, "splitter"), (2, "belt"), (3, "crossing")] {
            parts.push(part(
                def,
                x + dx,
                2,
                if def == "crossing" { 0 } else { 1 },
                0,
                1,
                1,
            ));
        }
        for (dx, def) in [(0, "belt"), (1, "splitter"), (2, "belt"), (3, "belt")] {
            parts.push(part(def, x + dx, 6, 1, 0, 1, 1));
        }
        for z in [4, 3, 1] {
            parts.push(part("belt", x + 3, z, 2, 0, 1, 1));
        }
        keep.push((x + 1, 1));
        keep.push((x + 1, 7));
    }
    for x in 3..4 * k {
        parts.push(part("belt", x, 0, 1, 0, 1, 1));
    }
    Module {
        w: 4 * k,
        h: 8,
        parts,
        keep,
        input: vec![((0, 2), (1 << 1) | (1 << 0))],
        input2: vec![((0, 6), (1 << 1) | (1 << 2))],
        approach: vec![],
        approach_min: 0,
        outputs: vec![((4 * k, 0), 1), ((4 * k, 2), 1), ((4 * k, 6), 1)],
        role: format!("assembly x{k}"),
    }
}

/// Free cells that must stay reachable in front of a later-connected input.
const APPROACH_AREA: usize = 60;
/// Cells kept free straight out of each unused forge port.
const FORGE_CORRIDOR: i32 = 5;

/// A module instantiated at a world position.
#[derive(Clone)]
struct Placed {
    items: Vec<(Part, i32, i32, i32)>, // part, world x, z, rot
    cells: Vec<(i32, i32)>,
    keep: Vec<(i32, i32)>,
    input: InPort,
    input2: InPort,
    approach: Vec<(i32, i32)>,
    outputs: Vec<((i32, i32), i32)>,
}

fn instantiate(m: &Module, ox: i32, oz: i32, r: i32) -> Placed {
    let tf = |lx: i32, lz: i32| {
        let (a, b) = turn(m.w, m.h, lx, lz, r);
        (ox + a, oz + b)
    };
    let mut items = Vec::new();
    let mut cells = Vec::new();
    for p in &m.parts {
        let mut minx = i32::MAX;
        let mut minz = i32::MAX;
        for cz in 0..p.sz {
            for cx in 0..p.sx {
                let (px, pz) = turn(p.sx, p.sz, cx, cz, p.lrot);
                let (wx, wz) = tf(p.lx + px, p.lz + pz);
                cells.push((wx, wz));
                minx = minx.min(wx);
                minz = minz.min(wz);
            }
        }
        items.push((p.clone(), minx, minz, (p.lrot + r) & 3));
    }
    let keep = m.keep.iter().map(|&(x, z)| tf(x, z)).collect();
    // Port coordinates may lie outside the module box: transform via the rotation of offsets.
    let tfo = |lx: i32, lz: i32| {
        // turn() is affine; apply it to an arbitrary point by linear extension
        let (a0, b0) = tf(0, 0);
        let (ax, bx) = tf(1, 0);
        let (az, bz) = tf(0, 1);
        (
            a0 + lx * (ax - a0) + lz * (az - a0),
            b0 + lx * (bx - b0) + lz * (bz - b0),
        )
    };
    let input = InPort {
        cells: m
            .input
            .iter()
            .map(|&((x, z), mk)| (tfo(x, z), rot_mask(mk, r)))
            .collect(),
    };
    let input2 = InPort {
        cells: m
            .input2
            .iter()
            .map(|&((x, z), mk)| (tfo(x, z), rot_mask(mk, r)))
            .collect(),
    };
    let approach = m.approach.iter().map(|&(x, z)| tfo(x, z)).collect();
    let outputs = m
        .outputs
        .iter()
        .map(|&((x, z), d)| (tfo(x, z), (d + r) & 3))
        .collect();
    Placed {
        items,
        cells,
        keep,
        input,
        input2,
        approach,
        outputs,
    }
}

// ------------------------------------------------------------------------------------ builder

pub struct Builder<'a> {
    data: &'a GameData,
    deck: &'a Deck,
    grid: Grid,
    pub bp: Blueprint,
    next_port: u32,
    /// Planned forge taps that found no room or no free forge port.
    missed_taps: usize,
    /// Where along the deck's width the cranes gather (0.5 = centre; layout variation).
    crane_side: f64,
    /// Order in which the lines behind a sorter are built (layout variation, 0..6).
    line_order: usize,
    sellers: Vec<InPort>,
    /// Sink and forge tap per (group, line) of the plan being laid out.
    sinks: HashMap<(usize, usize), (Sink, bool)>,
    /// Stages with a forge tap behind them, per (group, line).
    mids: HashMap<(usize, usize), Vec<usize>>,
    asm: Option<AsmState>,
    /// The placed tool forge.
    forge: Option<ForgeState>,
}

#[derive(Clone)]
struct ForgeState {
    ports: InPort,
    /// Corridors out of unused ports, kept free for later taps.
    hold: Vec<(i32, i32)>,
}

#[derive(Clone)]
struct AsmState {
    plan: AssemblyPlan,
    placed: bool,
    /// The input set still waiting for its feed: (slot, cells).
    pending: Option<(usize, InPort)>,
    /// Cell in front of the waiting input, kept free until it is connected.
    hold: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Copy)]
struct Tag {
    group: usize,
    line: usize,
    stage: usize,
}

const NONE: usize = usize::MAX;
/// Port id marking cells held for cranes that are placed later.
const CRANE_HOLD: u32 = u32::MAX - 7;

impl<'a> Builder<'a> {
    pub fn new(data: &'a GameData, deck: &'a Deck) -> Builder<'a> {
        let mut cells = vec![Cell::Free; (deck.w * deck.h) as usize];
        for (i, c) in cells.iter_mut().enumerate() {
            if !deck.buildable[i] {
                *c = Cell::Blocked;
            }
        }
        Builder {
            data,
            deck,
            grid: Grid {
                w: deck.w,
                h: deck.h,
                cells,
            },
            bp: Blueprint {
                width: deck.w,
                height: deck.h,
                items: vec![],
                keepouts: vec![],
            },
            next_port: 1,
            missed_taps: 0,
            crane_side: 0.5,
            line_order: 0,
            sellers: vec![],
            sinks: HashMap::new(),
            mids: HashMap::new(),
            asm: None,
            forge: None,
        }
    }

    /// Remember where each line of `plan` ends (seller, assembly bank, forge tap).
    pub fn set_plan(&mut self, plan: &Plan) {
        self.sinks.clear();
        self.mids.clear();
        for (g, gp) in plan.groups.iter().enumerate() {
            for (l, lp) in gp.lines.iter().enumerate() {
                self.sinks.insert((g, l), (lp.sink, lp.forge_tap));
                self.mids.insert((g, l), lp.mid_taps.clone());
            }
        }
        self.asm = plan.assembly.as_ref().map(|a| AsmState {
            plan: a.clone(),
            placed: false,
            pending: None,
            hold: None,
        });
        self.forge = None;
    }

    /// Whether every planned hub input got its feed.
    pub fn hubs_connected(&self) -> Result<(), String> {
        match &self.asm {
            Some(a) if !a.placed || a.pending.is_some() => {
                Err("the assembly bank did not get both feeds".into())
            }
            _ => Ok(()),
        }
    }

    fn add_item(
        &mut self,
        def: &str,
        x: i32,
        z: i32,
        rot: i32,
        setting: i32,
        role: String,
        tag: Tag,
        fixed: bool,
    ) -> usize {
        let b = self.data.building(def).unwrap();
        let (fx, fz) = if rot & 1 == 1 {
            (b.size_z, b.size_x)
        } else {
            (b.size_x, b.size_z)
        };
        let n = self.bp.items.len();
        for cz in z..z + fz {
            for cx in x..x + fx {
                self.grid.set(cx, cz, Cell::Used(n as u32));
            }
        }
        self.bp.items.push(BpItem {
            def: def.to_string(),
            kind: b.kind,
            x,
            z,
            rot,
            setting,
            role,
            group: tag.group,
            line: tag.line,
            stage: tag.stage,
            fixed,
            first_setting: None,
            drone_log: None,
        });
        n
    }

    fn reserve(&mut self, cell: (i32, i32), dir: i32) -> OutPort {
        let id = self.next_port;
        self.next_port += 1;
        if self.grid.get(cell.0, cell.1) == Cell::Free {
            self.grid.set(cell.0, cell.1, Cell::Reserved(id));
        }
        OutPort { cell, dir, id }
    }

    fn release(&mut self, p: &OutPort) {
        if self.grid.get(p.cell.0, p.cell.1) == Cell::Reserved(p.id) {
            self.grid.set(p.cell.0, p.cell.1, Cell::Free);
        }
    }

    // -------------------------------------------------------------------- cranes

    /// Crane output port for a crane placed at (x, z, rot).
    fn crane_out(&self, x: i32, z: i32, rot: i32) -> ((i32, i32), i32) {
        let (sx, sz) = size_of(self.data, "crane");
        let (ox, oz) = turn(sx, sz, sx / 2, sz - 1, rot);
        (
            (x + ox + DIR_X[rot as usize], z + oz + DIR_Z[rot as usize]),
            rot,
        )
    }

    /// All legal crane spots (x, z, rot) given the open zones.
    pub fn crane_spots(&self) -> Vec<(i32, i32, i32)> {
        let (sx, sz) = size_of(self.data, "crane");
        let mut v = Vec::new();
        for rot in 0..4 {
            let (fx, fz) = if rot & 1 == 1 { (sz, sx) } else { (sx, sz) };
            for z in 0..=self.deck.h - fz {
                for x in 0..=self.deck.w - fx {
                    let edge = match self.deck.crane_edge_ok(x, z, fx, fz) {
                        Some(e) => e,
                        None => continue,
                    };
                    if edge.inward_rot() != rot {
                        continue;
                    }
                    let mut ok = true;
                    for cz in z..z + fz {
                        for cx in x..x + fx {
                            if self.grid.get(cx, cz) != Cell::Free {
                                ok = false;
                            }
                        }
                    }
                    if !ok {
                        continue;
                    }
                    let (oc, _) = self.crane_out(x, z, rot);
                    if self.grid.get(oc.0, oc.1) != Cell::Free {
                        continue;
                    }
                    v.push((x, z, rot));
                }
            }
        }
        v
    }

    fn crane_center(&self, x: i32, z: i32, rot: i32) -> (f32, f32) {
        let (sx, sz) = size_of(self.data, "crane");
        let (fx, fz) = if rot & 1 == 1 { (sz, sx) } else { (sx, sz) };
        self.deck.world_center(x, z, fx, fz)
    }

    /// Choose `n` crane positions (keeping `fixed`), compact and respecting the spacing rule.
    pub fn choose_cranes(
        &self,
        fixed: &[(i32, i32, i32)],
        n: usize,
        seed: u64,
    ) -> Option<Vec<(i32, i32, i32)>> {
        let spots = self.crane_spots();
        let mut chosen: Vec<(i32, i32, i32)> = fixed.to_vec();
        if chosen.len() >= n {
            chosen.truncate(n);
            return Some(chosen);
        }
        let ok_with = |c: &[(i32, i32, i32)], s: &(i32, i32, i32)| {
            let cs = self.crane_center(s.0, s.1, s.2);
            c.iter().all(|o| {
                let co = self.crane_center(o.0, o.1, o.2);
                !self.deck.cranes_too_close(cs, co) && !overlap_rect(*o, *s, self.data)
            })
        };
        let mut best: Option<(f64, Vec<(i32, i32, i32)>)> = None;
        let starts: Vec<usize> = if chosen.is_empty() {
            let step = (spots.len() / 24).max(1);
            (0..spots.len())
                .step_by(step)
                .map(|i| (i + seed as usize) % spots.len().max(1))
                .collect()
        } else {
            vec![usize::MAX]
        };
        for &s0 in &starts {
            let mut c = chosen.clone();
            if s0 != usize::MAX {
                if spots.is_empty() || !ok_with(&c, &spots[s0]) {
                    continue;
                }
                c.push(spots[s0]);
            }
            while c.len() < n {
                // nearest legal spot to the current centroid
                let (mx, mz) = centroid(&c);
                let mut cand: Option<((i32, i32, i32), f64)> = None;
                for s in &spots {
                    if !ok_with(&c, s) {
                        continue;
                    }
                    let d = ((s.0 as f64 - mx).powi(2) + (s.1 as f64 - mz).powi(2)).sqrt();
                    if cand.map(|(_, bd)| d < bd).unwrap_or(true) {
                        cand = Some((*s, d));
                    }
                }
                match cand {
                    Some((s, _)) => c.push(s),
                    None => break,
                }
            }
            if c.len() < n {
                continue;
            }
            let (mx, mz) = centroid(&c);
            // spread + preference for open space in front (distance to deck centre)
            let spread: f64 = c
                .iter()
                .map(|s| ((s.0 as f64 - mx).powi(2) + (s.1 as f64 - mz).powi(2)).sqrt())
                .sum();
            let centre_pull = ((mx - self.deck.w as f64 * self.crane_side).abs()
                + (mz - self.deck.h as f64 / 2.0).abs())
                * if self.crane_side == 0.5 { 0.1 } else { 1.0 };
            let score = spread + centre_pull;
            if best.as_ref().map(|b| score < b.0).unwrap_or(true) {
                best = Some((score, c));
            }
        }
        best.map(|b| b.1)
    }

    pub fn place_crane(
        &mut self,
        x: i32,
        z: i32,
        rot: i32,
        setting: i32,
        g: usize,
        fixed: bool,
    ) -> Result<OutPort, String> {
        let (sx, sz) = size_of(self.data, "crane");
        let (fx, fz) = if rot & 1 == 1 { (sz, sx) } else { (sx, sz) };
        for cz in z..z + fz {
            for cx in x..x + fx {
                if !matches!(
                    self.grid.get(cx, cz),
                    Cell::Free | Cell::Reserved(CRANE_HOLD)
                ) {
                    return Err(format!("crane at ({x},{z}) does not fit"));
                }
            }
        }
        self.add_item(
            "crane",
            x,
            z,
            rot,
            setting,
            format!("crane (group {})", g + 1),
            Tag {
                group: g,
                line: NONE,
                stage: NONE,
            },
            fixed,
        );
        let (oc, d) = self.crane_out(x, z, rot);
        match self.grid.get(oc.0, oc.1) {
            Cell::Free => {}
            Cell::Reserved(CRANE_HOLD) => self.grid.set(oc.0, oc.1, Cell::Free),
            _ => return Err(format!("crane at ({x},{z}) has a blocked exit")),
        }
        Ok(self.reserve(oc, d))
    }

    /// Hold every chosen crane footprint and exit cell so earlier groups do not build on them.
    fn hold_cranes(&mut self, pos: &[(i32, i32, i32)]) {
        let (sx, sz) = size_of(self.data, "crane");
        for &(x, z, rot) in pos {
            let (fx, fz) = if rot & 1 == 1 { (sz, sx) } else { (sx, sz) };
            let (oc, _) = self.crane_out(x, z, rot);
            let mut cells: Vec<(i32, i32)> = vec![oc];
            for cz in z..z + fz {
                for cx in x..x + fx {
                    cells.push((cx, cz));
                }
            }
            for (cx, cz) in cells {
                if self.grid.get(cx, cz) == Cell::Free {
                    self.grid.set(cx, cz, Cell::Reserved(CRANE_HOLD));
                }
            }
        }
    }

    // -------------------------------------------------------------------- module placement

    fn fits(&self, p: &Placed, allow_port: Option<&OutPort>) -> bool {
        for &(x, z) in &p.cells {
            match self.grid.get(x, z) {
                Cell::Free => {}
                Cell::Reserved(id) if allow_port.map(|o| o.id == id).unwrap_or(false) => {}
                _ => return false,
            }
        }
        for &(x, z) in &p.keep {
            match self.grid.get(x, z) {
                Cell::Used(_) | Cell::Reserved(_) => return false,
                _ => {}
            }
            if p.cells.contains(&(x, z)) {
                return false;
            }
        }
        // output targets must be free and buildable
        for &((x, z), _) in &p.outputs {
            if self.grid.get(x, z) != Cell::Free
                || p.cells.contains(&(x, z))
                || p.keep.contains(&(x, z))
            {
                return false;
            }
        }
        true
    }

    fn commit(&mut self, m: &Module, p: &Placed, tag: Tag) -> Vec<OutPort> {
        for (part, x, z, r) in &p.items {
            self.add_item(
                part.def,
                *x,
                *z,
                *r,
                part.setting,
                m.role.clone(),
                tag,
                false,
            );
        }
        for &(x, z) in &p.keep {
            if self.grid.get(x, z) == Cell::Free {
                self.grid.set(x, z, Cell::Keep);
            }
            if !self.bp.keepouts.contains(&(x, z)) && self.grid.inb(x, z) {
                self.bp.keepouts.push((x, z));
            }
        }
        p.outputs
            .clone()
            .into_iter()
            .map(|(c, d)| self.reserve(c, d))
            .collect()
    }

    fn free_area_from(&self, start: (i32, i32), limit: usize) -> usize {
        let mut seen = vec![false; self.grid.cells.len()];
        let mut q = std::collections::VecDeque::new();
        if !self.grid.inb(start.0, start.1) {
            return 0;
        }
        q.push_back(start);
        seen[self.grid.idx(start.0, start.1)] = true;
        let mut n = 0;
        while let Some((x, z)) = q.pop_front() {
            n += 1;
            if n >= limit {
                return n;
            }
            for d in 0..4 {
                let (nx, nz) = (x + DIR_X[d], z + DIR_Z[d]);
                if !self.grid.inb(nx, nz) {
                    continue;
                }
                let i = self.grid.idx(nx, nz);
                if seen[i] || self.grid.cells[i] != Cell::Free {
                    continue;
                }
                seen[i] = true;
                q.push_back((nx, nz));
            }
        }
        n
    }

    /// Place module `m` downstream of `src` (if any) and route `src` into it.
    /// `need_after` is the free area that must stay reachable from the module's first output.
    fn place_after(
        &mut self,
        m: &Module,
        src: &[OutPort],
        tag: Tag,
        need_after: usize,
    ) -> Result<Vec<OutPort>, String> {
        let s: Vec<(OutPort, usize)> = src.iter().map(|&o| (o, 0)).collect();
        self.place_module(m, &s, tag, need_after, None).map(|r| r.0)
    }

    /// Place module `m`, routing each source into input set 0 or 1 of the module.
    /// Candidates are ordered by distance to `anchor` (default: the first source).
    fn place_module(
        &mut self,
        m: &Module,
        src: &[(OutPort, usize)],
        tag: Tag,
        need_after: usize,
        anchor: Option<(i32, i32)>,
    ) -> Result<(Vec<OutPort>, Placed), String> {
        let anchor = anchor
            .or_else(|| src.first().map(|s| s.0.cell))
            .unwrap_or((self.deck.w / 2, self.deck.h / 2));
        let mut cands: Vec<(i64, i32, i32, i32)> = Vec::new();
        for r in 0..4 {
            let (bw, bh) = if r & 1 == 1 { (m.h, m.w) } else { (m.w, m.h) };
            for oz in -1..=self.deck.h - bh + 1 {
                for ox in -1..=self.deck.w - bw + 1 {
                    // cheap pre-check on the distance of the module's entry (or its body)
                    let p = instantiate(m, ox, oz, r);
                    let ic = match src.first() {
                        Some((_, 1)) => p.input2.cells.first().map(|c| c.0),
                        _ => p.input.cells.first().map(|c| c.0),
                    }
                    .or_else(|| p.cells.first().copied())
                    .unwrap_or((ox, oz));
                    let d = ((ic.0 - anchor.0).abs() + (ic.1 - anchor.1).abs()) as i64;
                    cands.push((d, ox, oz, r));
                }
            }
        }
        cands.sort();
        let mut tried = 0;
        let mut best: Option<(i64, i32, i32, i32, Vec<Vec<(i32, i32, i32)>>)> = None;
        for &(d, ox, oz, r) in &cands {
            if let Some(b) = &best {
                if d > b.0 + 2 {
                    break;
                }
            }
            let p = instantiate(m, ox, oz, r);
            if !self.fits(&p, None) {
                continue;
            }
            tried += 1;
            if tried > 160 {
                break;
            }
            // tentatively occupy, then route every source
            let snapshot = self.grid.clone();
            for &(x, z) in &p.cells {
                self.grid.set(x, z, Cell::Used(u32::MAX));
            }
            for &(x, z) in &p.keep {
                if self.grid.get(x, z) == Cell::Free {
                    self.grid.set(x, z, Cell::Keep);
                }
            }
            let mut outs_ok = true;
            for &((x, z), _) in &p.outputs {
                if self.grid.get(x, z) != Cell::Free {
                    outs_ok = false;
                } else {
                    self.grid.set(x, z, Cell::Reserved(u32::MAX - 1));
                }
            }
            let mut routes = Vec::new();
            let mut total = 0i64;
            let mut ok = outs_ok;
            if ok {
                for (s, slot) in src {
                    let dst = if *slot == 1 { &p.input2 } else { &p.input };
                    match self.route(s, dst, &[]) {
                        Some(path) => {
                            total += path.len() as i64;
                            for &(x, z, _) in &path {
                                self.grid.set(x, z, Cell::Used(u32::MAX));
                            }
                            routes.push(path);
                        }
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
            }
            if ok && !p.approach.is_empty() {
                let good = p
                    .approach
                    .iter()
                    .filter(|&&c| {
                        self.grid.get(c.0, c.1) == Cell::Free
                            && self.free_area_from(c, APPROACH_AREA) >= APPROACH_AREA
                    })
                    .count();
                let need = if m.approach_min == 0 {
                    p.approach.len()
                } else {
                    m.approach_min
                };
                if good < need {
                    ok = false;
                }
            }
            if ok && need_after > 0 {
                if let Some(&((x, z), _)) = p.outputs.first() {
                    self.grid.set(x, z, Cell::Free);
                    if self.free_area_from((x, z), need_after) < need_after {
                        ok = false;
                    }
                }
            }
            self.grid = snapshot;
            if ok && best.as_ref().map(|b| total < b.0).unwrap_or(true) {
                best = Some((total, ox, oz, r, routes));
                if total == 0 {
                    break;
                }
            }
        }
        let (_, ox, oz, r, routes) = best.ok_or_else(|| format!("no room for {}", m.role))?;
        let p = instantiate(m, ox, oz, r);
        for ((s, _), path) in src.iter().zip(routes.iter()) {
            self.release(s);
            self.lay_route(path, tag);
        }
        let outs = self.commit(m, &p, tag);
        Ok((outs, p))
    }

    fn lay_route(&mut self, path: &[(i32, i32, i32)], tag: Tag) {
        for &(x, z, r) in path {
            self.add_item("belt", x, z, r, 0, "belt".into(), tag, false);
        }
    }

    /// A* belt route from `src` into `dst` (or into any of `extra` belt cells by side-joining).
    /// Returns belt cells with rotations (empty when `src` abuts `dst` directly).
    fn route(
        &self,
        src: &OutPort,
        dst: &InPort,
        extra: &[((i32, i32), u8)],
    ) -> Option<Vec<(i32, i32, i32)>> {
        let goal = |c: (i32, i32), d: i32| {
            dst.accepts(c, d) || extra.iter().any(|&(p, m)| p == c && m & (1 << d) != 0)
        };
        if goal(src.cell, src.dir) {
            return Some(vec![]);
        }
        let start_ok = match self.grid.get(src.cell.0, src.cell.1) {
            Cell::Free => true,
            Cell::Reserved(id) => id == src.id,
            _ => false,
        };
        if !start_ok {
            return None;
        }
        // heuristic target: nearest goal cell
        let targets: Vec<(i32, i32)> = dst
            .cells
            .iter()
            .map(|c| c.0)
            .chain(extra.iter().map(|c| c.0))
            .collect();
        let hfn = |x: i32, z: i32| -> i64 {
            targets
                .iter()
                .map(|t| ((t.0 - x).abs() + (t.1 - z).abs()) as i64)
                .min()
                .unwrap_or(0)
                * 10
        };
        let n = (self.grid.w * self.grid.h) as usize;
        // state = cell * 4 + entering dir
        let mut g = vec![i64::MAX; n * 4];
        let mut prev = vec![u32::MAX; n * 4];
        let mut heap = BinaryHeap::new();
        let s = (self.grid.idx(src.cell.0, src.cell.1) * 4 + src.dir as usize) as u32;
        g[s as usize] = 0;
        heap.push(Reverse((hfn(src.cell.0, src.cell.1), s)));
        let mut end: Option<(u32, i32)> = None;
        while let Some(Reverse((_, st))) = heap.pop() {
            let ci = (st / 4) as usize;
            let din = (st % 4) as i32;
            let (x, z) = ((ci as i32) % self.grid.w, (ci as i32) / self.grid.w);
            let gc = g[st as usize];
            for r in [din, right(din), left(din)] {
                let (nx, nz) = (x + DIR_X[r as usize], z + DIR_Z[r as usize]);
                if goal((nx, nz), r) {
                    end = Some((st, r));
                    break;
                }
                if self.grid.get(nx, nz) != Cell::Free {
                    continue;
                }
                let cost = gc + 10 + if r != din { 3 } else { 0 };
                let ns = (self.grid.idx(nx, nz) * 4 + r as usize) as u32;
                if cost < g[ns as usize] {
                    g[ns as usize] = cost;
                    prev[ns as usize] = st;
                    heap.push(Reverse((cost + hfn(nx, nz), ns)));
                }
            }
            if end.is_some() {
                break;
            }
        }
        let (mut st, last_rot) = end?;
        // reconstruct: each state is a belt cell; its rotation is the direction to the next cell
        let mut cells = vec![];
        let mut rot = last_rot;
        loop {
            let ci = (st / 4) as usize;
            let (x, z) = ((ci as i32) % self.grid.w, (ci as i32) / self.grid.w);
            cells.push((x, z, rot));
            rot = (st % 4) as i32;
            let p = prev[st as usize];
            if p == u32::MAX {
                break;
            }
            st = p;
        }
        cells.reverse();
        Some(cells)
    }

    /// Route `src` into an existing trunk (any belt in `trunk` by side-joining) or `dst`.
    fn join(
        &mut self,
        src: &OutPort,
        dst: &InPort,
        trunk: &[usize],
        tag: Tag,
    ) -> Result<Vec<usize>, String> {
        let mut extra = Vec::new();
        for &b in trunk {
            let it = &self.bp.items[b];
            if it.kind == Kind::Belt {
                // a belt accepts from every direction except head-on
                extra.push(((it.x, it.z), ALL_DIRS & !(1 << opposite(it.rot))));
            }
        }
        let path = self
            .route(src, dst, &extra)
            .ok_or_else(|| "could not join trunk".to_string())?;
        self.release(src);
        let start = self.bp.items.len();
        self.lay_route(&path, tag);
        Ok((start..self.bp.items.len()).collect())
    }

    // -------------------------------------------------------------------- lines

    fn line_area(&self, l: &LinePlan) -> usize {
        let mut a = 8;
        if let (Sink::Assembly(_), Some(s)) = (l.sink, &self.asm) {
            if !s.placed {
                a += 20 * s.plan.count;
            }
        }
        for s in &l.stages {
            a += if s.count <= 1 {
                4
            } else {
                5 * (2 * s.count + 1)
            } + 6;
        }
        a
    }

    /// Build one line starting at `src`: stage banks then a seller (or an existing seller).
    fn build_line(
        &mut self,
        src: OutPort,
        l: &LinePlan,
        g: usize,
        li: usize,
    ) -> Result<(), String> {
        let mut cur = vec![src];
        for (si, st) in l.stages.iter().enumerate() {
            let m = bank_module(self.data, st);
            let rest = LinePlan {
                stages: l.stages[si + 1..].to_vec(),
                ..l.clone()
            };
            let need = self.line_area(&rest);
            let outs = self.place_after(
                &m,
                &cur,
                Tag {
                    group: g,
                    line: li,
                    stage: si,
                },
                need,
            )?;
            cur = vec![self.mid_tap(outs[0], g, li, si)?];
        }
        self.finish_line(cur[0], g, li)
    }

    /// Splitter behind stage `stage` whose side output feeds the tool forge, if planned there.
    /// Without room for it the line simply goes on without the tap.
    fn mid_tap(
        &mut self,
        src: OutPort,
        g: usize,
        li: usize,
        stage: usize,
    ) -> Result<OutPort, String> {
        if !self.mids.get(&(g, li)).is_some_and(|m| m.contains(&stage)) {
            return Ok(src);
        }
        let tag = Tag {
            group: g,
            line: li,
            stage: NONE,
        };
        match self.place_after(&tap_module(), &[src], tag, 60) {
            Ok(outs) => {
                self.feed_forge(outs[1], tag)?;
                Ok(outs[0])
            }
            Err(_) => {
                self.missed_taps += 1;
                Ok(src)
            }
        }
    }

    /// End of a line: seller, assembly bank input, or a forge tap in front of the seller.
    fn finish_line(&mut self, src: OutPort, g: usize, li: usize) -> Result<(), String> {
        let tag = Tag {
            group: g,
            line: li,
            stage: NONE,
        };
        let (sink, tap) = self
            .sinks
            .get(&(g, li))
            .copied()
            .unwrap_or((Sink::Seller, false));
        match sink {
            Sink::Assembly(slot) if tap => {
                let outs = self.place_after(&tap_module(), &[src], tag, 60)?;
                self.feed_forge(outs[1], tag)?;
                self.feed_assembly(outs[0], slot)
            }
            Sink::Assembly(slot) => self.feed_assembly(src, slot),
            Sink::Seller if tap => self.tap_then_sell(src, tag),
            Sink::Seller => self.finish_to_seller(src, tag),
        }
    }

    /// Splitter in front of the seller; its side output feeds the tool forge.
    fn tap_then_sell(&mut self, src: OutPort, tag: Tag) -> Result<(), String> {
        let m = tap_module();
        let outs = self.place_after(&m, &[src], tag, 12)?;
        self.feed_forge(outs[1], tag)?;
        self.finish_to_seller(outs[0], tag)
    }

    fn forge_taps(&self) -> usize {
        self.sinks.values().filter(|s| s.1).count()
            + self.mids.values().map(|m| m.len()).sum::<usize>()
            + self
                .asm
                .as_ref()
                .map(|a| a.plan.forge_tap as usize)
                .unwrap_or(0)
    }

    /// Feed the tool forge: the first tap places it, later taps route to a free port.
    fn feed_forge(&mut self, src: OutPort, tag: Tag) -> Result<(), String> {
        if let Some(fs) = self.forge.clone() {
            self.unhold(&fs.hold);
            let res = match self.route(&src, &fs.ports, &[]) {
                Some(path) => {
                    self.release(&src);
                    self.lay_route(&path, tag);
                    Ok(())
                }
                None => {
                    // the forge's free ports are walled in: this tap keeps selling everything
                    self.bp.keepouts.push(src.cell);
                    self.missed_taps += 1;
                    Ok(())
                }
            };
            let hold = self.hold_cells(&fs.hold);
            if let Some(f) = self.forge.as_mut() {
                f.hold = hold;
            }
            return res;
        }
        let mut m = forge_module();
        let taps = self.forge_taps();
        if taps > 1 {
            m.approach = vec![(-1, 1), (3, 1), (1, -1)];
            m.approach_min = (taps - 1).min(2);
        }
        let placed = match self.place_module(&m, &[(src, 0)], tag, 0, None) {
            Ok((_, p)) => p,
            Err(_) => {
                self.bp.keepouts.push(src.cell);
                self.missed_taps += 1;
                return Ok(());
            }
        };
        let mut hold = Vec::new();
        if taps > 1 {
            // a corridor straight out of every free port
            let mut cells = Vec::new();
            for (c, ip) in placed.approach.iter().zip(placed.input.cells.iter()) {
                let (dx, dz) = (c.0 - ip.0 .0, c.1 - ip.0 .1);
                for k in 0..FORGE_CORRIDOR {
                    cells.push((c.0 + k * dx, c.1 + k * dz));
                }
            }
            hold = self.hold_cells(&cells);
        }
        self.forge = Some(ForgeState {
            ports: placed.input,
            hold,
        });
        Ok(())
    }

    fn hold_cells(&mut self, cells: &[(i32, i32)]) -> Vec<(i32, i32)> {
        let mut held = Vec::new();
        for &(x, z) in cells {
            if self.grid.get(x, z) == Cell::Free {
                self.grid.set(x, z, Cell::Keep);
                held.push((x, z));
            }
        }
        held
    }

    fn unhold(&mut self, cells: &[(i32, i32)]) {
        for &(x, z) in cells {
            if self.grid.get(x, z) == Cell::Keep && !self.bp.keepouts.contains(&(x, z)) {
                self.grid.set(x, z, Cell::Free);
            }
        }
    }

    /// Route a feed into the assembly bank, placing the bank with the first feed.
    fn feed_assembly(&mut self, src: OutPort, slot: usize) -> Result<(), String> {
        let st = self
            .asm
            .clone()
            .ok_or_else(|| "no assembly bank planned".to_string())?;
        let tag = Tag {
            group: NONE,
            line: NONE,
            stage: NONE,
        };
        if st.placed {
            let (ps, ip) = st
                .pending
                .ok_or_else(|| "assembly bank fed twice".to_string())?;
            if ps != slot {
                return Err("assembly bank fed twice on one side".into());
            }
            if let Some(h) = st.hold {
                self.unhold(&[h]);
            }
            let path = self
                .route(&src, &ip, &[])
                .ok_or_else(|| "cannot reach the assembly bank".to_string())?;
            self.release(&src);
            self.lay_route(&path, tag);
            if let Some(a) = self.asm.as_mut() {
                a.pending = None;
            }
            return Ok(());
        }
        let mut m = assembly_module(&st.plan);
        let other = 1 - slot.min(1);
        // the later feed enters the other row from -x
        m.approach = vec![if other == 0 { (-1, 2) } else { (-1, 6) }];
        let (outs, placed) = self.place_module(&m, &[(src, slot.min(1))], tag, 30, None)?;
        let ip = if other == 0 {
            placed.input.clone()
        } else {
            placed.input2.clone()
        };
        // keep the cell in front of the waiting input free until its feed arrives
        let hold = self.hold_cells(&placed.approach).first().copied();
        if let Some(a) = self.asm.as_mut() {
            a.placed = true;
            a.pending = Some((other, ip));
            a.hold = hold;
        }
        (|| {
            if st.plan.forge_tap {
                self.tap_then_sell(outs[0], tag)?;
            } else {
                self.finish_to_seller(outs[0], tag)?;
            }
            self.finish_to_seller(outs[1], tag)?;
            self.finish_to_seller(outs[2], tag)
        })()
    }

    fn finish_to_seller(&mut self, src: OutPort, tag: Tag) -> Result<(), String> {
        // existing sellers first if the route is short
        let mut all = InPort::default();
        for s in &self.sellers {
            all.cells.extend(s.cells.iter().cloned());
        }
        if !all.cells.is_empty() {
            if let Some(path) = self.route(&src, &all, &[]) {
                let seller_cost = self.data.building("seller").unwrap().cost;
                let belt_cost = self.data.building("belt").unwrap().cost;
                if (path.len() as f64) * belt_cost < seller_cost * 0.6 {
                    self.release(&src);
                    self.lay_route(&path, tag);
                    return Ok(());
                }
            }
        }
        let m = seller_module();
        let before = self.bp.items.len();
        self.place_after(&m, &[src], tag, 0)?;
        // remember the new seller's input cells
        let seller = self.bp.items[before..]
            .iter()
            .find(|i| i.def == "seller")
            .cloned()
            .unwrap();
        let mut ip = InPort::default();
        for dz in 0..2 {
            for dx in 0..2 {
                ip.cells.push(((seller.x + dx, seller.z + dz), ALL_DIRS));
            }
        }
        self.sellers.push(ip);
        Ok(())
    }

    /// Build a whole group: cranes -> (sorter) -> lines.
    pub fn build_group(
        &mut self,
        plan: &Plan,
        gi: usize,
        crane_pos: &[(i32, i32, i32)],
    ) -> Result<(), String> {
        let gp: &GroupPlan = &plan.groups[gi];
        let mut outs = Vec::new();
        for &ci in &gp.cranes {
            let (x, z, r) = crane_pos[ci];
            let c = &plan.cranes[ci];
            outs.push(self.place_crane(x, z, r, c.setting(), gi, c.fixed.is_some())?);
        }
        if let Source::Refinery { count, setting } = gp.source {
            let need: usize = gp.lines.iter().map(|l| self.line_area(l)).sum();
            let mut anchor = None;
            for k in 0..count.max(1) {
                let m = refinery_module(setting);
                let tag = Tag {
                    group: gi,
                    line: NONE,
                    stage: NONE,
                };
                let (o, _) = self.place_module(
                    &m,
                    &[],
                    tag,
                    if k == 0 { need.min(300) } else { 0 },
                    anchor,
                )?;
                anchor = Some(o[0].cell);
                outs.push(o[0]);
            }
        }
        if outs.is_empty() {
            return Ok(());
        }
        let tag = Tag {
            group: gi,
            line: NONE,
            stage: NONE,
        };
        // Decide where each category goes. Categories sold raw share one sorter way.
        let processed: Vec<&LinePlan> = gp.lines.iter().filter(|l| !l.stages.is_empty()).collect();
        let any_raw = gp.lines.iter().any(|l| l.stages.is_empty());
        let ways_needed = processed.len() + any_raw as usize;
        if gp.filter.is_some() || ways_needed <= 1 {
            // no sorter: trunk goes straight into the single line (or seller)
            let (first, rest) = outs.split_first().unwrap();
            let line = gp.lines.first().cloned();
            match line {
                Some(l) if !l.stages.is_empty() => {
                    // place first stage next to the first crane; join the others into its route
                    let m = bank_module(self.data, &l.stages[0]);
                    let need = self.line_area(&LinePlan {
                        stages: l.stages[1..].to_vec(),
                        ..l.clone()
                    });
                    let before = self.bp.items.len();
                    let o = self.place_after(
                        &m,
                        &[*first],
                        Tag {
                            group: gi,
                            line: 0,
                            stage: 0,
                        },
                        need,
                    )?;
                    let trunk: Vec<usize> = (before..self.bp.items.len())
                        .filter(|&i| self.bp.items[i].role == "belt")
                        .collect();
                    let entry = self.module_input_of(before);
                    let mut tk = trunk;
                    for s in rest {
                        let added = self.join(s, &entry, &tk, tag)?;
                        tk.extend(added);
                    }
                    let mut tail = LinePlan {
                        stages: l.stages[1..].to_vec(),
                        ..l.clone()
                    };
                    // continue the line from the first stage's output
                    let src = self.mid_tap(o[0], gi, 0, 0)?;
                    if tail.stages.is_empty() {
                        return self.finish_line(src, gi, 0);
                    }
                    tail.cat = l.cat;
                    return self.build_line_from(src, &tail, gi, 0, 1);
                }
                _ => {
                    let m = seller_module();
                    let before = self.bp.items.len();
                    self.place_after(&m, &[*first], tag, 0)?;
                    let entry = self.module_input_of(before);
                    let mut tk: Vec<usize> = (before..self.bp.items.len())
                        .filter(|&i| self.bp.items[i].role == "belt")
                        .collect();
                    for s in rest {
                        let added = self.join(s, &entry, &tk, tag)?;
                        tk.extend(added);
                    }
                    return Ok(());
                }
            }
        }
        // sorter: way 0 ahead, 1 right, 2 left. Try assignments until one routes.
        let mut cats_per_line: Vec<Vec<usize>> = processed.iter().map(|l| vec![l.cat]).collect();
        if any_raw {
            cats_per_line.push(
                gp.lines
                    .iter()
                    .filter(|l| l.stages.is_empty())
                    .map(|l| l.cat)
                    .collect(),
            );
        }
        let perms: Vec<[usize; 3]> = vec![
            [0, 2, 1],
            [0, 1, 2],
            [1, 0, 2],
            [2, 0, 1],
            [1, 2, 0],
            [2, 1, 0],
        ];
        let mut last_err = String::new();
        for perm in perms {
            let snapshot = (
                self.grid.clone(),
                self.bp.clone(),
                self.next_port,
                self.sellers.clone(),
                self.asm.clone(),
                self.forge.clone(),
                self.missed_taps,
            );
            match self.try_sorted_group(gp, gi, &outs, &cats_per_line, perm, tag) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last_err = e;
                    self.grid = snapshot.0;
                    self.bp = snapshot.1;
                    self.next_port = snapshot.2;
                    self.sellers = snapshot.3;
                    self.asm = snapshot.4;
                    self.forge = snapshot.5;
                    self.missed_taps = snapshot.6;
                }
            }
        }
        Err(last_err)
    }

    fn module_input_of(&self, first_item: usize) -> InPort {
        // the first committed item after routes is the module's first part; rebuild its input
        let mut ip = InPort::default();
        for it in &self.bp.items[first_item..] {
            if it.role == "belt" {
                continue;
            }
            match it.kind {
                Kind::Belt => ip
                    .cells
                    .push(((it.x, it.z), ALL_DIRS & !(1 << opposite(it.rot)))),
                Kind::Sorter | Kind::Splitter => ip.cells.push(((it.x, it.z), 1 << it.rot)),
                Kind::Seller => {
                    for dz in 0..2 {
                        for dx in 0..2 {
                            ip.cells.push(((it.x + dx, it.z + dz), ALL_DIRS));
                        }
                    }
                }
                Kind::Machine | Kind::Vault => {
                    let d = self.data.building(&it.def).unwrap();
                    let (ox, oz) = turn(d.size_x, d.size_z, 0, 0, it.rot);
                    ip.cells.push(((it.x + ox, it.z + oz), 1 << it.rot));
                }
                _ => {}
            }
            break;
        }
        ip
    }

    fn build_line_from(
        &mut self,
        src: OutPort,
        l: &LinePlan,
        g: usize,
        li: usize,
        stage_offset: usize,
    ) -> Result<(), String> {
        let mut cur = vec![src];
        for (si, st) in l.stages.iter().enumerate() {
            let m = bank_module(self.data, st);
            let rest = LinePlan {
                stages: l.stages[si + 1..].to_vec(),
                ..l.clone()
            };
            let need = self.line_area(&rest);
            cur = self.place_after(
                &m,
                &cur,
                Tag {
                    group: g,
                    line: li,
                    stage: si + stage_offset,
                },
                need,
            )?;
            cur = vec![self.mid_tap(cur[0], g, li, si + stage_offset)?];
        }
        self.finish_line(cur[0], g, li)
    }

    fn try_sorted_group(
        &mut self,
        gp: &GroupPlan,
        gi: usize,
        outs: &[OutPort],
        cats_per_line: &[Vec<usize>],
        perm: [usize; 3],
        tag: Tag,
    ) -> Result<(), String> {
        // way index per line
        let mut setting = crate::data::GameData::sorter_marker();
        for (li, cats) in cats_per_line.iter().enumerate() {
            let way = perm[li] as i32;
            for &c in cats {
                setting |= way << (2 * c);
            }
        }
        let m = sorter_module(setting);
        let need: usize = gp.lines.iter().map(|l| self.line_area(l)).sum();
        let before = self.bp.items.len();
        let (first, rest) = outs.split_first().unwrap();
        // the trunk needs at least one belt when other cranes must join it
        let sorter_outs = self.place_after(&m, &[*first], tag, need.min(400))?;
        let entry = self.module_input_of(before);
        let mut tk: Vec<usize> = (before..self.bp.items.len())
            .filter(|&i| self.bp.items[i].role == "belt")
            .collect();
        for s in rest {
            let added = self.join(s, &entry, &tk, tag)?;
            tk.extend(added);
        }
        // sorter outputs: [ahead, right, left] -> ways 0, 1, 2
        let mut used = [false; 3];
        let mut order: Vec<usize> = (0..cats_per_line.len()).collect();
        match self.line_order {
            1 => order.reverse(),
            2 => order.rotate_left(1),
            3 => order.rotate_right(1),
            4 if order.len() > 2 => order.swap(0, 1),
            5 if order.len() > 2 => order.swap(1, 2),
            _ => {}
        }
        for li in order {
            let cats = &cats_per_line[li];
            let way = perm[li];
            used[way] = true;
            let src = sorter_outs[way];
            let line_idx = gp.lines.iter().position(|l| l.cat == cats[0]).unwrap();
            let l = &gp.lines[line_idx];
            if l.stages.is_empty() {
                self.finish_line(src, gi, line_idx)?;
            } else {
                self.build_line(src, l, gi, line_idx)?;
            }
        }
        // unused sorter outputs become keep-outs
        for w in 0..3 {
            if !used[w] {
                let o = sorter_outs[w];
                self.release(&o);
                if self.grid.get(o.cell.0, o.cell.1) == Cell::Free {
                    self.grid.set(o.cell.0, o.cell.1, Cell::Keep);
                    self.bp.keepouts.push(o.cell);
                }
            }
        }
        Ok(())
    }
}

fn centroid(c: &[(i32, i32, i32)]) -> (f64, f64) {
    let n = c.len().max(1) as f64;
    (
        c.iter().map(|s| s.0 as f64).sum::<f64>() / n,
        c.iter().map(|s| s.1 as f64).sum::<f64>() / n,
    )
}

fn overlap_rect(a: (i32, i32, i32), b: (i32, i32, i32), data: &GameData) -> bool {
    let (sx, sz) = size_of(data, "crane");
    let fa = if a.2 & 1 == 1 { (sz, sx) } else { (sx, sz) };
    let fb = if b.2 & 1 == 1 { (sz, sx) } else { (sx, sz) };
    a.0 < b.0 + fb.0 && b.0 < a.0 + fa.0 && a.1 < b.1 + fb.1 && b.1 < a.1 + fa.1
}

impl GameData {
    /// Sorter "configured" marker bit (`SorterWays`, 0x100).
    pub fn sorter_marker() -> i32 {
        0x100
    }
}

/// Lay out a full plan. Tries several crane arrangements, group orders and line orders on all
/// processor cores. The first one that connects every forge tap wins, else the one that connects
/// the most; the result does not depend on how fast the threads run. Belts differ between
/// attempts, so an attempt that costs more than `limit` (coins, price percent) does not count.
pub fn layout(
    data: &GameData,
    deck: &Deck,
    plan: &Plan,
    attempts: usize,
    limit: Option<(f64, i32)>,
) -> Result<Blueprint, String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let n = attempts.max(1);
    let threads = std::thread::available_parallelism()
        .map_or(1, |t| t.get())
        .min(n);
    let next = AtomicUsize::new(0);
    // attempts after a complete one cannot win any more
    let done = AtomicUsize::new(usize::MAX);
    let mut results: Vec<(usize, Result<(usize, Blueprint), String>)> = std::thread::scope(|sc| {
        let run = || {
            let mut out = Vec::new();
            loop {
                let a = next.fetch_add(1, Ordering::Relaxed);
                if a >= n || a > done.load(Ordering::Relaxed) {
                    return out;
                }
                let r = attempt(data, deck, plan, a).and_then(|(missed, bp)| match limit {
                    Some((most, pct)) if bp.cost(data, pct, true) > most + 1e-6 => {
                        Err("over budget after layout".into())
                    }
                    _ => Ok((missed, bp)),
                });
                if matches!(r, Ok((0, _))) {
                    done.fetch_min(a, Ordering::Relaxed);
                }
                out.push((a, r));
            }
        };
        let hs: Vec<_> = (0..threads).map(|_| sc.spawn(run)).collect();
        hs.into_iter()
            .flat_map(|h| h.join().expect("layout thread"))
            .collect()
    });
    results.sort_by_key(|r| r.0);
    let mut last = String::from("no attempt");
    let mut best: Option<(usize, Blueprint)> = None;
    for (_, r) in results {
        match r {
            Ok((missed, bp)) if best.as_ref().is_none_or(|b| missed < b.0) => {
                best = Some((missed, bp))
            }
            Ok(_) => {}
            Err(e) => last = e,
        }
    }
    best.map(|b| b.1).ok_or(last)
}

/// One layout attempt; returns the number of planned forge taps it could not connect.
fn attempt(
    data: &GameData,
    deck: &Deck,
    plan: &Plan,
    a: usize,
) -> Result<(usize, Blueprint), String> {
    let fixed: Vec<(i32, i32, i32)> = plan.cranes.iter().filter_map(|c| c.fixed).collect();
    let mut b = Builder::new(data, deck);
    b.set_plan(plan);
    // the first 12 attempts vary one thing at a time, later ones mix all variations
    b.line_order = if a < 12 { (a / 2) % 2 } else { a % 6 };
    b.crane_side = [0.5, 0.2, 0.8][if a < 12 { (a / 4) % 3 } else { (a / 6) % 3 }];
    let mut pos = b
        .choose_cranes(&fixed, plan.cranes.len(), a as u64 * 7)
        .ok_or("not enough legal crane positions in the open deck zones")?;
    // neighbouring cranes share a trunk
    if a >= 12 && (a / 18) % 2 != 1 && fixed.is_empty() {
        pos.sort();
    }
    b.hold_cranes(&pos);
    // Build groups in order of decreasing size (largest lines get the best space).
    let mut order: Vec<usize> = (0..plan.groups.len()).collect();
    order.sort_by_key(|&g| {
        Reverse(
            plan.groups[g]
                .lines
                .iter()
                .map(|l| l.stages.iter().map(|s| s.count).sum::<usize>())
                .sum::<usize>(),
        )
    });
    if (if a < 12 { a } else { a / 3 }) % 2 == 1 {
        order.reverse();
    }
    // groups feeding the assembly bank go first and together, so both feeds find it
    if let Some(asm) = &plan.assembly {
        let feeds = [asm.metal.0, asm.plastic.0];
        order.sort_by_key(|g| !feeds.contains(g));
    }
    // then the groups that feed the tool forge, so its free ports stay reachable
    let taps = |g: usize| {
        plan.groups[g]
            .lines
            .iter()
            .any(|l| l.forge_tap || !l.mid_taps.is_empty())
            || plan
                .assembly
                .as_ref()
                .is_some_and(|a| a.forge_tap && (a.metal.0 == g || a.plastic.0 == g))
    };
    let asm_g: Vec<usize> = plan
        .assembly
        .as_ref()
        .map(|a| vec![a.metal.0, a.plastic.0])
        .unwrap_or_default();
    order.sort_by_key(|&g| (!asm_g.contains(&g), !taps(g)));
    // refineries need no deck edge: they take what is left
    order.sort_by_key(|&g| plan.groups[g].source != super::plan::Source::Cranes);
    for g in order {
        b.build_group(plan, g, &pos)?;
    }
    b.hubs_connected()?;
    let mut bp = b.bp;
    for it in bp.items.iter_mut().filter(|i| i.kind == Kind::Machine) {
        it.first_setting = plan
            .groups
            .get(it.group)
            .and_then(|g| g.lines.get(it.line))
            .and_then(|l| l.stages.get(it.stage))
            .filter(|s| s.def == it.def)
            .and_then(|s| s.first_setting);
    }
    Ok((b.missed_taps, bp))
}

/// Category display name (spoiler-free: these three are always visible once the factory is).
pub fn cat_name(c: usize) -> &'static str {
    match c {
        CAT_METAL => "Metal",
        CAT_PLASTIC => "Plastic",
        CAT_REST => "Rest",
        _ => "?",
    }
}
