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
//! forecast does not simulate them either). The forecast's 0.08 default ignores drone upgrades, so
//! without a measured rate the planner calculates one from a trip instead (RobotSystem.Update):
//! * speed `v = stat 29 * h` (and the saved world bonus), load `n = round(stat 30) * h` items;
//! * a trip climbs to the cruise height 19.8, flies to the scrap, descends to 1.4 above it and
//!   returns the same way: `L = 2 * distance + 2 * (19.8 - (surface + 1.4)) + 2`;
//! * `T = F * L / v + 0.3 / h (load) + n * 0.4 / h (unload)`, so one drone brings `n / T` loads/s;
//!   `F` = 1.75 is measured, not derived: in two runs of planner-built factories in the game
//!   (6 cranes, 7 drones, 3 items per flight, one run with crane filters and one without) the
//!   game measured 0.27 and 0.26 loads/s per drone where the straight path gives 0.42. The path
//!   leaves out detours around cranes and hooks, speeding up and slowing down, and sites further
//!   out than the nearest one;
//! * the next drone in line flies 2.3 to the unloading spot before it can start.

use serde::{Deserialize, Serialize};

pub const DEFAULT_PER_DRONE: f64 = 0.08;
pub const MAX_PER_CRANE: i32 = 99;
pub const DUE_CAP: f64 = 3.0;
pub const UNLOAD_SECONDS: f64 = 0.4;

pub const CRUISE_HEIGHT: f64 = 19.8;
pub const SITE_HOVER: f64 = 1.4;
pub const LOAD_SECONDS: f64 = 0.3;
pub const QUEUE_STEP: f64 = 2.3;
/// Pickups search a 7x7 block, one item per column.
pub const MAX_SITE_ITEMS: f64 = 49.0;
/// World height of the top scrap cell's centre at ground level.
pub const GROUND_CELL: f64 = -0.5;

pub const STAT_ROBOT_COUNT: usize = 28;
pub const STAT_ROBOT_SPEED: usize = 29;
pub const STAT_ROBOT_CAPACITY: usize = 30;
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

/// How far drones fly for a load. A property of the yard, not of the player's upgrades.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DroneTrip {
    /// Horizontal distance from the crane's belt to the scrap, in metres.
    pub distance: f64,
    /// How far the scrap surface there lies below ground level, in metres.
    pub depth: f64,
    /// Speed bonus from the save that is not an upgrade.
    pub speed_factor: f64,
    /// Measured flight time over the straight path's (see the module documentation).
    pub flight_factor: f64,
}

/// `DroneTrip::flight_factor` measured in the game.
pub const FLIGHT_FACTOR: f64 = 1.75;

impl Default for DroneTrip {
    /// Drones take the nearest of 24 random spots within 20 m, which averages 7 to 8 m at the deck;
    /// spots next to a crane hook are skipped, hence 10.
    fn default() -> Self {
        DroneTrip {
            distance: 10.0,
            depth: 2.0,
            speed_factor: 1.0,
            flight_factor: FLIGHT_FACTOR,
        }
    }
}

/// What the drone upgrades make of one trip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct TripRate {
    /// Items per flight.
    pub items: f64,
    /// Seconds per flight, unloading included.
    pub seconds: f64,
    /// Loads per second of one drone that never waits.
    pub per_drone: f64,
    /// Most loads per second one crane can take from drones (they unload one after another).
    pub unload_cap: f64,
}

