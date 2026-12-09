//! Crane drones: extra scrap deliveries per crane.
//!
//! Provenance (game code: RobotSystem, CraneLog, FactoryForecast):
//! * drones assigned to a crane live in the crane setting: `DronesOf(s) = s >> 8`,
//!   `WithDrones(s, d) = (s & 0xFF) | (clamp(d, 0, 99) << 8)`;
//! * active drones = owned (stat 28) - parked; crane drones need stat 103 and are switched off
//!   while stat 135 is active; every frame drones are dealt to cranes in building order, each
//!   crane getting `min(setting drones, drones left)`;
//! * each item is handed over individually via `FactorySim.HandOver(crane, Cargo.Raw(type, 30))`
//!   = `Offer(crane, ExitCell, crane.Rot, cargo, start 0.5)` - the crane's own drop cell;
//! * only one drone unloads per crane at a time, 0.4 s / h per item (h = 5 with stat 139, else 1);
//! * the game's income forecast (ForecastFeed) feeds `due = min(due + rate * 0.05, 3)` per
//!   0.05 s step and hands one load over when `due >= 1`; `rate = CraneLog.DroneRate`: the
//!   measured rate, else stored per-drone rate x count, else 0.08 x count.
//!
//! The planner reproduces the forecast model; drone flight paths are not simulated (the game's
//! forecast does not simulate them either).

use crate::data::GameData;
use serde::{Deserialize, Serialize};

pub const DEFAULT_PER_DRONE: f64 = 0.08;
pub const MAX_PER_CRANE: i32 = 99;
pub const DUE_CAP: f64 = 3.0;
pub const UNLOAD_SECONDS: f64 = 0.4;

pub const STAT_ROBOT_COUNT: usize = 28;
pub const STAT_FACTORY_DRONES: usize = 103;
pub const STAT_INFERNO: usize = 135;
pub const STAT_HYPER: usize = 139;

/// One crane's drone history from a save (`CraneLog`): what the game's forecast replays.
/// `rate` is `CraneLog.DroneRate` for `assigned` drones; `groups` are the cargo groups of the last
/// (up to 32) drone loads, replayed round-robin (`ForecastFeed`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DroneLog {
    pub rate: f64,
    pub assigned: i32,
    pub groups: Vec<i32>,
    #[serde(skip)]
    pub next: usize,
}

impl DroneLog {
    /// Loads/s for `n` dealt drones: the measured rate when the count matches, else the stored
    /// per-drone rate times `n` (`CraneLog.DroneRate`). None without a usable measurement.
    pub fn rate_for(&self, n: i32) -> Option<f64> {
        if self.rate <= 0.0 || self.assigned <= 0 || n <= 0 {
            return None;
        }
        Some(if n == self.assigned {
            self.rate
        } else {
            n as f64 * self.rate / self.assigned as f64
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DroneModel {
    /// Drones available for cranes (0 when crane drones are unavailable).
    pub total: i32,
    /// Max useful drones per crane (unload limit), never above the game clamp of 99.
    pub per_crane_cap: i32,
    /// Loads per second contributed by one drone.
    pub per_drone: f64,
    /// Upper bound of drone loads per crane per second (one unloading drone at a time).
    pub unload_cap: f64,
    /// True when `per_drone` comes from rates measured in the imported save.
    pub measured: bool,
}

impl Default for DroneModel {
    fn default() -> Self {
        DroneModel {
            total: 0,
            per_crane_cap: MAX_PER_CRANE,
            per_drone: DEFAULT_PER_DRONE,
            unload_cap: 1.0 / UNLOAD_SECONDS,
            measured: false,
        }
    }
}

impl DroneModel {
    pub fn from_stats(
        _data: &GameData,
        stats: &[f32],
        parked: i32,
        measured: Option<f64>,
    ) -> DroneModel {
        let enabled = stats[STAT_FACTORY_DRONES] > 0.5 && stats[STAT_INFERNO] <= 0.0;
        let owned = crate::data::round_to_int(stats[STAT_ROBOT_COUNT]).max(0);
        let h = if stats[STAT_HYPER] > 0.0 { 5.0 } else { 1.0 };
        let per_drone = measured.filter(|r| *r > 0.0).unwrap_or(DEFAULT_PER_DRONE);
        let unload_cap = h / UNLOAD_SECONDS;
        let cap = ((unload_cap / per_drone).floor() as i32).clamp(0, MAX_PER_CRANE);
        DroneModel {
            total: if enabled {
                (owned - parked.max(0)).max(0)
            } else {
                0
            },
            per_crane_cap: cap,
            per_drone,
            unload_cap,
            measured: measured.is_some(),
        }
    }

    pub fn setting_drones(setting: i32) -> i32 {
        setting >> 8
    }

    pub fn with_drones(setting: i32, d: i32) -> i32 {
        (setting & 0xFF) | (d.clamp(0, MAX_PER_CRANE) << 8)
    }

    pub fn loads_per_second(&self, drones: i32) -> f64 {
        (drones.max(0) as f64 * self.per_drone).min(self.unload_cap)
    }

    /// Deal `total` drones to cranes in building order (`min(setting drones, left)` each).
    pub fn deal(total: i32, wanted: &[i32]) -> Vec<i32> {
        let mut left = total.max(0);
        wanted
            .iter()
            .map(|&w| {
                let g = w.clamp(0, MAX_PER_CRANE).min(left);
                left -= g;
                g
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_packing() {
        assert_eq!(DroneModel::setting_drones(768 | 1), 3);
        assert_eq!(DroneModel::with_drones(0x01, 2), 0x201);
        assert_eq!(DroneModel::with_drones(0x02, 500), 0x02 | (99 << 8));
    }

    #[test]
    fn dealing_follows_building_order() {
        assert_eq!(DroneModel::deal(4, &[3, 3, 1]), vec![3, 1, 0]);
        assert_eq!(DroneModel::deal(9, &[3, 3, 1]), vec![3, 3, 1]);
    }
}
