//! Goals beyond coins: finds caught in vaults, the tool forge, refineries.
//!
//! * Finds: `YardCraneFeed.Take` hands hands-only and golden cells to the belt as Find cargo
//!   (Rest group); `FactorySim.StepVault` keeps them, sellers burn them. The expected share of
//!   finds per crane lift comes from the extracted spawn tables (`factory.finds`), averaged over
//!   the cells the crane can reach (`CraneLayers`).
//! * Tool forge: `ForgeSystem.Needed / GoodFor / Wants / Took` and `ForgeGoods.Of / Matches`.
//!   Only the stage the player is on is ever exposed (later stages stay hidden).

use crate::data::{stat, GameData, Kind, MachineType};
use crate::progression::{PlayerState, Progression};
use serde::Serialize;

pub const FORGE_GOODS: usize = 11;

/// Stats used here that have no constant in `data::stat`.
const STAT_REFINERY_FEED: usize = 128;
const STAT_PUMP_COUNT: usize = 97;
const STAT_PUMP_RATE: usize = 99;
const STAT_PUMP_LAUNCHER: usize = 101;
/// `OilPump.DrumMetres`
const DRUM_UNITS: f64 = 180.0;
const STAT_VAULT_STICKS: usize = 130;

/// `ForgeGoods.Of`: the forge good an item counts as (-1 = none).
pub fn forge_good_of(stage: i32, group: i32) -> i32 {
    const METAL: i32 = 0;
    const PLASTIC: i32 = 2;
    const MIXED: i32 = 5;
    match (stage, group) {
        (3, METAL) => 0,
        (2, PLASTIC) => 1,
        (3, PLASTIC) => 2,
        (4, PLASTIC) => 3,
        (4, MIXED) => 4,
        (5, _) => 5,
        _ => -1,
    }
}

/// `ForgeGoods.Matches(good, cargo, printVariant)`.
pub fn forge_matches(good: i32, stage: i32, group: i32, variant: i32, pv: i32) -> bool {
    match good {
        6 => stage == 5 && variant == 0,
        7 => stage == 5 && variant == 1,
        8 => stage == 5 && variant == 2,
        9 => stage == 4 && group == 5 && variant == 0,
        10 => stage == 4 && group == 5 && variant == 1,
        g => forge_good_of(stage, group) == g && (g != 3 || pv < 0 || variant == pv),
    }
}

/// `ForgeSystem` state as the factory sees it: `Needed(g)` of the current stage, `Delivered`,
/// the print variant and `Ready`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ForgeLine {
    pub needed: [i32; FORGE_GOODS],
    pub delivered: [i32; FORGE_GOODS],
    pub pv: i32,
    pub ready: bool,
}

impl ForgeLine {
    /// `ForgeSystem.GoodFor`: first matching good that still needs items, else the first
    /// matching good, else -1.
    pub fn good_for(&self, stage: i32, group: i32, variant: i32) -> i32 {
        let mut first = -1;
        for g in 0..FORGE_GOODS {
            if self.needed[g] <= 0 || !forge_matches(g as i32, stage, group, variant, self.pv) {
                continue;
            }
            if self.delivered[g] < self.needed[g] {
                return g as i32;
            }
            if first < 0 {
                first = g as i32;
            }
        }
        first
    }

    /// `ForgeSystem.Wants(cargo, waiting)`.
    pub fn wants(&self, stage: i32, group: i32, variant: i32, waiting: i32) -> bool {
        if self.ready {
            return false;
        }
        let g = self.good_for(stage, group, variant);
        g >= 0 && self.delivered[g as usize] + waiting < self.needed[g as usize]
    }

