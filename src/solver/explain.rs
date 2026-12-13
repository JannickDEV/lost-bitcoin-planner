//! Human-readable reasoning: ratios, why the plan is optimal, where the next bottleneck appears.
//! Only names of buildings / upgrades already present in the plan or visible to the player are used.

use super::goals;
use super::layout::{cat_name, Blueprint};
use super::plan::{Constraints, Ctx, Plan, Sink, Source, CAT_METAL, CAT_PLASTIC, CAT_REST};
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
                && matches!(it.kind, Kind::Machine | Kind::Assembler | Kind::Vault)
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

/// Where the drone rate comes from.
pub fn drone_source(d: &crate::sim::drones::DroneModel) -> String {
    if d.measured {
        "measured by the game in your save, scaled by drone upgrades since then".into()
    } else {
        format!(
            "calculated from your drone upgrades: {:.0} item(s) per flight of {:.1} s",
            d.trip.items, d.trip.seconds
        )
    }
}

/// The refinery suggestion in words.
pub fn refinery_advice(data: &GameData, a: &super::RefineryAdvice) -> Vec<String> {
    use super::RefineryLimit as L;
    let name = data
        .building("refinery")
        .map(|b| b.name.clone())
        .unwrap_or_default();
    let supply = format!(
        "{:.1} drums/h ({})",
        a.supply.per_hour,
        if a.supply.given {
            "as you entered"
        } else {
            "from your upgrades"
        }
    );
    let why = match a.limit {
        L::NoDrums => format!(
            "your progress has no steady source of full drums and none were entered. Each one would need {:.2} drums/h and bring up to {:.0} coins/s for {:.0} coins including its line",
            a.drums_each, a.income_each, a.cost_each
        ),
        L::Drums => format!("your supply of {supply} does not last for another one"),
        L::Room => "another one does not fit on the deck or into the budget".into(),
        L::NoGain => "another one does not improve the plan".into(),
        L::Most => "more were not tried".into(),
    };
    // with other goals than coins, the suggested number need not be the one that earns most
    let chosen = a.steps.iter().find(|s| s.count == a.count);
    let richest = a
        .steps
        .iter()
        .filter(|s| s.income.is_some())
        .max_by(|x, y| x.income.unwrap_or(0.0).total_cmp(&y.income.unwrap_or(0.0)));
    let note = match (chosen.and_then(|s| s.income), richest) {
        (Some(c), Some(r)) if r.count != a.count && r.income.unwrap_or(0.0) > c * 1.01 => format!(
            ". {} would earn more coins, but {} does better on your chosen objective",
            r.count, a.count
        ),
        _ => String::new(),
    };
    let mut out = vec![format!("{name}: {} suggested; {why}{note}.", a.count)];
    if a.steps.len() > 1 {
        let steps: Vec<String> = a
            .steps
            .iter()
            .map(|s| match s.income {
                Some(i) => format!("{} = {:.0} coins/s for {:.0}", s.count, i, s.cost),
                None => format!("{} = does not fit", s.count),
            })
            .collect();
        out.push(format!(
            "{name} count compared (whole factory): {}. Each uses {:.2} drums/h of {supply}.",
            steps.join("; "),
            a.drums_each
        ));
    }
    out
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
    goals_reached: &[super::GoalResult],
    refinery: Option<&super::RefineryAdvice>,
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
    if let Some(f) = ev.income_filling {
        out.push(format!(
            "That is the income once the tool forge stage is full. While it fills, the factory makes about {f:.0} coins/s."
        ));
    }
    for t in goals_reached {
        out.push(format!(
            "Goal - {} ({}): {}, {} of the best value any plan here could reach.",
            t.goal.label(),
            t.priority.label(),
            t.value,
            pct(t.share)
        ));
    }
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
            "Drones: {} available, assigned per crane [{}]. Each drone adds {:.3} loads/s ({}); a crane takes at most {:.2} drone loads/s (one unloading drone at a time, and the belt must carry it away). Drones follow their crane's filter, so they are placed on the cranes whose loads are worth the most.",
            r.drones.total,
            d.join(", "),
            r.drones.per_drone,
            drone_source(&r.drones),
            r.drone_flow(i32::MAX)
        ));
    }
    if let Some(a) = refinery {
        out.extend(refinery_advice(data, a));
    } else if plan.extras.refineries > 0 {
        let supply = cons.goals.drums_per_hour.unwrap_or(r.drums.per_hour);
        if plan.extras.drums_per_hour > supply + 1e-6 {
            out.push(format!(
                "Warning: the refineries need {:.2} drums/h, but your supply is {supply:.2}. The income below assumes they never run dry.",
                plan.extras.drums_per_hour
            ));
        }
    }
    // lines and ratios
    let pname = |key: (i32, i32, i32)| -> String {
        goals::product_name(data, key).unwrap_or_else(|| "raw scrap".into())
    };
    let ending = |lp: &super::plan::LinePlan| -> String {
        let name = pname(lp.product);
        let sold = format!("{} at {:.2} coins each", name, r.sale(lp.value));
        let first = pname(lp.first_product());
        let mut t = match (lp.sink, lp.forge_tap) {
            (Sink::Assembly(_), true) => format!(
                "a splitter sends {first} to the tool forge while it needs them, the rest feeds the assembly bank ({name}); what that cannot take is sold"
            ),
            (Sink::Assembly(_), false) => {
                format!("feeds the assembly bank ({name}); what it cannot take is sold")
            }
            (_, true) => format!(
                "a splitter sends {first} to the tool forge while it needs them, the rest is sold"
            ),
            _ => format!("sold as {sold}"),
        };
        for &s in &lp.mid_taps {
            let part = pname(lp.product_after(s));
            let at = data
                .building(&lp.stages[s].def)
                .map(|b| b.name.clone())
                .unwrap_or_default();
            t += &format!(
                "; a splitter behind the {at} stage sends {part} to the tool forge while it needs them"
            );
        }
        t
    };
    // printers that start with another job
    for l in plan.groups.iter().flat_map(|g| &g.lines) {
        if let Some(s) = l.stages.last().filter(|s| s.first_setting.is_some()) {
            let name = data
                .building(&s.def)
                .map(|b| b.name.clone())
                .unwrap_or_default();
            let line = format!(
                "Switch once: start the {}x {name} on {} until the forge has enough of them, then set them to {}. The income above is for {}.",
                s.count,
                pname(l.first_product()),
                pname(l.product),
                pname(l.product)
            );
            out.insert(1, line);
        }
    }
    for (g, gp) in plan.groups.iter().enumerate() {
        let rate: f64 = gp.lines.iter().map(|l| l.rate).sum();
        match gp.source {
            Source::Cranes => out.push(format!(
                "Group {}: {} crane(s), {:.3} loads/s on one trunk belt ({} of the {:.2} items/s belt limit){}.",
                g + 1,
                gp.cranes.len(),
                rate,
                pct(rate / r.belt_capacity()),
                r.belt_capacity(),
                if gp.filter.is_none() { ", sorted by category" } else { ", filtered (no sorter needed)" }
            )),
            Source::Refinery { count, setting } => {
                let refinery = data
                    .building("refinery")
                    .map(|b| b.name.clone())
                    .unwrap_or_default();
                out.push(format!(
                    "Group {}: {count}x {refinery} making {} ({:.3} items/s, {:.2} drums/h in total){}.",
                    g + 1,
                    pname(if setting == 1 { (3, 3, 0) } else { (1, 2, 0) }),
                    rate,
                    plan.extras.drums_per_hour,
                    if r.drums.automatic {
                        "; drums arrive automatically"
                    } else {
                        "; each holds 3 drums, so refill them by hand"
                    }
                ));
            }
        }
        for (l, lp) in gp.lines.iter().enumerate() {
            if lp.stages.is_empty() {
                out.push(format!(
                    "  {}: {:.3}/s {}.",
                    cat_name(lp.cat),
                    lp.rate,
                    ending(lp)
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
                "  {}: {:.3}/s -> {} -> {}.",
                cat_name(lp.cat),
                lp.rate,
                parts.join(" -> "),
                ending(lp)
            ));
        }
    }
    let ex = &plan.extras;
    // assembly bank
    if let Some(a) = &plan.assembly {
        let asm = data
            .building("assembly")
            .map(|b| b.name.clone())
            .unwrap_or_default();
        let job = &data.factory.job_lists.assembly[a.job];
        let ins: Vec<String> = job
            .inputs
            .iter()
            .map(|i| {
                data.products
                    .iter()
                    .find(|p| p.id == i.product)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| i.product.clone())
            })
            .collect();
        let sim_rate = if ev.assembled > 0.0 {
            format!(", sim {:.1}/h", ev.assembled * 3600.0)
        } else {
            String::new()
        };
        out.push(format!(
            "Assembly: {}x {asm} making {} from {} ({:.1} s each). Planned {:.1} parts/h{sim_rate}, sold at {:.2} coins{}. Each feed passes one splitter per plant, so a plant takes what it needs and the rest flows on to a seller.",
            a.count,
            pname(a.product),
            ins.join(" + "),
            a.cycle,
            a.rate * 3600.0,
            r.sale(a.value),
            if a.forge_tap { "; a splitter sends some to the tool forge" } else { "" }
        ));
    }
    // finds and vaults
    if ex.finds_per_hour <= 0.0 && ex.filtered_cranes > 0 {
        out.push(format!(
            "Finds: all {} cranes are filtered, so finds are set aside next to the cranes (not burned); no vault is needed. Pick them up by hand.",
            ex.filtered_cranes
        ));
    } else if ex.finds_per_hour > 0.0 {
        let mut t = format!(
            "Finds: about {:.1} per hour reach the belts ({:.1} of them USB sticks), estimated from the scrap spawn tables over the {} cell rows your cranes dig",
            ex.finds_per_hour,
            ex.sticks_per_hour,
            ctx.finds.reach_cells
        );
        if ex.vaults > 0 {
            let vault = data
                .building("vault")
                .map(|b| b.name.clone())
                .unwrap_or_default();
            t += &format!(
                ". {}x {vault} in front of the Rest seller catch them ({} places each{}).",
                ex.vaults,
                ex.vault_places,
                ex.vault_full_hours
                    .map(|h| format!(
                        ", full after about {}; a full vault stops its line until you take items out",
                        fmt_secs(h * 3600.0)
                    ))
                    .unwrap_or_default()
            );
            if ev.finds_sold > 0.0 {
                t += " Warning: the simulation still saw finds reach a seller.";
            }
        } else if ex.finds_burned_per_hour > 0.0 {
            t += ". No vault is planned, so they are sold with the Rest scrap.";
        } else {
            t += ".";
        }
        if ex.filtered_cranes > 0 {
            t += &format!(
                " {} filtered crane(s) set finds aside next to the crane instead (they are not burned).",
                ex.filtered_cranes
            );
        }
        out.push(t);
    }
    // tool forge
    if let Some(ft) = &ctx.forge {
        if cons.goals.forge {
            let forge = data
                .building("forge")
                .map(|b| b.name.clone())
                .unwrap_or_default();
            if ft.line.ready {
                out.push(format!(
                    "{forge}: the current stage has everything it needs; finish it at the forge, then plan again."
                ));
            } else {
                let parts: Vec<String> = ex
                    .forge
                    .iter()
                    .map(|f| {
                        let what = f.product.map(pname).unwrap_or_else(|| {
                            goals::forge_good_label(data, ctx, f.good, ft.line.pv)
                        });
                        if f.per_hour > 0.0 {
                            format!(
                                "{} {what}: {:.1}/h -> {}",
                                f.remaining,
                                f.per_hour,
                                fmt_secs(f.remaining as f64 / f.per_hour * 3600.0)
                            )
                        } else {
                            format!("{} {what}: not supplied by this layout", f.remaining)
                        }
                    })
                    .collect();
                out.push(format!(
                    "{forge} (current stage \"{}\"): {}.{}",
                    ft.name,
                    parts.join("; "),
                    match ex.forge_eta_hours {
                        Some(h) => format!(
                            " Stage filled in about {}; after that the same lines sell everything.",
                            fmt_secs(h * 3600.0)
                        ),
                        None => " Plan again once the supplied goods are done, or add a line (e.g. a refinery) for the rest.".into(),
                    }
                ));
            }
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
            Some(si) => format!(
                "{} = {:.2}/s for {:.0}{}",
                c.label,
                si,
                c.cost,
                if c.note.starts_with("a forge") {
                    format!(" ({})", c.note)
                } else {
                    String::new()
                }
            ),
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

/// Lines about the upgrades bought before building.
pub fn shopping(s: &super::shop::Shopping, building_cost: f64) -> Vec<String> {
    let mut parts: Vec<(String, i32, i32, f64)> = Vec::new();
    for p in &s.purchases {
        match parts.iter_mut().find(|(n, ..)| *n == p.name) {
            Some(e) => {
                e.2 = e.2.max(p.level);
                e.3 += p.cost;
            }
            None => parts.push((p.name.clone(), p.level, p.level, p.cost)),
        }
    }
    let list = parts
        .iter()
        .map(|(n, a, b, c)| {
            if a == b {
                format!("{n} level {b} ({c:.0})")
            } else {
                format!("{n} levels {a}-{b} ({c:.0})")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    vec![format!(
        "Upgrades first: buy {list}, {:.0} in all, then build for {building_cost:.0}. Calculated {} {} instead of {} without the upgrades for the same coins.",
        s.spent,
        fmt_measure(s.after),
        s.unit,
        fmt_measure(s.before)
    )]
}

fn fmt_measure(v: f64) -> String {
    if v.abs() >= 100.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.2}")
    }
}

/// One line per roadmap step.
pub fn roadmap(steps: &[super::shop::RoadStep]) -> Vec<String> {
    let mut t = 0.0;
    steps
        .iter()
        .enumerate()
        .map(|(i, r)| {
            t += r.wait_seconds;
            let what = match &r.purchase {
                Some(p) if r.cost > p.cost + 0.5 => format!(
                    "buy {} level {} ({:.0}) and grow the factory to {:.0}",
                    p.name, p.level, p.cost, r.factory_budget
                ),
                Some(p) => format!("buy {} level {}", p.name, p.level),
                None => format!("grow the factory to {:.0}", r.factory_budget),
            };
            format!(
                "{}. Save {:.0} ({}, after {} in all), {what}: {:.0} coins/s ({:.1}k/min).",
                i + 1,
                r.cost,
                fmt_secs(r.wait_seconds),
                fmt_secs(t),
                r.income,
                r.income * 0.06
            )
        })
        .collect()
}
