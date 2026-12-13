//! Text and JSON output: ASCII deck diagram and machine-readable blueprint.

use crate::data::{GameData, Kind};
use crate::solver::deck::Deck;
use crate::solver::layout::Blueprint;
use crate::solver::Solution;
use serde::Serialize;

/// Map glyph of a building id (only ids present in the blueprint are ever listed).
pub fn glyph(def: &str, kind: Kind, rot: i32) -> char {
    match kind {
        Kind::Belt => ['^', '>', 'v', '<'][(rot & 3) as usize],
        Kind::Splitter => '%',
        Kind::Sorter => '#',
        Kind::Merger => '+',
        Kind::Crossing => '*',
        Kind::Bridge => '=',
        Kind::Crane => 'C',
        Kind::Seller => '$',
        Kind::Vault => 'V',
        Kind::Forge => 'G',
        Kind::Refinery => 'O',
        Kind::Assembler => {
            if def == "hightech" {
                'T'
            } else {
                'A'
            }
        }
        Kind::Machine => match def {
            "shredder" => 'R',
            "smelter" => 'E',
            "mill" => 'I',
            "former" => 'F',
            "extruder" => 'X',
            "printer" => 'P',
            _ => 'M',
        },
        Kind::Unused => '?',
    }
}

/// ASCII diagram; north (high z) at the top, x to the right. Shows only the open part of the deck.
pub fn ascii(data: &GameData, deck: &Deck, bp: &Blueprint) -> String {
    let w = deck.w;
    let h = deck.h;
    let mut g = vec![vec![' '; w as usize]; h as usize];
    for z in 0..h {
        for x in 0..w {
            let i = deck.idx(x, z);
            g[z as usize][x as usize] = if deck.landing[i] {
                '_'
            } else if deck.mast[i] && deck.zone[i] <= deck.open_zones {
                'o'
            } else if deck.zone[i] <= deck.open_zones {
                '.'
            } else {
                ' '
            };
        }
    }
    for &(x, z) in &bp.keepouts {
        if deck.in_bounds(x, z) && g[z as usize][x as usize] == '.' {
            g[z as usize][x as usize] = 'k';
        }
    }
    for it in &bp.items {
        let b = match data.building(&it.def) {
            Some(b) => b,
            None => continue,
        };
        let (fx, fz) = if it.rot & 1 == 1 {
            (b.size_z, b.size_x)
        } else {
            (b.size_x, b.size_z)
        };
        let c = glyph(&it.def, it.kind, it.rot);
        for z in it.z..it.z + fz {
            for x in it.x..it.x + fx {
                if deck.in_bounds(x, z) {
                    g[z as usize][x as usize] = c;
                }
            }
        }
    }
    // crop to the used / open columns
    let (mut x0, mut x1) = (w, -1);
    for z in 0..h {
        for x in 0..w {
            if g[z as usize][x as usize] != ' ' {
                x0 = x0.min(x);
                x1 = x1.max(x);
            }
        }
    }
    if x1 < x0 {
        return String::from("(no open deck area)\n");
    }
    let mut s = String::new();
    s.push_str(&format!("     x={x0}..{x1} (north up)\n"));
    for z in (0..h).rev() {
        s.push_str(&format!("z{:>3} ", z));
        for x in x0..=x1 {
            s.push(g[z as usize][x as usize]);
        }
        s.push('\n');
    }
    // legend of what is present
    let mut legend: Vec<(char, String)> = Vec::new();
    for it in &bp.items {
        let c = glyph(&it.def, it.kind, it.rot);
        let name = if it.kind == Kind::Belt {
            "belt (arrow = direction)".to_string()
        } else {
            data.building(&it.def)
                .map(|b| b.name.clone())
                .unwrap_or_default()
        };
        let c = if it.kind == Kind::Belt { '>' } else { c };
        if !legend.iter().any(|l| l.0 == c) {
            legend.push((c, name));
        }
    }
    legend.sort();
    s.push_str("Legend: ");
    let mut parts: Vec<String> = legend.iter().map(|(c, n)| format!("{c} {n}")).collect();
    parts.push(". free".into());
    parts.push("k keep empty".into());
    parts.push("o mast".into());
    parts.push("_ landing".into());
    s.push_str(&parts.join(", "));
    s.push('\n');
    s
}

