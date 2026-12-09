//! Strongly typed game data loaded from `data/game_data.json` (produced by `extractor/build_data.py`).
//! Every constant here was extracted from the game's assets and code (see `extractor/`).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The extracted data is embedded at compile time so the binary is self-contained.
pub const EMBEDDED_JSON: &str = include_str!("../../data/game_data.json");

#[derive(Debug, Clone, Deserialize)]
pub struct GameData {
    pub game: GameInfo,
    pub stats: Vec<StatDef>,
    pub upgrades: Vec<UpgradeDef>,
    pub buildings: Vec<BuildingDef>,
    pub products: Vec<ProductDef>,
    pub materials: Vec<MaterialDef>,
    pub factory: FactoryRules,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GameInfo {
    pub name: String,
    pub internal_name: String,
    pub unity: String,
    pub save_version: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StatDef {
    pub id: usize,
    pub name: String,
    pub base: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum EffectOp {
    Add,
    Percent,
    Multiply,
    Table,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpgradeEffect {
    pub stat: usize,
    pub stat_name: Option<String>,
    pub op: EffectOp,
    pub per_level: f32,
    pub levels: Vec<f32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpgradeDef {
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub sort_order: i32,
    pub max_level: i32,
    pub base_cost: f64,
    pub cost_growth: f32,
    pub costs: Vec<f64>,
    pub level_costs_at_100pct: Vec<f64>,
    pub effects: Vec<UpgradeEffect>,
    pub requires: Option<String>,
    pub requires_level: i32,
    pub also_requires: Option<String>,
    pub needs_robot: bool,
    pub needs_vehicle: bool,
    pub needs_factory: bool,
    pub needs_schlund: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Belt,
    Splitter,
    Sorter,
    Crossing,
    Machine,
    Assembler,
    Crane,
    Unused,
    Seller,
    Vault,
    Forge,
    Bridge,
    Refinery,
    Merger,
}

impl Kind {
    /// Kinds that behave like a belt cell for "fits under bridge" and Feeds rules.
    pub fn is_belt_like(self) -> bool {
        matches!(
            self,
            Kind::Belt | Kind::Splitter | Kind::Sorter | Kind::Crossing | Kind::Merger
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MachineType {
    None,
    Shredder,
    Smelter,
    Former,
    Mill,
    Assembly,
    Hightech,
    Extruder,
    Printer,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BuildingDef {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: Kind,
    pub machine: MachineType,
    pub sort_order: i32,
    pub menu_group: String,
    pub size_x: i32,
    pub size_z: i32,
    pub cost: f64,
    pub requires: Option<String>,
    pub needs_maxed: Vec<String>,
    pub seconds: f32,
    pub value_factor: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProductDef {
    pub id: String,
    pub name: String,
    pub stage: i32,
    pub group: String,
    pub variant: i32,
    pub seconds: f32,
    pub price: f64,
    pub unlock_stat: usize,
    pub unlock_level: i32,
    pub inputs: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MaterialDef {
    pub id: String,
    pub name: String,
    pub category: String,
    pub value_per_kg: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FactoryRules {
    pub sim: SimRules,
    pub deck: DeckRules,
    pub placement: PlacementRules,
    pub crane_feed: CraneFeedRules,
    pub economy: EconomyRules,
    pub job_lists: JobLists,
    #[serde(default)]
    pub finds: FindRules,
    #[serde(default)]
    pub forge: ForgeRules,
    #[serde(default)]
    pub vault: VaultRules,
    #[serde(default)]
    pub refinery: RefineryRules,
}

/// Per heap layer: shares of ordinary cells (see `extractor/crane_scrap_tables.py`).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct FindLayer {
    pub layer: i32,
    /// Delivered by a crane as Find cargo (hands-only, not set aside, or golden).
    pub p_find: f64,
    /// The data-carrier part of `p_find`.
    pub p_stick: f64,
    pub p_golden: f64,
    /// Lifted but set aside next to the crane.
    pub p_aside: f64,
    /// Category Rest as cranes deliver it (finds included).
    pub p_rest: f64,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct FindRules {
    pub per_layer: Vec<FindLayer>,
    pub golden_one_in: i32,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ForgeNeed {
    pub good: i32,
    pub count: i32,
    pub variant: i32,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ForgeStageDef {
    pub name: String,
    pub description: String,
    pub needs: Vec<ForgeNeed>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ForgeRules {
    pub take_seconds: f32,
    pub goods: Vec<String>,
    pub stages: Vec<ForgeStageDef>,
    pub colossus_stat: usize,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct VaultRules {
    pub sticks_stat: usize,
    pub shoot_seconds: f32,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct RefineryRules {
    pub feed_stat: usize,
    pub tank: i32,
    pub granulate_per_drum: i32,
    pub fuel_per_drum: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SimRules {
    pub size_x: i32,
    pub size_z: i32,
    pub max_step: f32,
    pub max_substeps: i32,
    pub pass_seconds: f32,
    pub crane_grab_phase: f32,
    pub crane_drop_start: f32,
    pub crane_min_period: f32,
    pub crane_starved_retry: f32,
    pub vault_pass_seconds: f32,
    pub bridge_max_gap: i32,
    pub refinery_tank: i32,
    pub refinery_loads_per_drum: i32,
    pub fuel_seconds: f32,
    pub fuel_per_drum: i32,
    pub refinery_min_seconds: f32,
    pub forge_seconds: f32,
    pub forge_min_seconds: f32,
    pub raw_value: f64,
    pub fuel_value: f64,
    pub settings_from_stats: SettingsStats,
    pub sorter_default_setting: i32,
    pub sorter_marker_bit: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SettingsStats {
    pub belt_speed: usize,
    pub machine_time: usize,
    pub crane_seconds: usize,
    pub vault_places: usize,
    pub vault_places_fallback: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MastRules {
    pub corners: Vec<[f32; 2]>,
    pub north_z: f32,
    pub north_x: Vec<f32>,
    pub south_z: f32,
    pub south_x: Vec<f32>,
    pub foot: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Landing {
    pub x0: i32,
    pub x1: i32,
    pub z0: i32,
    pub z1: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeckRules {
    pub start_min_x: i32,
    pub start_max_x: i32,
    pub zone_width: i32,
    pub zone_split_z: i32,
    pub zone_count: i32,
    pub deck_zones_stat: usize,
    pub landing: Landing,
    pub world_min_x: f32,
    pub world_min_z: f32,
    pub masts_world: MastRules,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlacementRules {
    pub factory_access_stat: usize,
    pub crane_count_stat: usize,
    pub max_forges: i32,
    pub crane_max_edge_distance: f32,
    pub crane_min_spacing: f32,
    pub crane_south_edge_min_abs_x: f32,
    pub demolish_refund: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CraneFeedRules {
    pub crane_layers_stat: usize,
    pub crane_filter_stat: usize,
    pub ground_y: i32,
    pub depth_clamp: [i32; 2],
    pub jib_reach: f32,
    pub pit_offset: f32,
    pub layer_floor_cell_y: Vec<i32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EconomyRules {
    pub furnace_efficiency_stat: usize,
    pub price_percent_range: [i32; 2],
}

#[derive(Debug, Clone, Deserialize)]
pub struct JobInput {
    pub stage: i32,
    pub group: String,
    pub variant: i32,
    pub product: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JobDef {
    pub product: String,
    pub seconds: f32,
    pub price: f64,
    pub inputs: Vec<JobInput>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JobLists {
    #[serde(rename = "Printer")]
    pub printer: Vec<JobDef>,
    #[serde(rename = "Assembly")]
    pub assembly: Vec<JobDef>,
    #[serde(rename = "Hightech")]
    pub hightech: Vec<JobDef>,
}

impl JobLists {
    pub fn for_machine(&self, m: MachineType) -> &[JobDef] {
        match m {
            MachineType::Printer => &self.printer,
            MachineType::Assembly => &self.assembly,
            MachineType::Hightech => &self.hightech,
            _ => &[],
        }
    }
}

/// Cargo group codes used by the simulation (`CargoGroup` enum).
pub fn group_code(name: &str) -> i32 {
    match name {
        "Metal" => 0,
        "Plastic" => 2,
        "Rest" => 3,
        "Mixed" => 5,
        _ => 3,
    }
}

/// Well-known stat ids used by the planner (values verified against the game code).
pub mod stat {
    pub const FURNACE_EFFICIENCY: usize = 20;
    pub const FACTORY_ACCESS: usize = 35;
    pub const DECK_ZONES: usize = 36;
    pub const BELT_SPEED: usize = 37;
    pub const MACHINE_TIME: usize = 38;
    pub const CRANE_COUNT: usize = 39;
    pub const CRANE_LAYERS: usize = 40;
    pub const CRANE_SECONDS: usize = 41;
    pub const VAULT_PLACES: usize = 60;
    pub const CRANE_FILTER: usize = 64;
}

impl GameData {
    pub fn load_embedded() -> anyhow::Result<GameData> {
        Ok(serde_json::from_str(EMBEDDED_JSON)?)
    }

    pub fn upgrade_index(&self) -> HashMap<String, usize> {
        self.upgrades
            .iter()
            .enumerate()
            .map(|(i, u)| (u.id.clone(), i))
            .collect()
    }

    pub fn building(&self, id: &str) -> Option<&BuildingDef> {
        self.buildings.iter().find(|b| b.id == id)
    }

    pub fn building_index(&self, id: &str) -> Option<usize> {
        self.buildings.iter().position(|b| b.id == id)
    }

    pub fn product(&self, id: &str) -> Option<&ProductDef> {
        self.products.iter().find(|p| p.id == id)
    }

    pub fn stat_count(&self) -> usize {
        self.stats.iter().map(|s| s.id + 1).max().unwrap_or(0)
    }
}

/// `UpgradeDef.RoundPrice` @0x109E2B0: below 1000 round to integer (banker's), else keep 3 significant figures.
pub fn round_price(p: f64) -> f64 {
    if p < 1000.0 {
        round_half_even(p)
    } else {
        let m = 10f64.powf((p.log10()).floor() - 2.0);
        round_half_even(p / m) * m
    }
}

/// .NET `Math.Round(double)` (MidpointRounding.ToEven).
pub fn round_half_even(x: f64) -> f64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 {
        2.0 * (x / 2.0).round()
    } else {
        r
    }
}

/// Unity `Mathf.RoundToInt` (native, half-to-even).
pub fn round_to_int(x: f32) -> i32 {
    round_half_even(x as f64) as i32
}

/// `NumberFormat.Cents`: round half away from zero to 2 decimals.
pub fn cents(v: f64) -> f64 {
    (v * 100.0).round() / 100.0 + 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_embedded_data() {
        let d = GameData::load_embedded().unwrap();
        assert_eq!(d.upgrades.len(), 136);
        assert_eq!(d.buildings.len(), 19);
        assert_eq!(d.products.len(), 17);
        assert_eq!(d.factory.sim.size_x, 76);
        assert_eq!(d.factory.sim.size_z, 45);
    }

    #[test]
    fn round_price_matches_game() {
        assert_eq!(round_price(999.5), 1000.0); // banker's: 999.5 -> 1000 (even)
        assert_eq!(round_price(998.5), 998.0);
        assert_eq!(round_price(13000.0 * 1.3), 16900.0);
        assert_eq!(
            round_price(10000.0 * 1.3f32 as f64 * 1.3f32 as f64 * 1.3f32 as f64),
            22000.0
        );
        assert_eq!(round_price(123456.0), 123000.0);
    }

    #[test]
    fn cents_rounds_away_from_zero() {
        assert_eq!(cents(1.005_000_000_1), 1.01);
        assert_eq!(cents(0.125), 0.13);
        assert_eq!(cents(45.0), 45.0);
    }
}