    /// What `ForgeSystem.Restore` does when the game loads a save. Counts of goods the stage no
    /// longer asks for move to the variants that replaced them, and a stage that already has
    /// everything is ready to build with exactly its needs. An update can lower the needs below
    /// what a save delivered, so the save's own `ready` flag is not enough.
    pub fn restore(&mut self) {
        for d in self.delivered.iter_mut() {
            *d = (*d).max(0);
        }
        if self.needed[4] <= 0 && self.delivered[4] > 0 {
            if let Some(g) = [9, 10].into_iter().find(|&g| self.needed[g] > 0) {
                self.delivered[g] = self.needed[g].min(self.delivered[4] + self.delivered[g]);
                self.delivered[4] = 0;
            }
        }
        if self.needed[5] <= 0 && self.delivered[5] > 0 && self.needed[8] > 0 {
            self.delivered[8] = self.needed[8].min(self.delivered[5] + self.delivered[8]);
            self.delivered[5] = 0;
        }
        if !self.ready && (0..FORGE_GOODS).all(|g| self.delivered[g] >= self.needed[g]) {
            self.delivered = self.needed;
            self.ready = true;
        }
    }

    /// `ForgeSystem.Took(cargo)`; returns the good counted.
    pub fn took(&mut self, stage: i32, group: i32, variant: i32) -> Option<usize> {
        if self.ready {
            return None;
        }
        let g = self.good_for(stage, group, variant);
        if g < 0 || self.delivered[g as usize] >= self.needed[g as usize] {
            return None;
        }
        self.delivered[g as usize] += 1;
        if (0..FORGE_GOODS).all(|i| self.delivered[i] >= self.needed[i]) {
            self.ready = true;
        }
        Some(g as usize)
    }

    pub fn remaining(&self, g: usize) -> i32 {
        (self.needed[g] - self.delivered[g]).max(0)
    }
}

/// One need of the current forge stage.
#[derive(Debug, Clone, Serialize)]
pub struct ForgeNeedState {
    pub good: i32,
    pub variant: i32,
    pub needed: i32,
    pub delivered: i32,
}

/// The tool forge's current stage (the only one shown).
#[derive(Debug, Clone, Serialize)]
pub struct ForgeTarget {
    pub stage: usize,
    pub name: String,
    pub description: String,
    pub needs: Vec<ForgeNeedState>,
    pub line: ForgeLine,
}

impl ForgeTarget {
    pub fn total_remaining(&self) -> i32 {
        (0..FORGE_GOODS).map(|g| self.line.remaining(g)).sum()
    }
}

/// Current tool forge stage, if the forge is unlocked and not finished.
pub fn forge_target(
    data: &GameData,
    prog: &Progression,
    st: &PlayerState,
    stats: &[f32],
) -> Option<ForgeTarget> {
    if !prog.usable_kind(st, stats, Kind::Forge) {
        return None;
    }
    let fr = &data.factory.forge;
    let stage = st
        .forge
        .as_ref()
        .map(|f| f.stage.max(0) as usize)
        .unwrap_or(0);
    let def = fr.stages.get(stage)?;
    let mut line = ForgeLine {
        pv: -1,
        ready: st.forge.as_ref().map(|f| f.ready).unwrap_or(false),
        ..Default::default()
    };
    for n in &def.needs {
        if (0..FORGE_GOODS as i32).contains(&n.good) {
            line.needed[n.good as usize] += n.count;
        }
    }
    // `PrintVariant`: variant of the first print need of the stage
    if let Some(n) = def.needs.iter().find(|n| n.good == 3) {
        line.pv = n.variant;
    }
    if let Some(f) = &st.forge {
        for (g, d) in f.delivered.iter().enumerate().take(FORGE_GOODS) {
            line.delivered[g] = *d;
        }
    }
    line.restore();
    let needs = def
        .needs
        .iter()
        .map(|n| ForgeNeedState {
            good: n.good,
            variant: n.variant,
            needed: n.count,
            delivered: line
                .delivered
                .get(n.good.max(0) as usize)
                .copied()
                .unwrap_or(0),
        })
        .collect();
    Some(ForgeTarget {
        stage,
        name: def.name.clone(),
        description: def.description.clone(),
        needs,
        line,
    })
}

