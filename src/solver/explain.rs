//! Human-readable reasoning: ratios, why the plan is optimal, where the next bottleneck appears.
//! Only names of buildings / upgrades already present in the plan or visible to the player are used.

use super::layout::{cat_name, Blueprint};
use super::plan::{Constraints, Ctx, Plan, CAT_METAL, CAT_PLASTIC, CAT_REST};
use super::validate::Eval;
use super::{Candidate, UpgradeRoi};
use crate::data::{GameData, Kind};

/// Measured mean utilisation of the machines of (group, line, stage).
pub fn stage_util(bp: &Blueprint, ev: &Eval, g: usize, l: usize, s: usize) -> Option<f64> {
    let v: Vec<f64> = bp
        .items
        .iter()
        .enumerate()
        .filter(|(_, it)| {
            it.group == g
                && it.line == l
                && it.stage == s
                && matches!(it.kind, Kind::Machine | Kind::Assembler)
        })
        .map(|(i, _)| ev.items.get(i).map(|x| x.util).unwrap_or(0.0))
        .collect();
    if v.is_empty() {
        None
    } else {
        Some(v.iter().sum::<f64>() / v.len() as f64)
    }
}

/// A stage that limits throughput in the simulation (cranes backed up, or machines ~100 % busy).
pub fn saturated_stage(plan: &Plan, bp: &Blueprint, ev: &Eval) -> Option<(usize, usize, usize)> {
    let mut best: Option<((usize, usize, usize), f64)> = None;
    for (g, gp) in plan.groups.iter().enumerate() {
        for (l, lp) in gp.lines.iter().enumerate() {
            for s in 0..lp.stages.len() {
                if let Some(u) = stage_util(bp, ev, g, l, s) {
                    if u >= 0.95 && best.map(|b| u > b.1).unwrap_or(true) {
                        best = Some(((g, l, s), u));
                    }
                }
            }
        }
    }
    match best {
        Some((k, u)) if ev.max_crane_blocked > 0.02 || u >= 0.985 => Some(k),
        _ => None,
    }
}

