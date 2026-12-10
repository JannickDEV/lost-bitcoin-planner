//! Progression engine: upgrade levels -> stats, the exact in-game unlock rules, and the
//! spoiler filter (owned + immediately unlockable only).
//!
//! Provenance (recovered from the game code):
//! * stat composition: `UpgradeSystem.Compute` @0x109EE90 (float32)
//! * unlock rule order: `UpgradeSystem.IsUnlocked`
//! * cost: `UpgradeSystem.NextCost` @0x109F980, `Priced` @0x109FAD0, `UpgradeDef.RoundPrice` @0x109E2B0
//! * building unlocks: `FactoryManager.UnlockedWith` @0x12FC950
//! * product choice unlocks: `FactoryManager.ChoiceUnlocked` @0x12EFE40

use crate::data::{
    round_half_even, round_price, round_to_int, stat, EffectOp, GameData, JobDef, Kind, MachineType,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Progress milestones that some upgrades depend on. They are not upgrades themselves; they are
/// imported from the save and never shown by name in the UI (spoiler rule).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Milestones {
    pub robot: bool,
    pub vehicle: bool,
    pub schlund: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlayerState {
    /// Bought level per upgrade id (only > 0 entries are meaningful).
    pub levels: BTreeMap<String, i32>,
    /// Levels the player switched off in-game (active = level - lowered).
    pub lowered: BTreeMap<String, i32>,
    pub milestones: Milestones,
    pub price_percent: i32,
    pub coins: f64,
    /// `FactoryDeck.NorthFirst` (save `deckOrder`).
    pub deck_north_first: bool,
    /// Drones the player parked (not available to cranes); save `dronesParked`.
    #[serde(default)]
    pub drones_parked: i32,
    /// Per-drone crane delivery rate measured by the game (`CraneLog`), loads/s, if known.
    #[serde(default)]
    pub drone_rate_measured: Option<f64>,
    /// Upgrade levels at the time of that measurement.
    #[serde(default)]
    pub drone_rate_levels: BTreeMap<String, i32>,
    /// How far drones fly for a load (used for the calculated rate).
    #[serde(default)]
    pub drone_trip: crate::sim::drones::DroneTrip,
    /// Metal / Plastic / Rest counts of recent drone loads on unfiltered cranes, if known.
    #[serde(default)]
    pub drone_mix: Option<[f64; 3]>,
    /// Tool forge progress (save `forge`), if known.
    #[serde(default)]
    pub forge: Option<ForgeProgress>,
    /// Whether the stick station is placed (save `stickStationPlaced`).
    #[serde(default)]
    pub stick_station: bool,
}

/// `ForgeSystem` state of the tool forge: current stage, goods delivered for it, and whether the
/// stage is full and waits for the player to forge.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ForgeProgress {
    pub stage: i32,
    pub delivered: Vec<i32>,
    pub ready: bool,
}

