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
use super::plan::{GroupPlan, LinePlan, Plan, StagePlan, CAT_METAL, CAT_PLASTIC, CAT_REST};
use crate::data::{GameData, Kind};
use crate::sim::{left, opposite, right, DIR_X, DIR_Z};
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// One building of a blueprint.
#[derive(Debug, Clone, Serialize)]
pub struct BpItem {
    pub def: String,
    pub kind: Kind,
    pub x: i32,
    pub z: i32,
    pub rot: i32,
    pub setting: i32,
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
        outputs: vec![],
        role: "seller".into(),
    }
}

/// A module instantiated at a world position.
struct Placed {
    items: Vec<(Part, i32, i32, i32)>, // part, world x, z, rot
    cells: Vec<(i32, i32)>,
    keep: Vec<(i32, i32)>,
    input: InPort,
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
    pub notes: Vec<String>,
    sellers: Vec<InPort>,
}

#[derive(Debug, Clone, Copy)]
struct Tag {
    group: usize,
    line: usize,
    stage: usize,
}

const NONE: usize = usize::MAX;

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
            notes: vec![],
            sellers: vec![],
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
            let centre_pull = ((mx - self.deck.w as f64 / 2.0).abs()
                + (mz - self.deck.h as f64 / 2.0).abs())
                * 0.1;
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
                if self.grid.get(cx, cz) != Cell::Free {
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
        if self.grid.get(oc.0, oc.1) != Cell::Free {
            return Err(format!("crane at ({x},{z}) has a blocked exit"));
        }
        Ok(self.reserve(oc, d))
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
        let anchor = src
            .first()
            .map(|s| s.cell)
            .unwrap_or((self.deck.w / 2, self.deck.h / 2));
        let mut cands: Vec<(i64, i32, i32, i32)> = Vec::new();
        for r in 0..4 {
            let (bw, bh) = if r & 1 == 1 { (m.h, m.w) } else { (m.w, m.h) };
            for oz in -1..=self.deck.h - bh + 1 {
                for ox in -1..=self.deck.w - bw + 1 {
                    // cheap pre-check on the module's input cell distance
                    let p = instantiate(m, ox, oz, r);
                    let (ic, _) = p.input.cells[0];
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
                for s in src {
                    match self.route(s, &p.input, &[]) {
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
        for (s, path) in src.iter().zip(routes.iter()) {
            self.release(s);
            self.lay_route(path, tag);
        }
        Ok(self.commit(m, &p, tag))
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
            cur = outs;
        }
        self.finish_to_seller(
            cur[0],
            Tag {
                group: g,
                line: li,
                stage: NONE,
            },
        )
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
                    let src = o[0];
                    if tail.stages.is_empty() {
                        return self.finish_to_seller(
                            src,
                            Tag {
                                group: gi,
                                line: 0,
                                stage: NONE,
                            },
                        );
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
            );
            match self.try_sorted_group(gp, gi, &outs, &cats_per_line, perm, tag) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last_err = e;
                    self.grid = snapshot.0;
                    self.bp = snapshot.1;
                    self.next_port = snapshot.2;
                    self.sellers = snapshot.3;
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
                Kind::Machine => {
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
        }
        self.finish_to_seller(
            cur[0],
            Tag {
                group: g,
                line: li,
                stage: NONE,
            },
        )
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
        for (li, cats) in cats_per_line.iter().enumerate() {
            let way = perm[li];
            used[way] = true;
            let src = sorter_outs[way];
            let line_idx = gp.lines.iter().position(|l| l.cat == cats[0]).unwrap();
            let l = &gp.lines[line_idx];
            if l.stages.is_empty() {
                self.finish_to_seller(
                    src,
                    Tag {
                        group: gi,
                        line: line_idx,
                        stage: NONE,
                    },
                )?;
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

/// Lay out a full plan. Tries several crane arrangements / seeds and returns the first success.
pub fn layout(
    data: &GameData,
    deck: &Deck,
    plan: &Plan,
    attempts: usize,
) -> Result<Blueprint, String> {
    let fixed: Vec<(i32, i32, i32)> = plan.cranes.iter().filter_map(|c| c.fixed).collect();
    let mut last = String::from("no attempt");
    for a in 0..attempts.max(1) {
        let mut b = Builder::new(data, deck);
        let pos = match b.choose_cranes(&fixed, plan.cranes.len(), a as u64 * 7) {
            Some(p) => p,
            None => return Err("not enough legal crane positions in the open deck zones".into()),
        };
        // fixed cranes keep their index order; others follow
        let mut ok = true;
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
        if a % 2 == 1 {
            order.reverse();
        }
        for g in order {
            if let Err(e) = b.build_group(plan, g, &pos) {
                last = e;
                ok = false;
                break;
            }
        }
        if ok {
            return Ok(b.bp);
        }
    }
    Err(last)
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