/// Product key (stage, group, variant) that satisfies forge good `g`, if the player can make it.
/// Uses only unlocked machines and jobs, so nothing locked is ever named.
pub fn forge_good_product(
    data: &GameData,
    prog: &Progression,
    st: &PlayerState,
    stats: &[f32],
    g: i32,
    pv: i32,
) -> Option<(i32, i32, i32)> {
    let usable = prog.usable_buildings(st, stats);
    let has = |id: &str| usable.contains(id);
    match g {
        0 if has("mill") => Some((3, 0, 0)),
        1 if has("former") => Some((2, 2, 0)),
        2 if has("extruder") => Some((3, 2, 0)),
        3 if has("printer") => {
            let jobs = prog.usable_jobs(st, stats, MachineType::Printer);
            let v = if pv >= 0 {
                jobs.iter().find(|&&j| j as i32 == pv).map(|&j| j as i32)
            } else {
                jobs.first().map(|&j| j as i32)
            }?;
            Some((4, 2, v))
        }
        4 => {
            let jobs = prog.usable_jobs(st, stats, MachineType::Assembly);
            jobs.first().map(|&j| (4, 5, j as i32))
        }
        9 | 10 => {
            let want = (g - 9) as usize;
            let jobs = prog.usable_jobs(st, stats, MachineType::Assembly);
            if jobs.contains(&want) && data.factory.job_lists.assembly.len() > want {
                Some((4, 5, want as i32))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Expected finds per crane lift over the cells a crane can reach.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct FindModel {
    /// Finds delivered per lift (hands-only that cranes carry, plus golden cells).
    pub per_lift: f64,
    /// Data carriers (USB sticks) per lift; part of `per_lift`.
    pub sticks_per_lift: f64,
    pub golden_per_lift: f64,
    /// Lifts that end up set aside next to the crane.
    pub aside_per_lift: f64,
    /// Rest-category deliveries per lift (finds included).
    pub rest_per_lift: f64,
    /// Cell rows the crane reaches below the ground line.
    pub reach_cells: i32,
}

/// `LowestCell = GroundY - clamp(round(CraneLayers), 2, 98)`; cells `lowest..GroundY` are dug.
pub fn find_model(data: &GameData, stats: &[f32]) -> FindModel {
    let cf = &data.factory.crane_feed;
    let fl = &data.factory.finds.per_layer;
    if fl.is_empty() {
        return FindModel::default();
    }
    let depth =
        (stats[stat::CRANE_LAYERS].round() as i32).clamp(cf.depth_clamp[0], cf.depth_clamp[1]);
    let lowest = cf.ground_y - depth;
    let layer_of = |y: i32| -> i32 {
        for (i, f) in cf.layer_floor_cell_y.iter().enumerate().take(7) {
            if y >= *f {
                return i as i32 + 1;
            }
        }
        8
    };
    let mut m = FindModel {
        reach_cells: depth,
        ..Default::default()
    };
    let mut n = 0.0;
    for y in lowest..cf.ground_y {
        let l = layer_of(y);
        if let Some(r) = fl.iter().find(|r| r.layer == l) {
            m.per_lift += r.p_find;
            m.sticks_per_lift += r.p_stick;
            m.golden_per_lift += r.p_golden;
            m.aside_per_lift += r.p_aside;
            m.rest_per_lift += r.p_rest;
            n += 1.0;
        }
    }
    if n > 0.0 {
        m.per_lift /= n;
        m.sticks_per_lift /= n;
        m.golden_per_lift /= n;
        m.aside_per_lift /= n;
        m.rest_per_lift /= n;
    }
    m
}

/// `FactorySettings.VaultPlaces`: finds one vault keeps before it refuses more.
pub fn vault_places(stats: &[f32]) -> i32 {
    let v = stats[stat::VAULT_PLACES];
    if v > 0.0 {
        v.round() as i32
    } else {
        12
    }
}

/// Whether vaults pass data carriers on automatically (owned upgrade plus a placed station).
pub fn vault_sends_sticks(stats: &[f32], st: &PlayerState) -> bool {
    stats.get(STAT_VAULT_STICKS).copied().unwrap_or(0.0) >= 0.5 && st.stick_station
}

/// Full drums per hour the player can feed refineries with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct DrumSupply {
    pub per_hour: f64,
    /// They reach the refineries without the player.
    pub automatic: bool,
    /// Entered by the player instead of calculated from upgrades.
    pub given: bool,
}

/// Drum supply from the player's upgrades (`OilPump.Pump`: every pump fills `rate / DRUM_UNITS`
/// drums a second while it stands over oil), or `given` drums per hour.
pub fn drum_supply(stats: &[f32], given: Option<f64>) -> DrumSupply {
    let s = |i: usize| stats.get(i).copied().unwrap_or(0.0) as f64;
    let pumps = s(STAT_PUMP_COUNT).round().max(0.0);
    DrumSupply {
        per_hour: given.unwrap_or(pumps * s(STAT_PUMP_RATE) * 3600.0 / DRUM_UNITS),
        automatic: pumps > 0.0 && s(STAT_PUMP_LAUNCHER) >= 0.5 && s(STAT_REFINERY_FEED) >= 0.5,
        given: given.is_some(),
    }
}

/// Display name of a product key, or None when the product is not in the data.
pub fn product_name(data: &GameData, key: (i32, i32, i32)) -> Option<String> {
    let gname = match key.1 {
        0 => "Metal",
        2 => "Plastic",
        3 => "Rest",
        5 => "Mixed",
        _ => "",
    };
    data.products
        .iter()
        .find(|p| p.stage == key.0 && p.group == gname && p.variant == key.2)
        .map(|p| p.name.clone())
}

/// Name of a forge good for the player: the product that fits it if the player can make one,
/// otherwise a neutral phrase (never the name of something locked).
pub fn forge_good_label(data: &GameData, ctx: &super::plan::Ctx, good: i32, pv: i32) -> String {
    let key = match good {
        0 if ctx.has("mill") => Some((3, 0, 0)),
        1 if ctx.has("former") => Some((2, 2, 0)),
        2 if ctx.has("extruder") => Some((3, 2, 0)),
        3 if ctx.has("printer") && (pv < 0 || ctx.printer_jobs.contains(&(pv as usize))) => {
            Some((4, 2, pv.max(0)))
        }
        9 | 10 if ctx.assembly_jobs.contains(&((good - 9) as usize)) => Some((4, 5, good - 9)),
        _ => None,
    };
    key.and_then(|k| product_name(data, k))
        .unwrap_or_else(|| "parts you cannot make yet".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forge_good_for_prefers_unfinished_goods() {
        let mut f = ForgeLine {
            pv: -1,
            ..Default::default()
        };
        f.needed[4] = 2;
        f.needed[9] = 1;
        // a mixed stage-4 variant-0 item counts as good 4 first, then 9 once 4 is full
        assert_eq!(f.good_for(4, 5, 0), 4);
        f.delivered[4] = 2;
        assert_eq!(f.good_for(4, 5, 0), 9);
        assert!(f.wants(4, 5, 0, 0));
        assert!(!f.wants(4, 5, 0, 1));
        assert_eq!(f.took(4, 5, 0), Some(9));
        assert!(f.ready);
        assert!(!f.wants(4, 5, 0, 0));
    }

    #[test]
    fn forge_restore_matches_the_game() {
        // more delivered than the stage needs now: ready, with exactly its needs
        let mut f = ForgeLine {
            pv: -1,
            ..Default::default()
        };
        f.needed[0] = 216;
        f.needed[1] = 162;
        f.delivered[0] = 240;
        f.delivered[1] = 170;
        f.restore();
        assert!(f.ready);
        assert_eq!(f.delivered, f.needed);
        // one need still open: surplus stays, nothing is ready
        f.ready = false;
        f.delivered[0] = 240;
        f.delivered[1] = 161;
        f.restore();
        assert!(!f.ready);
        assert_eq!(
            (f.delivered[0], f.remaining(0), f.remaining(1)),
            (240, 0, 1)
        );
        // counts of a replaced good move to its first needed variant
        let mut f = ForgeLine::default();
        f.needed[9] = 81;
        f.needed[10] = 5;
        f.delivered[4] = 90;
        f.restore();
        assert_eq!((f.delivered[4], f.delivered[9], f.ready), (0, 81, false));
    }

    #[test]
    fn forge_print_variant_must_match() {
        let mut f = ForgeLine {
            pv: 1,
            ..Default::default()
        };
        f.needed[3] = 5;
        assert!(f.wants(4, 2, 1, 0));
        assert!(!f.wants(4, 2, 0, 0));
        assert!(!f.wants(3, 0, 0, 0));
    }
}