impl Default for PlayerState {
    fn default() -> Self {
        PlayerState {
            levels: BTreeMap::new(),
            lowered: BTreeMap::new(),
            milestones: Milestones::default(),
            price_percent: 100,
            coins: 0.0,
            deck_north_first: true,
            drones_parked: 0,
            drone_rate_measured: None,
            drone_rate_levels: BTreeMap::new(),
            drone_trip: Default::default(),
            drone_mix: None,
            forge: None,
            stick_station: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    /// Level > 0.
    Owned,
    /// Not owned, all prerequisites satisfied: shown under "Available to unlock".
    Available,
    /// Anything further down the tree: never shown anywhere.
    Hidden,
}

/// Effective factory settings (`FactoryManager.Update` @0x12FD190).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FactorySettings {
    pub belt_speed: f32,
    pub machine_time: f32,
    pub crane_seconds: f32,
    pub vault_places: i32,
}

impl Default for FactorySettings {
    /// `FactorySettings.Default` (only used by the game before the first stat refresh).
    fn default() -> Self {
        FactorySettings {
            belt_speed: 1.5,
            machine_time: 1.0,
            crane_seconds: 12.0,
            vault_places: 12,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Violation {
    pub upgrade: String,
    pub reason: String,
}

pub struct Progression<'a> {
    pub data: &'a GameData,
}

impl<'a> Progression<'a> {
    pub fn new(data: &'a GameData) -> Self {
        Progression { data }
    }

    pub fn level(&self, st: &PlayerState, id: &str) -> i32 {
        st.levels.get(id).copied().unwrap_or(0).max(0)
    }

    pub fn active_level(&self, st: &PlayerState, id: &str) -> i32 {
        (self.level(st, id) - st.lowered.get(id).copied().unwrap_or(0)).max(0)
    }

    /// `UpgradeSystem.Compute`: float32 `(base + adds) * (pct + 1) * mul`, upgrades in database order.
    pub fn stats(&self, st: &PlayerState) -> Vec<f32> {
        let n = self.data.stat_count();
        let mut adds = vec![0f32; n];
        let mut pct = vec![0f32; n];
        let mut mul = vec![1f32; n];
        for u in &self.data.upgrades {
            let lvl = self.active_level(st, &u.id);
            if lvl <= 0 {
                continue;
            }
            for e in &u.effects {
                if e.stat >= n {
                    continue;
                }
                match e.op {
                    EffectOp::Add => adds[e.stat] += lvl as f32 * e.per_level,
                    EffectOp::Percent => pct[e.stat] += lvl as f32 * e.per_level,
                    EffectOp::Multiply => {
                        mul[e.stat] *= (e.per_level as f64).powf(lvl as f64) as f32
                    }
                    EffectOp::Table => {
                        if !e.levels.is_empty() {
                            let i = (lvl as usize).min(e.levels.len()) - 1;
                            adds[e.stat] += e.levels[i];
                        }
                    }
                }
            }
        }
        let mut out = vec![0f32; n];
        for s in &self.data.stats {
            out[s.id] = (s.base + adds[s.id]) * (pct[s.id] + 1.0) * mul[s.id];
        }
        out
    }

    /// `UpgradeSystem.IsUnlocked` without the "already owned" short-circuit when `strict`.
    fn prereqs_ok(&self, st: &PlayerState, idx: usize) -> Result<(), String> {
        let u = &self.data.upgrades[idx];
        if u.needs_robot && !st.milestones.robot {
            return Err("requires an unmet progress milestone".into());
        }
        if u.needs_factory && self.level(st, "factory") <= 0 {
            return Err("requires factory access".into());
        }
        if u.needs_schlund && !st.milestones.schlund {
            return Err("requires an unmet progress milestone".into());
        }
        if u.needs_vehicle && !st.milestones.vehicle {
            return Err("requires an unmet progress milestone".into());
        }
        if let Some(a) = &u.also_requires {
            if self.level(st, a) < 1 {
                return Err(format!("requires '{}'", a));
            }
        }
        if let Some(r) = &u.requires {
            if self.level(st, r) < u.requires_level {
                return Err(format!("requires '{}' level {}", r, u.requires_level));
            }
        }
        Ok(())
    }

    /// The game's rule: owned upgrades are always unlocked; otherwise all prerequisites must hold.
    pub fn is_unlocked(&self, st: &PlayerState, idx: usize) -> bool {
        let u = &self.data.upgrades[idx];
        self.level(st, &u.id) > 0 || self.prereqs_ok(st, idx).is_ok()
    }

    pub fn visibility(&self, st: &PlayerState, idx: usize) -> Visibility {
        let u = &self.data.upgrades[idx];
        if self.level(st, &u.id) > 0 {
            Visibility::Owned
        } else if self.prereqs_ok(st, idx).is_ok() {
            Visibility::Available
        } else {
            Visibility::Hidden
        }
    }

    /// Indices of upgrades the UI may show (owned, plus available if `show_available`).
    pub fn visible_upgrades(&self, st: &PlayerState, show_available: bool) -> Vec<usize> {
        (0..self.data.upgrades.len())
            .filter(|&i| match self.visibility(st, i) {
                Visibility::Owned => true,
                Visibility::Available => show_available,
                Visibility::Hidden => false,
            })
            .collect()
    }

    /// `UpgradeSystem.NextCost` + `Priced`: cost of buying the next level (None when maxed).
    pub fn next_cost(&self, st: &PlayerState, idx: usize) -> Option<f64> {
        let u = &self.data.upgrades[idx];
        let lvl = self.level(st, &u.id);
        if lvl >= u.max_level {
            return None;
        }
        let raw = if !u.costs.is_empty() {
            u.costs[(lvl.max(0) as usize).min(u.costs.len() - 1)]
        } else {
            u.base_cost * (u.cost_growth as f64).powf(lvl as f64)
        };
        Some(self.priced(st, round_price(raw)))
    }

    /// `UpgradeSystem.Priced`.
    pub fn priced(&self, st: &PlayerState, p: f64) -> f64 {
        let pp = st.price_percent.clamp(100, 400);
        if pp == 100 || p <= 0.0 {
            p
        } else {
            round_price(pp as f64 * p / 100.0)
        }
    }

    /// Checks every owned upgrade against its prerequisites (impossible combinations).
    pub fn validate(&self, st: &PlayerState) -> Vec<Violation> {
        let idx = self.data.upgrade_index();
        let mut v = Vec::new();
        for (id, &lvl) in &st.levels {
            if lvl <= 0 {
                continue;
            }
            match idx.get(id) {
                None => v.push(Violation {
                    upgrade: id.clone(),
                    reason: "unknown upgrade id".into(),
                }),
                Some(&i) => {
                    let u = &self.data.upgrades[i];
                    if lvl > u.max_level {
                        v.push(Violation {
                            upgrade: id.clone(),
                            reason: format!("level {} exceeds max {}", lvl, u.max_level),
                        });
                    }
                    if let Err(r) = self.prereqs_ok(st, i) {
                        v.push(Violation {
                            upgrade: id.clone(),
                            reason: r,
                        });
                    }
                }
            }
        }
        v
    }

    /// Repeatedly removes owned upgrades whose prerequisites no longer hold (cascade after lowering).
    /// Returns the ids that were reset.
    pub fn sanitize(&self, st: &mut PlayerState) -> Vec<String> {
        let mut removed = Vec::new();
        loop {
            let bad: Vec<String> = self.validate(st).into_iter().map(|v| v.upgrade).collect();
            if bad.is_empty() {
                break;
            }
            for id in bad {
                let max = self
                    .data
                    .upgrades
                    .iter()
                    .find(|u| u.id == id)
                    .map(|u| u.max_level);
                match max {
                    Some(m) if st.levels.get(&id).copied().unwrap_or(0) > m => {
                        st.levels.insert(id.clone(), m);
                    }
                    _ => {
                        st.levels.remove(&id);
                        st.lowered.remove(&id);
                        removed.push(id);
                    }
                }
            }
        }
        removed
    }

    /// Sets a level only if allowed by the unlock rules (raising) and cascades when lowering.
    pub fn set_level(
        &self,
        st: &mut PlayerState,
        id: &str,
        level: i32,
    ) -> Result<Vec<String>, String> {
        let idx = self.data.upgrade_index();
        let i = *idx.get(id).ok_or("unknown upgrade")?;
        let u = &self.data.upgrades[i];
        let level = level.clamp(0, u.max_level);
        let cur = self.level(st, id);
        if level > cur && cur == 0 {
            self.prereqs_ok(st, i)?;
        }
        if level == 0 {
            st.levels.remove(id);
        } else {
            st.levels.insert(id.to_string(), level);
        }
        Ok(self.sanitize(st))
    }

    pub fn factory_settings(&self, stats: &[f32]) -> FactorySettings {
        let vp = stats[stat::VAULT_PLACES];
        FactorySettings {
            belt_speed: stats[stat::BELT_SPEED],
            machine_time: stats[stat::MACHINE_TIME],
            crane_seconds: stats[stat::CRANE_SECONDS],
            vault_places: if vp > 0.0 {
                round_half_even(vp as f64) as i32
            } else {
                12
            },
        }
    }

    pub fn has_factory(&self, stats: &[f32]) -> bool {
        stats[stat::FACTORY_ACCESS] > 0.0
    }

    pub fn open_zones(&self, stats: &[f32]) -> i32 {
        round_to_int(stats[stat::DECK_ZONES]).clamp(0, 12)
    }

    pub fn max_cranes(&self, stats: &[f32]) -> i32 {
        round_to_int(stats[stat::CRANE_COUNT]).max(0)
    }

    /// `YardCraneFeed.Depth`: number of cells below ground a crane reaches.
    pub fn crane_depth(&self, stats: &[f32]) -> i32 {
        let c = &self.data.factory.crane_feed.depth_clamp;
        round_to_int(stats[stat::CRANE_LAYERS]).clamp(c[0], c[1])
    }

    /// Depth layers (1-based) that are at least partially within crane reach (nominal floors).
    pub fn reachable_layers(&self, stats: &[f32]) -> i32 {
        let fc = &self.data.factory.crane_feed;
        let lowest = fc.ground_y - self.crane_depth(stats);
        let mut n = 0;
        for (i, &floor) in fc.layer_floor_cell_y.iter().enumerate() {
            let top = if i == 0 {
                fc.ground_y - 1
            } else {
                fc.layer_floor_cell_y[i - 1] - 1
            };
            if top >= lowest {
                n = i as i32 + 1;
            }
            let _ = floor;
        }
        n
    }

    pub fn crane_filter_available(&self, stats: &[f32]) -> bool {
        stats[stat::CRANE_FILTER] > 0.5
    }

    /// `FactoryManager.UnlockedWith` (building usable) — also requires factory access.
    pub fn building_unlocked(&self, st: &PlayerState, stats: &[f32], b: usize) -> bool {
        let def = &self.data.buildings[b];
        if !self.has_factory(stats) {
            return false;
        }
        if let Some(r) = &def.requires {
            if !r.is_empty() && self.level(st, r) <= 0 {
                return false;
            }
        }
        for id in &def.needs_maxed {
            if let Some(u) = self.data.upgrades.iter().find(|u| &u.id == id) {
                if self.level(st, id) < u.max_level {
                    return false;
                }
            }
        }
        true
    }

    /// Buildings whose unlocking upgrade is currently "Available to unlock" (next step only).
    pub fn building_next(&self, st: &PlayerState, stats: &[f32], b: usize) -> bool {
        if self.building_unlocked(st, stats, b) {
            return false;
        }
        let def = &self.data.buildings[b];
        match &def.requires {
            Some(r) if !r.is_empty() => {
                let idx = self.data.upgrade_index();
                idx.get(r)
                    .map(|&i| self.visibility(st, i) == Visibility::Available)
                    .unwrap_or(false)
                    && self.has_factory(stats)
            }
            _ => false,
        }
    }

    /// `FactoryManager.ChoiceUnlocked`: `unlockLevel < (int)Math.Round(stats[unlockStat])`.
    pub fn job_unlocked(&self, stats: &[f32], job: &JobDef) -> bool {
        match self.data.product(&job.product) {
            Some(p) => p.unlock_level < round_half_even(stats[p.unlock_stat] as f64) as i32,
            None => false,
        }
    }

    /// Usable job indices for a machine type (empty when the machine itself is locked).
    pub fn usable_jobs(&self, st: &PlayerState, stats: &[f32], m: MachineType) -> Vec<usize> {
        let machine_ok = self
            .data
            .buildings
            .iter()
            .enumerate()
            .any(|(i, b)| b.machine == m && self.building_unlocked(st, stats, i));
        if !machine_ok {
            return vec![];
        }
        self.data
            .factory
            .job_lists
            .for_machine(m)
            .iter()
            .enumerate()
            .filter(|(_, j)| self.job_unlocked(stats, j))
            .map(|(i, _)| i)
            .collect()
    }

    pub fn usable_buildings(&self, st: &PlayerState, stats: &[f32]) -> HashSet<String> {
        (0..self.data.buildings.len())
            .filter(|&i| self.building_unlocked(st, stats, i))
            .map(|i| self.data.buildings[i].id.clone())
            .collect()
    }

    pub fn usable_kind(&self, st: &PlayerState, stats: &[f32], k: Kind) -> bool {
        (0..self.data.buildings.len())
            .any(|i| self.data.buildings[i].kind == k && self.building_unlocked(st, stats, i))
    }

    pub fn usable_machine(&self, st: &PlayerState, stats: &[f32], m: MachineType) -> bool {
        (0..self.data.buildings.len())
            .any(|i| self.data.buildings[i].machine == m && self.building_unlocked(st, stats, i))
    }

    /// Ids of every entity the spoiler filter allows to appear anywhere (UI, logs, layouts).
    pub fn visible_ids(&self, st: &PlayerState, show_available: bool) -> HashSet<String> {
        let stats = self.stats(st);
        let mut ids: HashSet<String> = self
            .visible_upgrades(st, show_available)
            .into_iter()
            .map(|i| self.data.upgrades[i].id.clone())
            .collect();
        for (i, b) in self.data.buildings.iter().enumerate() {
            if self.building_unlocked(st, &stats, i)
                || (show_available && self.building_next(st, &stats, i))
            {
                ids.insert(b.id.clone());
            }
        }
        for m in [
            MachineType::Printer,
            MachineType::Assembly,
            MachineType::Hightech,
        ] {
            for j in self.usable_jobs(st, &stats, m) {
                ids.insert(
                    self.data.factory.job_lists.for_machine(m)[j]
                        .product
                        .clone(),
                );
            }
        }
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> GameData {
        GameData::load_embedded().unwrap()
    }

    #[test]
    fn base_stats_match_balance() {
        let d = data();
        let p = Progression::new(&d);
        let s = p.stats(&PlayerState::default());
        let fs = p.factory_settings(&s);
        assert_eq!(fs.belt_speed, 1.5);
        assert_eq!(fs.machine_time, 1.0);
        assert_eq!(fs.crane_seconds, 7.5);
        assert_eq!(fs.vault_places, 12);
        assert_eq!(p.max_cranes(&s), 1);
        assert_eq!(p.open_zones(&s), 0);
        assert!(!p.has_factory(&s));
    }

    #[test]
    fn spoiler_filter_shows_only_roots_initially() {
        let d = data();
        let p = Progression::new(&d);
        let st = PlayerState::default();
        let vis = p.visible_upgrades(&st, true);
        // with nothing owned, only upgrades with no prerequisites (and no milestone gates) are visible
        for &i in &vis {
            let u = &d.upgrades[i];
            assert!(
                u.requires.is_none() && u.also_requires.is_none(),
                "{} leaked",
                u.id
            );
            assert!(!u.needs_robot && !u.needs_vehicle && !u.needs_schlund && !u.needs_factory);
        }
        assert!(p.visible_upgrades(&st, false).is_empty());
        // no building is visible without factory access
        let ids = p.visible_ids(&st, true);
        assert!(d.buildings.iter().all(|b| !ids.contains(&b.id)));
    }
}