#[derive(Serialize)]
struct JsonItem<'a> {
    building: &'a str,
    name: String,
    x: i32,
    z: i32,
    rot: i32,
    setting: i32,
    /// Setting to start with until the tool forge stage is full.
    #[serde(skip_serializing_if = "Option::is_none")]
    first_setting: Option<i32>,
    role: &'a str,
    fixed: bool,
}

#[derive(Serialize)]
struct JsonOut<'a> {
    game: &'a str,
    objective: &'static str,
    /// Results of combined goals.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    goals: &'a [crate::solver::GoalResult],
    coins_per_second: f64,
    /// Income while the tool forge stage fills, if the layout feeds it.
    #[serde(skip_serializing_if = "Option::is_none")]
    coins_per_second_filling: Option<f64>,
    scrap_per_second: f64,
    crane_loads_per_second: f64,
    drone_loads_per_second: f64,
    cost: f64,
    budget: Option<f64>,
    deck: (i32, i32),
    rotation_note: &'static str,
    crane_settings_note: &'static str,
    buildings: Vec<JsonItem<'a>>,
    keep_empty: &'a [(i32, i32)],
    drones_per_crane: Vec<i32>,
    /// Suggested number of refineries and what every tried number brings.
    refineries: Option<&'a crate::solver::RefineryAdvice>,
    violations: &'a [String],
    explanation: &'a [String],
    next_upgrades: Vec<(String, f64, f64, f64)>,
}

pub fn json(data: &GameData, sol: &Solution) -> String {
    let out = JsonOut {
        game: &data.game.name,
        objective: sol.objective.label(),
        goals: &sol.tradeoff,
        coins_per_second: sol.eval.income,
        coins_per_second_filling: sol.eval.income_filling,
        scrap_per_second: sol.eval.scrap,
        crane_loads_per_second: sol.eval.crane_loads,
        drone_loads_per_second: sol.eval.drone_loads,
        cost: sol.cost,
        budget: sol.budget,
        deck: (sol.blueprint.width, sol.blueprint.height),
        rotation_note: "rot 0 = output towards +z (north), 1 = +x (east), 2 = -z, 3 = -x; (x, z) is the footprint's minimum corner",
        crane_settings_note: "crane setting = filter (1 Metal, 2 Plastic, 0 none) | drones << 8",
        buildings: sol
            .blueprint
            .items
            .iter()
            .map(|i| JsonItem {
                building: &i.def,
                name: data.building(&i.def).map(|b| b.name.clone()).unwrap_or_default(),
                x: i.x,
                z: i.z,
                rot: i.rot,
                setting: i.setting,
                first_setting: i.first_setting,
                role: &i.role,
                fixed: i.fixed,
            })
            .collect(),
        keep_empty: &sol.blueprint.keepouts,
        drones_per_crane: sol.plan.cranes.iter().map(|c| c.drones).collect(),
        refineries: sol.refinery.as_ref(),
        violations: &sol.violations,
        explanation: &sol.explanation,
        next_upgrades: sol.upgrades.iter().take(5).map(|u| (u.name.clone(), u.cost, u.gain_per_second, u.payback_seconds)).collect(),
    };
    serde_json::to_string_pretty(&out).unwrap_or_default()
}

/// Lines describing what writing a plan into the save changed.
pub fn write_report(r: &crate::save::write::WriteReport) -> Vec<String> {
    let mut v = vec![format!(
        "Save written: {}. Removed {} building(s){}, placed {} for {:.0}{}{}. Coins {:.0} -> {:.0}.",
        r.path.display(),
        r.removed,
        if r.refund > 0.0 { format!(" (+{:.0} refund)", r.refund) } else { String::new() },
        r.placed,
        r.buildings_cost,
        if r.kept > 0 { format!(", kept {} crane(s)", r.kept) } else { String::new() },
        if r.upgrades_cost > 0.0 {
            format!(
                ", bought {} for {:.0}",
                r.upgrades
                    .iter()
                    .map(|(n, a, b)| format!("{n} {a}->{b}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                r.upgrades_cost
            )
        } else {
            String::new()
        },
        r.coins_before,
        r.coins_after
    )];
    if r.drones_unparked > 0 {
        v.push(format!(
            "{} parked drone(s) were put back to work for the cranes.",
            r.drones_unparked
        ));
    }
    v.extend(r.notes.iter().cloned());
    v.push(format!(
        "Backup of the old save: {}. Start the game and load the save to see the new factory.",
        r.backup.display()
    ));
    v
}