impl DroneTrip {
    pub fn rate(&self, stats: &[f32]) -> TripRate {
        let h = if stats[STAT_HYPER] > 0.0 { 5.0 } else { 1.0 };
        let v = (stats[STAT_ROBOT_SPEED] as f64 * self.speed_factor * h).max(0.1);
        let cap = crate::data::round_to_int(stats[STAT_ROBOT_CAPACITY]).max(1) as f64 * h;
        let items = cap.min(MAX_SITE_ITEMS);
        let surface = GROUND_CELL - self.depth.max(0.0);
        let way =
            2.0 * self.distance.max(0.0) + 2.0 * (CRUISE_HEIGHT - (surface + SITE_HOVER)) + 2.0;
        let unload = items * UNLOAD_SECONDS / h;
        let seconds = way * self.flight_factor.max(1.0) / v + LOAD_SECONDS / h + unload;
        TripRate {
            items,
            seconds,
            per_drone: items / seconds,
            unload_cap: items / (unload + QUEUE_STEP / v),
        }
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
    /// The calculated trip.
    pub trip: TripRate,
}

impl Default for DroneModel {
    fn default() -> Self {
        DroneModel {
            total: 0,
            per_crane_cap: MAX_PER_CRANE,
            per_drone: DEFAULT_PER_DRONE,
            unload_cap: 1.0 / UNLOAD_SECONDS,
            measured: false,
            trip: TripRate::default(),
        }
    }
}

impl DroneModel {
    /// `measured` is the per-drone rate from the save and the stats it was measured with: a rate
    /// is scaled by what upgrades since then (or tried out by the planner) change in the trip.
    pub fn from_stats(
        stats: &[f32],
        parked: i32,
        trip: DroneTrip,
        measured: Option<(f64, &[f32])>,
    ) -> DroneModel {
        let enabled = stats[STAT_FACTORY_DRONES] > 0.5 && stats[STAT_INFERNO] <= 0.0;
        let owned = crate::data::round_to_int(stats[STAT_ROBOT_COUNT]).max(0);
        let t = trip.rate(stats);
        let measured = measured.filter(|(r, _)| *r > 0.0);
        let per_drone = match measured {
            Some((r, then)) => r * t.per_drone / trip.rate(then).per_drone,
            None => t.per_drone,
        };
        let unload_cap = t.unload_cap;
        let cap = ((unload_cap / per_drone).ceil() as i32).clamp(1, MAX_PER_CRANE);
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
            trip: t,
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

    fn stats(speed: f32, items: f32) -> Vec<f32> {
        let mut s = vec![0.0; 160];
        s[STAT_ROBOT_COUNT] = 7.0;
        s[STAT_ROBOT_SPEED] = speed;
        s[STAT_ROBOT_CAPACITY] = items;
        s[STAT_FACTORY_DRONES] = 1.0;
        s
    }

    /// The worked example of the trip: speed 6, one item, 10 m away at ground level.
    #[test]
    fn trip_without_upgrades() {
        let t = DroneTrip {
            depth: 0.0,
            flight_factor: 1.0,
            ..Default::default()
        }
        .rate(&stats(6.0, 1.0));
        assert!((t.seconds - 10.67).abs() < 0.01, "{t:?}");
        assert!((t.per_drone - 0.0937).abs() < 0.001, "{t:?}");
    }

    #[test]
    fn upgrades_raise_the_rate() {
        let model = |s: &[f32], m| DroneModel::from_stats(s, 0, DroneTrip::default(), m);
        let (now, fast, big) = (stats(11.4, 3.0), stats(13.2, 3.0), stats(11.4, 5.0));
        let base = model(&now, None);
        // the game measured 0.26 to 0.27 per drone at these levels
        assert!(base.per_drone > 0.25 && base.per_drone < 0.28, "{base:?}");
        assert!(model(&fast, None).per_drone > base.per_drone * 1.05);
        assert!(model(&big, None).per_drone > base.per_drone * 1.3);
        // a measured rate stays as it is and grows with further upgrades
        let m = model(&now, Some((0.3, &now)));
        assert!(m.measured && (m.per_drone - 0.3).abs() < 1e-9);
        assert!(model(&big, Some((0.3, &now))).per_drone > 0.39);
    }

    #[test]
    fn dealing_follows_building_order() {
        assert_eq!(DroneModel::deal(4, &[3, 3, 1]), vec![3, 1, 0]);
        assert_eq!(DroneModel::deal(9, &[3, 3, 1]), vec![3, 3, 1]);
    }
}
