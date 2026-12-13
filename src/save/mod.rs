//! Save import (`%USERPROFILE%\AppData\LocalLow\DefaultCompany\Scrap Fortune\save*.json`).
//! Format: Unity JsonUtility, SaveData v38.

use crate::data::GameData;
use crate::progression::{Milestones, PlayerState};
use crate::sim::{Cargo, Sim};
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub mod write;

pub const CURRENT_VERSION: i32 = 38;
/// `Forge.asset` has 3 stages; "built" = stage >= stage count.
pub const FORGE_STAGE_COUNT: i32 = 3;
/// `Game.VehiclesFoundDepth`.
pub const VEHICLES_FOUND_DEPTH: f32 = 50.0;

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct UpgradeSave {
    pub id: String,
    pub level: i32,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct ForgeSave {
    pub stage: i32,
    pub delivered: Vec<i32>,
    pub ready: bool,
}

#[derive(Debug, Deserialize, Default, Clone)]
#[serde(default)]
pub struct LoadSave {
    pub has: bool,
    pub stage: i32,
    pub group: i32,
    pub variant: i32,
    pub scrap: String,
    pub value: f64,
}

#[derive(Debug, Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct BuildingSave {
    #[serde(rename = "type")]
    pub kind_id: String,
    pub id: i32,
    pub x: i32,
    pub z: i32,
    pub rot: i32,
    pub setting: i32,
    pub turn: i32,
    pub reach: i32,
    pub input: LoadSave,
    pub input2: LoadSave,
    pub output: LoadSave,
    pub input3: LoadSave,
    pub progress: f32,
    pub progress2: f32,
    pub from: i32,
    pub from2: i32,
    pub holding: bool,
    pub phase: f32,
    pub aside: bool,
    pub kept: Vec<LoadSave>,
    pub paid: f64,
    pub fuel: f32,
    pub drone_rate: f32,
    pub drone_loads: Vec<LoadSave>,
}

fn default_version() -> i32 {
    CURRENT_VERSION
}

#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SaveData {
    #[serde(default = "default_version")]
    pub version: i32,
    pub seed: i64,
    pub coins: f64,
    pub price_percent: i32,
    pub deck_order: i32,
    pub deepest: f32,
    pub vehicles_found: bool,
    pub buddy_parts: i32,
    pub drones_parked: i32,
    pub trophies_placed: i32,
    pub forge: Option<ForgeSave>,
    pub stick_station_placed: bool,
    pub upgrades: Vec<UpgradeSave>,
    pub lowered: Vec<UpgradeSave>,
    pub buildings: Vec<BuildingSave>,
}

impl Default for SaveData {
    fn default() -> Self {
        SaveData {
            version: CURRENT_VERSION,
            seed: 0,
            coins: 0.0,
            price_percent: 0,
            deck_order: 0,
            deepest: 0.0,
            vehicles_found: false,
            buddy_parts: 0,
            drones_parked: 0,
            trophies_placed: 0,
            forge: None,
            stick_station_placed: false,
            upgrades: vec![],
            lowered: vec![],
            buildings: vec![],
        }
    }
}

/// All save files the game may use, most recently modified first.
pub fn find_saves() -> Vec<PathBuf> {
    let base = match std::env::var_os("USERPROFILE") {
        Some(p) => PathBuf::from(p)
            .join("AppData")
            .join("LocalLow")
            .join("DefaultCompany")
            .join("Scrap Fortune"),
        None => return vec![],
    };
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = ["save.json", "save_2.json", "save_3.json"]
        .iter()
        .map(|n| base.join(n))
        .filter(|p| p.exists())
        .filter_map(|p| {
            std::fs::metadata(&p)
                .and_then(|m| m.modified())
                .ok()
                .map(|t| (t, p))
        })
        .collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.0));
    v.into_iter().map(|(_, p)| p).collect()
}

pub fn read_save(path: &Path) -> Result<SaveData> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let text = text.trim_start_matches('\u{feff}');
    let s: SaveData = serde_json::from_str(text).context("parsing save JSON")?;
    if s.seed == 0 {
        bail!("not a valid save (seed is 0)");
    }
    if s.version > CURRENT_VERSION {
        bail!(
            "save version {} is newer than supported {}",
            s.version,
            CURRENT_VERSION
        );
    }
    if s.version < CURRENT_VERSION {
        bail!(
            "save version {} is older than {}: load and save it once in the game first",
            s.version,
            CURRENT_VERSION
        );
    }
    Ok(s)
}

