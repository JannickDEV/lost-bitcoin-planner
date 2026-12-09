//! Deck geometry: buildable cells, zones, light masts, elevator landing and crane edge rules.
//! Provenance: FactoryDeck (ZoneOf @0x12C4500, ZoneOfPlace @0x12C4460, IsLanding @0x12C3380,
//! CanBuildOn @0x12C2FC0), FactorySite.IsMast/MakeMasts, FactoryManager.WhyNot @0x12FE5D0,
//! YardCraneFeed.NearestEdge @0x1340350 / TooClose @0x1342A00.

use crate::data::GameData;

#[derive(Debug, Clone)]
pub struct Deck {
    pub w: i32,
    pub h: i32,
    pub open_zones: i32,
    pub north_first: bool,
    pub zone: Vec<i32>,
    pub mast: Vec<bool>,
    pub landing: Vec<bool>,
    /// `CanBuildOn && !IsMast`.
    pub buildable: Vec<bool>,
    world_min_x: f32,
    world_min_z: f32,
    max_edge: f32,
    min_spacing: f32,
    south_min_abs_x: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    North,
    East,
    West,
    South,
}

impl Edge {
    /// Rotation that makes a crane's output face into the deck.
    pub fn inward_rot(self) -> i32 {
        match self {
            Edge::North => 2,
            Edge::East => 3,
            Edge::West => 1,
            Edge::South => 0,
        }
    }
}

impl Deck {
    pub fn new(data: &GameData, open_zones: i32, north_first: bool) -> Deck {
        let r = &data.factory.deck;
        let w = data.factory.sim.size_x;
        let h = data.factory.sim.size_z;
        let n = (w * h) as usize;
        let mut d = Deck {
            w,
            h,
            open_zones,
            north_first,
            zone: vec![0; n],
            mast: vec![false; n],
            landing: vec![false; n],
            buildable: vec![false; n],
            world_min_x: r.world_min_x,
            world_min_z: r.world_min_z,
            max_edge: data.factory.placement.crane_max_edge_distance,
            min_spacing: data.factory.placement.crane_min_spacing,
            south_min_abs_x: data.factory.placement.crane_south_edge_min_abs_x,
        };
        let m = &r.masts_world;
        let mut masts: Vec<(f32, f32)> = m.corners.iter().map(|c| (c[0], c[1])).collect();
        masts.extend(m.north_x.iter().map(|&x| (x, m.north_z)));
        masts.extend(m.south_x.iter().map(|&x| (x, m.south_z)));
        for z in 0..h {
            for x in 0..w {
                let i = (z * w + x) as usize;
                d.zone[i] = d.zone_of(
                    x,
                    z,
                    r.start_min_x,
                    r.start_max_x,
                    r.zone_width,
                    r.zone_split_z,
                );
                d.landing[i] = z >= r.landing.z0
                    && z <= r.landing.z1
                    && x >= r.landing.x0
                    && x <= r.landing.x1;
                let wx = x as f32 + d.world_min_x;
                let wz = z as f32 + d.world_min_z;
                d.mast[i] = masts.iter().any(|&(mx, mz)| {
                    mx + m.foot > wx
                        && wx + 1.0 > mx - m.foot
                        && mz + m.foot > wz
                        && wz + 1.0 > mz - m.foot
                });
                d.buildable[i] = d.zone[i] <= open_zones && !d.landing[i] && !d.mast[i];
            }
        }
        d
    }

    fn zone_of(&self, x: i32, z: i32, smin: i32, smax: i32, zw: i32, split: i32) -> i32 {
        if x >= smin && x < smax {
            return 0;
        }
        let west = if x < smin { 1 } else { 0 };
        let strip = if west == 1 {
            (smin - 1 - x) / zw
        } else {
            (x - smax) / zw
        };
        let north = z >= split;
        west + if north == self.north_first { 1 } else { 3 } + 4 * strip
    }

