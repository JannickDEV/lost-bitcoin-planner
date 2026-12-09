//! Crane feeds. The game's `YardCraneFeed` lifts the top cell of the nearest reachable column and
//! rotates the wanted category Metal -> Plastic -> Rest via `crane.Turn` (or follows a per-crane
//! filter). Every lift is worth `Balance.craneLoadValue` (30). The yard's actual contents are not
//! known to the planner, so `MixFeed` reproduces the rotation with a configurable availability mix.

use super::{Cargo, Placed};
use serde::{Deserialize, Serialize};

/// Game-side crane feed contract (`ICraneFeed`).
pub trait CraneFeed {
    /// Pick a target; false = starved (the sim retries after 1 s).
    fn choose(&mut self, crane: usize, p: &mut Placed) -> bool;
    /// Lift at phase 0.45; None = nothing lifted.
    fn take(&mut self, crane: usize, p: &mut Placed) -> Option<Cargo>;
    /// Called instead of a drop when `p.aside` was set by `take`.
    fn put_aside(&mut self, _crane: usize, _p: &mut Placed) {}
    /// Cargo of the next drone load for `crane` (drones follow the crane's filter and never
    /// carry items cranes would put aside).
    fn drone_cargo(&mut self, _crane: usize, _p: &Placed) -> Cargo {
        Cargo::raw(0, 30.0)
    }
}

/// Share of lifts per category among what the crane can reach. With all three categories in
/// reach and no filter, the game alternates Metal, Plastic, Rest (1/3 each).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RawMix {
    pub metal: f64,
    pub plastic: f64,
    pub rest: f64,
    /// Lifts of items cranes never deliver (they are put aside); they still cost a cycle.
    pub aside: f64,
}

impl Default for RawMix {
    fn default() -> Self {
        RawMix {
            metal: 1.0 / 3.0,
            plastic: 1.0 / 3.0,
            rest: 1.0 / 3.0,
            aside: 0.0,
        }
    }
}

impl RawMix {
    pub fn normalized(&self) -> [f64; 4] {
        let s = (self.metal + self.plastic + self.rest + self.aside).max(1e-12);
        [
            self.metal / s,
            self.plastic / s,
            self.rest / s,
            self.aside / s,
        ]
    }
    /// Per-crane filter (`crane.Setting & 0xFF`: 1 = Metal, 2 = Plastic; needs the filter stat).
    pub fn filtered(cat: usize) -> RawMix {
        let mut m = RawMix {
            metal: 0.0,
            plastic: 0.0,
            rest: 0.0,
            aside: 0.0,
        };
        match cat {
            0 => m.metal = 1.0,
            1 => m.plastic = 1.0,
            _ => m.rest = 1.0,
        }
        m
    }
}

/// Deterministic largest-credit scheduler; ties resolved in the game's rotation order starting at
/// `crane.Turn`, so the default mix yields exactly Metal, Plastic, Rest, Metal, ...
pub struct MixFeed {
    pub default_mix: RawMix,
    pub filter_enabled: bool,
    pub raw_value: f64,
    /// Category mix of drone loads on unfiltered cranes (drones never put items aside).
    pub drone_mix: RawMix,
    /// Share of Rest lifts that are finds (hands-only or golden cells), see `goals::FindModel`.
    pub find_share: f64,
    credits: Vec<[f64; 4]>,
    find_credits: Vec<f64>,
    drone_credits: Vec<[f64; 3]>,
}

impl MixFeed {
    pub fn new(mix: RawMix, filter_enabled: bool, raw_value: f64) -> MixFeed {
        MixFeed {
            default_mix: mix,
            drone_mix: mix,
            filter_enabled,
            raw_value,
            find_share: 0.0,
            credits: Vec::new(),
            find_credits: Vec::new(),
            drone_credits: Vec::new(),
        }
    }

    pub fn with_drone_mix(mut self, mix: RawMix) -> MixFeed {
        self.drone_mix = mix;
        self
    }

    pub fn with_find_share(mut self, share: f64) -> MixFeed {
        self.find_share = share.clamp(0.0, 1.0);
        self
    }

    fn filter_mix(&self, p: &Placed) -> Option<[f64; 4]> {
        if self.filter_enabled {
            match p.setting & 0xFF {
                1 => return Some(RawMix::filtered(0).normalized()),
                2 => return Some(RawMix::filtered(1).normalized()),
                _ => {}
            }
        }
        None
    }

    fn mix_for(&self, p: &Placed) -> [f64; 4] {
        self.filter_mix(p)
            .unwrap_or_else(|| self.default_mix.normalized())
    }
}

impl CraneFeed for MixFeed {
    fn choose(&mut self, _crane: usize, _p: &mut Placed) -> bool {
        true
    }

    fn take(&mut self, crane: usize, p: &mut Placed) -> Option<Cargo> {
        if self.credits.len() <= crane {
            self.credits.resize(crane + 1, [0.0; 4]);
        }
        let mix = self.mix_for(p);
        let cr = &mut self.credits[crane];
        for i in 0..4 {
            cr[i] += mix[i];
        }
        // rotation order starting at the crane's wanted category, aside last
        let start = p.turn.rem_euclid(3) as usize;
        let order = [start, (start + 1) % 3, (start + 2) % 3, 3];
        let mut best = order[0];
        for &i in &order {
            if cr[i] > cr[best] + 1e-9 {
                best = i;
            }
        }
        cr[best] -= 1.0;
        let (cat, aside) = if best == 3 {
            (2usize, true)
        } else {
            (best, false)
        };
        let group = match cat {
            0 => 0,
            1 => 2,
            _ => 3,
        };
        // `YardCraneFeed.Take`: crane.Turn = (cat + 1) % 3; Aside for items cranes never deliver.
        p.turn = ((cat + 1) % 3) as i32;
        p.aside = aside;
        // `Cargo.Find(type, golden, load)`: hands-only / golden cells arrive as Rest finds.
        if cat == 2 && !aside && self.find_share > 0.0 {
            if self.find_credits.len() <= crane {
                self.find_credits.resize(crane + 1, 0.0);
            }
            let fc = &mut self.find_credits[crane];
            *fc += self.find_share;
            if *fc >= 1.0 - 1e-9 {
                *fc -= 1.0;
                return Some(Cargo {
                    scrap: Cargo::FIND_SCRAP,
                    ..Cargo::raw(group, self.raw_value)
                });
            }
        }
        Some(Cargo::raw(group, self.raw_value))
    }

    fn drone_cargo(&mut self, crane: usize, p: &Placed) -> Cargo {
        if self.drone_credits.len() <= crane {
            self.drone_credits.resize(crane + 1, [0.0; 3]);
        }
        let m = self
            .filter_mix(p)
            .unwrap_or_else(|| self.drone_mix.normalized());
        let s = (m[0] + m[1] + m[2]).max(1e-12);
        let cr = &mut self.drone_credits[crane];
        let mut best = 0;
        for i in 0..3 {
            cr[i] += m[i] / s;
            if cr[i] > cr[best] + 1e-9 {
                best = i;
            }
        }
        cr[best] -= 1.0;
        Cargo::raw([0, 2, 3][best], self.raw_value)
    }
}