/// `SaveSystem.RestoreEconomy` + derived unlock milestones + `DeckNorthFirst`.
pub fn player_state(data: &GameData, s: &SaveData) -> PlayerState {
    let mut st = PlayerState::default();
    let idx = data.upgrade_index();
    for u in &s.upgrades {
        if let Some(&i) = idx.get(&u.id) {
            let lvl = u.level.clamp(0, data.upgrades[i].max_level);
            if lvl > 0 {
                st.levels.insert(u.id.clone(), lvl);
            }
        }
    }
    for u in &s.lowered {
        if idx.contains_key(&u.id) && u.level > 0 {
            st.lowered.insert(u.id.clone(), u.level);
        }
    }
    st.coins = crate::data::cents(s.coins);
    st.price_percent = s.price_percent.clamp(100, 400);
    st.milestones = Milestones {
        robot: (s.buddy_parts & 31) == 31,
        vehicle: s.vehicles_found || s.deepest >= VEHICLES_FOUND_DEPTH,
        schlund: s
            .forge
            .as_ref()
            .map(|f| f.stage >= FORGE_STAGE_COUNT)
            .unwrap_or(false),
    };
    st.drones_parked = s.drones_parked.max(0);
    st.forge = s.forge.as_ref().map(|f| crate::progression::ForgeProgress {
        stage: f.stage.max(0),
        delivered: f.delivered.clone(),
        ready: f.ready,
    });
    st.stick_station = s.stick_station_placed;
    // CraneLog stores PerDrone = Measured / Assigned; recover the mean per-drone rate.
    let (mut rate, mut n) = (0.0f64, 0i32);
    for b in s.buildings.iter().filter(|b| b.kind_id == "crane") {
        let d = b.setting >> 8;
        if d > 0 && b.drone_rate > 0.0 {
            rate += b.drone_rate as f64;
            n += d;
        }
    }
    st.drone_rate_measured = if n > 0 { Some(rate / n as f64) } else { None };
    if n > 0 {
        st.drone_rate_levels = st.levels.clone();
    }
    // `Trophies.DroneFactor`
    if s.trophies_placed & (1 << 4) != 0 {
        st.drone_trip.speed_factor = 1.15;
    }
    // Category mix of recent drone loads on unfiltered cranes (drones pick what lies near the
    // crane, which is rarely an even mix).
    let mut mix = [0.0f64; 3];
    for b in s.buildings.iter().filter(|b| b.kind_id == "crane") {
        if !matches!(b.setting & 0xFF, 1 | 2) {
            for l in b.drone_loads.iter().filter(|l| l.has) {
                mix[crate::sim::category_of(l.group)] += 1.0;
            }
        }
    }
    st.drone_mix = (mix.iter().sum::<f64>() >= 8.0).then_some(mix);
    st.deck_north_first = match s.deck_order {
        2 => true,
        1 => false,
        _ => !s
            .upgrades
            .iter()
            .any(|u| u.id == "deck_zone" && u.level > 0),
    };
    st
}

/// `Category.FromSaved`.
fn from_saved_group(g: i32) -> i32 {
    match g {
        0 | 1 => 0,
        2 => 2,
        5 => 5,
        _ => 3,
    }
}

/// `FactoryManager.Unpack` (scrap type identity is not needed by the planner; hands-only types are
/// only relevant for vault finds and are treated as golden finds when flagged).
fn unpack(data: &GameData, l: &LoadSave) -> Option<Cargo> {
    if !l.has {
        return None;
    }
    let stage = l.stage.clamp(0, 5);
    let group = from_saved_group(l.group);
    if stage == 0 {
        let golden = l.variant == 1;
        return Some(Cargo {
            stage: 0,
            group: if golden { 3 } else { group },
            variant: golden as i32,
            scrap: -1,
            value: l.value,
        });
    }
    let gname = match group {
        0 => "Metal",
        2 => "Plastic",
        5 => "Mixed",
        _ => "Rest",
    };
    let prod = data
        .products
        .iter()
        .find(|p| p.stage == stage && p.group == gname && p.variant == l.variant)?;
    Some(Cargo {
        stage,
        group,
        variant: l.variant,
        scrap: -1,
        value: if prod.price > 0.0 {
            prod.price
        } else {
            l.value
        },
    })
}

/// `SorterWays.Read`.
pub fn sorter_read(saved: i32) -> i32 {
    if saved & 0x100 != 0 {
        return saved;
    }
    let bit = match saved {
        0 | 1 => 0,
        2 => 2,
        _ => 4,
    };
    0x100 | (1 << bit)
}