    #[inline]
    pub fn idx(&self, x: i32, z: i32) -> usize {
        (z * self.w + x) as usize
    }
    #[inline]
    pub fn in_bounds(&self, x: i32, z: i32) -> bool {
        x >= 0 && z >= 0 && x < self.w && z < self.h
    }
    pub fn can_build(&self, x: i32, z: i32) -> bool {
        self.in_bounds(x, z) && self.buildable[self.idx(x, z)]
    }
    /// The sim's `Allowed` delegate (zones + landing; masts are a separate WhyNot check).
    pub fn allowed_mask(&self) -> Vec<bool> {
        (0..self.w * self.h)
            .map(|i| self.zone[i as usize] <= self.open_zones && !self.landing[i as usize])
            .collect()
    }

    /// World-space centre of a footprint (`FactoryManager.WhyNot` crane branch).
    pub fn world_center(&self, x: i32, z: i32, fx: i32, fz: i32) -> (f32, f32) {
        (
            x as f32 + self.world_min_x + fx as f32 * 0.5,
            z as f32 + self.world_min_z + fz as f32 * 0.5,
        )
    }

    /// `YardCraneFeed.NearestEdge`: returns (distance, edge).
    pub fn nearest_edge(&self, cx: f32, cz: f32) -> (f32, Edge) {
        let max_x = self.world_min_x + self.w as f32; // 38
        let max_z = self.world_min_z + self.h as f32; // 54
        let mut d = max_z - cz;
        let mut e = Edge::North;
        if max_x - cx < d {
            d = max_x - cx;
            e = Edge::East;
        }
        if cx - self.world_min_x < d {
            d = cx - self.world_min_x;
            e = Edge::West;
        }
        if cz - self.world_min_z < d && cx.abs() > self.south_min_abs_x {
            d = cz - self.world_min_z;
            e = Edge::South;
        }
        (d, e)
    }

    pub fn crane_edge_ok(&self, x: i32, z: i32, fx: i32, fz: i32) -> Option<Edge> {
        let (cx, cz) = self.world_center(x, z, fx, fz);
        let (d, e) = self.nearest_edge(cx, cz);
        if d > self.max_edge {
            None
        } else {
            Some(e)
        }
    }

    /// `YardCraneFeed.TooClose`: xz distance < 9.99.
    pub fn cranes_too_close(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        let dx = a.0 - b.0;
        let dz = a.1 - b.1;
        (dx * dx + dz * dz).sqrt() < self.min_spacing
    }

    pub fn buildable_count(&self) -> usize {
        self.buildable.iter().filter(|&&b| b).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_layout_matches_notes() {
        let d = GameData::load_embedded().unwrap();
        let deck = Deck::new(&d, 0, true);
        // start zone 16 x 45 minus 6 landing cells minus masts in its rows
        let start: usize = (0..45)
            .flat_map(|z| (30..46).map(move |x| (x, z)))
            .filter(|&(x, z)| deck.can_build(x, z))
            .count();
        let masts_in_start = (0..45)
            .flat_map(|z| (30..46).map(move |x| (x, z)))
            .filter(|&(x, z)| deck.mast[deck.idx(x, z)])
            .count();
        assert_eq!(start + masts_in_start, 720 - 6);
        let full = Deck::new(&d, 1, true);
        assert_eq!(full.zone[full.idx(46, 30)], 1); // east-north
        assert_eq!(full.zone[full.idx(25, 30)], 2); // west-north
        assert_eq!(full.zone[full.idx(50, 5)], 3);
        assert!(
            deck.landing[deck.idx(41, 0)]
                && deck.landing[deck.idx(43, 1)]
                && !deck.landing[deck.idx(44, 0)]
        );
        // corner mast cells
        assert!(deck.mast[deck.idx(0, 0)] && deck.mast[deck.idx(75, 44)]);
    }

    #[test]
    fn crane_edge_rule() {
        let d = GameData::load_embedded().unwrap();
        let deck = Deck::new(&d, 0, true);
        // 3x2 crane on north edge: centre z = z + 9 + 1 -> needs z >= 36
        assert_eq!(deck.crane_edge_ok(30, 36, 3, 2), Some(Edge::North));
        assert_eq!(deck.crane_edge_ok(30, 35, 3, 2), None);
        // south edge in the middle (|x| <= 15) is not an edge
        assert_eq!(deck.crane_edge_ok(36, 0, 3, 2), None);
    }
}