fn pct(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

pub fn fmt_secs(s: f64) -> String {
    if !s.is_finite() {
        return "never".into();
    }
    if s < 120.0 {
        format!("{s:.0} s")
    } else if s < 7200.0 {
        format!("{:.1} min", s / 60.0)
    } else {
        format!("{:.1} h", s / 3600.0)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn explain(
    data: &GameData,
    ctx: &Ctx,
    plan: &Plan,
    bp: &Blueprint,
    ev: &Eval,
    cost: f64,
    cons: &Constraints,
    cands: &[Candidate],
    ups: &[UpgradeRoi],
) -> Vec<String> {
    let r = &ctx.rates;
    let mut out = Vec::new();
    out.push(format!(
        "Objective: {}. Simulated {:.2} coins/s ({:.1}/min), {:.3} loads/s delivered ({:.3} by cranes, {:.3} by drones). New buildings cost {:.0}{}.",
        cons.objective.label(),
        ev.income,
        ev.income * 60.0,
        ev.scrap,
        ev.crane_loads,
        ev.drone_loads,
        cost,
        cons.budget.map(|b| format!(" of a {b:.0} budget")).unwrap_or_default()
    ));
    // cranes, filters, drones
    let nm = plan
        .cranes
        .iter()
        .filter(|c| c.filter == Some(CAT_METAL))
        .count();
    let np = plan
        .cranes
        .iter()
        .filter(|c| c.filter == Some(CAT_PLASTIC))
        .count();
    out.push(format!(
        "Cranes: {} (cycle {:.3} s = {:.4} loads/s each){}.",
        plan.cranes.len(),
        r.crane_period,
        1.0 / r.crane_period,
        if nm + np > 0 {
            format!(
                "; filters: {nm} Metal, {np} Plastic, {} unfiltered",
                plan.cranes.len() - nm - np
            )
        } else {
            String::new()
        }
    ));
    if nm + np > 0 {
        out.push(format!(
            "Filtered cranes are assumed to find their category on top {:.0}% of the time (the rest of their lifts are put aside). This depends on the scrap heap around each crane; lower it with --filter-hit / the filter slider if your cranes dig a lot.",
            r.filter_hit * 100.0
        ));
    }
    if r.drones.total > 0 {
        let d: Vec<String> = plan.cranes.iter().map(|c| c.drones.to_string()).collect();
        out.push(format!(
            "Drones: {} available, assigned per crane [{}]. Each drone adds {:.3} loads/s ({}); a crane takes at most {:.2} drone loads/s (one unloading drone at a time). Drones follow their crane's filter, so they are placed on the cranes whose loads are worth the most.",
            r.drones.total,
            d.join(", "),
            r.drones.per_drone,
            if r.drones.measured { "rate measured by the game in your save" } else { "the game's default estimate" },
            r.drones.unload_cap
        ));
    }
    // lines and ratios
    for (g, gp) in plan.groups.iter().enumerate() {
        let rate: f64 = gp.lines.iter().map(|l| l.rate).sum();
        out.push(format!(
            "Group {}: {} crane(s), {:.3} loads/s on one trunk belt ({} of the {:.2} items/s belt limit){}.",
            g + 1,
            gp.cranes.len(),
            rate,
            pct(rate / r.belt_capacity()),
            r.belt_capacity(),
            if gp.filter.is_none() { ", sorted by category" } else { ", filtered (no sorter needed)" }
        ));
        for (l, lp) in gp.lines.iter().enumerate() {
            if lp.stages.is_empty() {
                out.push(format!(
                    "  {}: {:.3}/s sold raw at {:.2} coins each.",
                    cat_name(lp.cat),
                    lp.rate,
                    r.sale(lp.value)
                ));
                continue;
            }
            let mut parts = Vec::new();
            for (s, st) in lp.stages.iter().enumerate() {
                let name = data
                    .building(&st.def)
                    .map(|b| b.name.clone())
                    .unwrap_or_default();
                let need = st.in_rate * st.cycle;
                let sim = stage_util(bp, ev, g, l, s)
                    .map(|u| format!(", sim {}", pct(u)))
                    .unwrap_or_default();
                parts.push(format!(
                    "{}x {} ({:.2} s/item, needs {:.2} -> {}{})",
                    st.count,
                    name,
                    st.cycle,
                    need,
                    pct(st.util),
                    sim
                ));
            }
            out.push(format!(
                "  {}: {:.3}/s -> {} -> sold at {:.2} coins each.",
                cat_name(lp.cat),
                lp.rate,
                parts.join(" -> "),
                r.sale(lp.value)
            ));
        }
    }
    // why optimal
    let mut why = Vec::new();
    for cat in [CAT_METAL, CAT_PLASTIC] {
        let opts = ctx.terminal_options(cat);
        let vals: Vec<String> = opts
            .iter()
            .map(|&(n, j)| {
                let l = ctx.line(cat, 0.0, n, j);
                format!("{:.2}", r.sale(l.value))
            })
            .collect();
        why.push(format!("{} per load: {}", cat_name(cat), vals.join(" / ")));
    }
    why.push(format!(
        "{} per load: {:.2}",
        cat_name(CAT_REST),
        r.sale(r.raw_value)
    ));
    out.push(format!(
        "Why this plan: every crane cycle is worth the same raw load, so income = loads/s x value per load. Unlocked value per load by processing depth - {}. Machine counts are the minimum ceil(rate x cycle / {:.0}%) that keeps every stage below saturation, refined until the exact simulation shows no backlog.",
        why.join("; "),
        super::plan::TARGET_UTIL * 100.0
    ));
    let alts: Vec<String> = cands
        .iter()
        .take(6)
        .map(|c| match c.sim_income {
            Some(si) => format!("{} = {:.2}/s for {:.0}", c.label, si, c.cost),
            None => format!("{} ({})", c.label, c.note),
        })
        .collect();
    if !alts.is_empty() {
        out.push(format!("Simulated alternatives: {}.", alts.join("; ")));
    }
    // next bottleneck
    let mut limits: Vec<(f64, String)> = Vec::new();
    for (g, gp) in plan.groups.iter().enumerate() {
        let rate: f64 = gp.lines.iter().map(|l| l.rate).sum();
        if rate > 0.0 {
            limits.push((
                r.belt_capacity() / rate - 1.0,
                format!("group {} trunk belt", g + 1),
            ));
        }
        for lp in &gp.lines {
            for st in &lp.stages {
                let need = st.in_rate * st.cycle;
                if need > 0.0 {
                    let name = data
                        .building(&st.def)
                        .map(|b| b.name.clone())
                        .unwrap_or_default();
                    limits.push((
                        st.count as f64 / need - 1.0,
                        format!("group {} {} {} stage", g + 1, cat_name(lp.cat), name),
                    ));
                }
            }
            if lp.rate > 0.0 {
                limits.push((
                    r.belt_capacity() / lp.rate - 1.0,
                    format!("group {} {} line belts", g + 1, cat_name(lp.cat)),
                ));
            }
        }
    }
    limits.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    if let Some((h, what)) = limits.first() {
        out.push(format!(
            "Next bottleneck: the {} saturates first, once supply rises by {:.0}% (another crane, drone or crane-speed level). Until then cranes and drones are the limit.",
            what,
            (h * 100.0).max(0.0)
        ));
    }
    if ev.max_crane_blocked > 0.02 {
        out.push(format!(
            "Note: a crane waited {:.1}% of the time for its exit cell{}.",
            ev.max_crane_blocked * 100.0,
            if r.drones.total > 0 {
                " (crane drops and drone hand-overs share that cell, as in the game)"
            } else {
                ""
            }
        ));
    }
    if let Some(u) = ups.first() {
        out.push(format!(
            "Best visible next upgrade: {} - cost {:.0}, +{:.2} coins/s, pays back in {}.",
            u.name,
            u.cost,
            u.gain_per_second,
            fmt_secs(u.payback_seconds)
        ));
    }
    out
}