/// Places the saved factory into `sim` (`FactoryManager.RestoreFrom`). Returns skipped entries.
pub fn restore_factory(data: &GameData, s: &SaveData, sim: &mut Sim) -> Vec<String> {
    let mut skipped = Vec::new();
    for e in &s.buildings {
        let def = match sim.def_index(&e.kind_id) {
            Some(d) => d,
            None => {
                skipped.push(format!("unknown building type '{}'", e.kind_id));
                continue;
            }
        };
        let b = match sim.place(def, e.x, e.z, e.rot) {
            Ok(b) => b,
            Err(r) => {
                skipped.push(format!("{} at ({},{}): {}", e.kind_id, e.x, e.z, r));
                continue;
            }
        };
        let kind = sim.defs[def].kind;
        let setting = if kind == crate::data::Kind::Sorter {
            sorter_read(e.setting)
        } else {
            e.setting
        };
        sim.set_setting(b, setting);
        let p = &mut sim.buildings[b];
        p.id = e.id;
        p.paid = if e.paid > 0.0 {
            e.paid
        } else {
            sim.defs[def].cost
        };
        p.turn = e.turn;
        p.progress = e.progress;
        p.progress2 = e.progress2;
        p.from = e.from & 3;
        p.from2 = e.from2 & 3;
        for (i, l) in [&e.input, &e.input2, &e.input3].iter().enumerate() {
            if let Some(c) = unpack(data, l) {
                p.inp[i] = c;
                p.has_in[i] = true;
            }
        }
        let out = unpack(data, &e.output);
        if kind == crate::data::Kind::Crane {
            if let Some(c) = out {
                p.out = c;
                p.holding = e.holding;
                p.phase = if p.holding {
                    e.phase.clamp(0.45, 1.0)
                } else {
                    0.0
                };
                p.aside = p.holding && e.aside;
            }
        } else if let Some(c) = out {
            p.out = c;
            p.has_out = true;
        }
        p.kept = e.kept.iter().filter_map(|l| unpack(data, l)).collect();
        if kind == crate::data::Kind::Refinery && e.fuel >= 0.0 {
            p.fuel = e.fuel.min(3.0);
        }
    }
    skipped
}

/// Blueprint of the save's current factory (every building marked as existing / fixed).
pub fn blueprint(data: &GameData, s: &SaveData) -> crate::solver::layout::Blueprint {
    use crate::solver::layout::{Blueprint, BpItem};
    let mut bp = Blueprint {
        width: data.factory.sim.size_x,
        height: data.factory.sim.size_z,
        ..Default::default()
    };
    for b in &s.buildings {
        if let Some(def) = data.building(&b.kind_id) {
            let setting = if def.kind == crate::data::Kind::Sorter {
                sorter_read(b.setting)
            } else {
                b.setting
            };
            bp.items.push(BpItem {
                def: b.kind_id.clone(),
                kind: def.kind,
                x: b.x,
                z: b.z,
                rot: b.rot & 3,
                setting,
                role: "existing".into(),
                group: usize::MAX,
                line: usize::MAX,
                stage: usize::MAX,
                fixed: true,
                first_setting: None,
                drone_log: (def.kind == crate::data::Kind::Crane).then(|| drone_log(b)),
            });
        }
    }
    bp
}

/// The crane's `CraneLog` drone entry (`droneRate` for its stored drone count, `droneLoads`).
pub fn drone_log(b: &BuildingSave) -> crate::sim::drones::DroneLog {
    crate::sim::drones::DroneLog {
        rate: b.drone_rate.max(0.0) as f64,
        assigned: b.setting >> 8,
        groups: b
            .drone_loads
            .iter()
            .filter(|l| l.has)
            .map(|l| l.group)
            .collect(),
        next: 0,
    }
}

/// Refund value of the save's buildings (demolish refunds 100 % of the price paid).
pub fn refund_value(s: &SaveData, keep_cranes: bool) -> f64 {
    s.buildings
        .iter()
        .filter(|b| !(keep_cranes && b.kind_id == "crane"))
        .map(|b| b.paid)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorter_legacy_read() {
        assert_eq!(sorter_read(280), 280);
        assert_eq!(sorter_read(0), 0x101);
        assert_eq!(sorter_read(2), 0x104);
        assert_eq!(sorter_read(7), 0x110);
    }

    #[test]
    fn parses_minimal_save() {
        let d = GameData::load_embedded().unwrap();
        let json = r#"{"version":38,"seed":5,"coins":12.3456,"pricePercent":0,"deckOrder":2,
            "upgrades":[{"id":"factory","level":1},{"id":"nope","level":3}],"buildings":[]}"#;
        let s: SaveData = serde_json::from_str(json).unwrap();
        let st = player_state(&d, &s);
        assert_eq!(st.levels.get("factory"), Some(&1));
        assert!(!st.levels.contains_key("nope"));
        assert_eq!(st.price_percent, 100);
        assert_eq!(st.coins, 12.35);
        assert!(st.deck_north_first);
    }
}
