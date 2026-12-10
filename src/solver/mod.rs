//! Solver: rate model, plan enumeration, spatial layout, validation and evaluation.
//!
//! Pipeline: `plan::enumerate` ranks analytic candidates -> `layout::layout` places them ->
//! `validate::check` proves the rules -> `validate::evaluate` measures them in the exact sim ->
//! the best measured candidate wins; `explain` documents why.

pub mod deck;
pub mod explain;
pub mod goals;
pub mod layout;
pub mod plan;
pub mod validate;

use crate::data::GameData;
use crate::progression::{PlayerState, Progression, Visibility};
use crate::sim::RawMix;
use deck::Deck;
use layout::Blueprint;
use plan::{Constraints, Ctx, Metrics, MixGoal, Objective, Plan, Priority, Score};
use serde::Serialize;
use validate::{Eval, SimParams};

#[derive(Debug, Clone, Serialize)]
pub struct Options {
    pub constraints: Constraints,
    pub sim: SimParams,
    /// How many analytic candidates are laid out and simulated.
    pub candidates: usize,
    pub mix: RawMix,
    pub filter_hit: f64,
    /// Compute payback of the visible next upgrades.
    pub upgrade_roi: bool,
    /// Also consider "Available to Unlock" upgrades (spoiler toggle).
    pub show_available: bool,
    pub layout_attempts: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            constraints: Constraints::default(),
            sim: SimParams::default(),
            candidates: 6,
            mix: RawMix::default(),
            filter_hit: 1.0,
            upgrade_roi: true,
            show_available: true,
            layout_attempts: 12,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct UpgradeRoi {
    pub id: String,
    pub name: String,
    pub cost: f64,
    pub gain_per_second: f64,
    pub payback_seconds: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub label: String,
    pub analytic_income: f64,
    pub sim_income: Option<f64>,
    pub sim_scrap: Option<f64>,
    pub cost: f64,
    pub note: String,
}

/// Result for one goal of a combined plan.
#[derive(Debug, Clone, Serialize)]
pub struct GoalResult {
    pub goal: MixGoal,
    pub priority: Priority,
    /// What the simulation reached (finds: the plan's expected rate).
    pub value: String,
    /// Share of the best calculated value any plan within the constraints reaches for this goal.
    pub share: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Solution {
    pub objective: Objective,
    /// What the plan reaches for each combined goal (empty for a single objective).
    pub tradeoff: Vec<GoalResult>,
    pub plan: Plan,
    pub blueprint: Blueprint,
    pub eval: Eval,
    pub cost: f64,
    pub budget: Option<f64>,
    pub violations: Vec<String>,
    pub explanation: Vec<String>,
    pub candidates: Vec<Candidate>,
    pub upgrades: Vec<UpgradeRoi>,
    pub drones_total: i32,
    pub drone_rate: f64,
    pub drone_rate_measured: bool,
}

/// Score of a measured candidate (higher is better). Goals whose events are too rare to measure
/// in a short run (finds, forge deliveries) rank by the plan's expected rates; the simulation
/// still proves that the layout routes them.
fn measured_key(score: &Score, p: &Plan, e: &Eval, cost: f64) -> (f64, f64) {
    match score.objective {
        Objective::Mix => score.mix_key(&measured_metrics(p, e)),
        Objective::Coins => (round4(e.income), -cost),
        Objective::Scrap => (round4(e.scrap), round4(e.income)),
        Objective::Roi => (round4(e.income / cost.max(1.0) * 3600.0), round4(e.income)),
        Objective::Finds => (round4(p.extras.finds_caught_per_hour), round4(e.income)),
        Objective::Assembly => (round4(e.assembled * 3600.0), round4(e.income)),
        Objective::Forge => (
            plan::forge_score(&measured_forge(&p.extras, e)),
            round4(e.income),
        ),
    }
}

/// Simulated counterpart of `plan::plan_metrics`.
fn measured_metrics(p: &Plan, e: &Eval) -> Metrics {
    [
        e.income,
        p.extras.finds_caught_per_hour,
        plan::forge_fill(&measured_forge(&p.extras, e)),
        e.assembled * 3600.0,
        e.scrap,
    ]
}

/// Per-goal result of a combined plan.
fn tradeoff(score: &Score, p: &Plan, e: &Eval) -> Vec<GoalResult> {
    if score.objective != Objective::Mix {
        return vec![];
    }
    let m = measured_metrics(p, e);
    let ex = measured_forge(&p.extras, e);
    score
        .goals
        .iter()
        .map(|&(goal, priority)| GoalResult {
            goal,
            priority,
            value: match goal {
                MixGoal::Coins => format!("{:.0} coins/s", m[0]),
                MixGoal::Finds => format!("{:.1} finds/h", m[1]),
                MixGoal::Forge if ex.forge_goods == 0 => "nothing needed".into(),
                MixGoal::Forge => match ex.forge_eta_hours {
                    Some(h) => format!("stage full in {}", explain::fmt_secs(h * 3600.0)),
                    None => format!("{} of {} parts supplied", ex.forge_covered, ex.forge_goods),
                },
                MixGoal::Assembly => format!("{:.0} parts/h", m[3]),
                MixGoal::Scrap => format!("{:.2} loads/s", m[4]),
            },
            share: score.ratio(goal, &m).min(1.0),
        })
        .collect()
}

/// Forge supply as the simulation measured it (taps that could not be laid out deliver nothing).
pub fn measured_forge(ex: &plan::PlanExtras, e: &Eval) -> plan::PlanExtras {
    let mut ex = ex.clone();
    ex.forge_covered = 0;
    let mut eta = 0.0f64;
    for f in ex.forge.iter_mut() {
        f.per_hour = e.forge_took.get(f.good as usize).copied().unwrap_or(0.0) * 3600.0;
        if f.per_hour > 0.0 {
            ex.forge_covered += 1;
            eta = eta.max(f.remaining as f64 / f.per_hour);
        } else {
            f.product = None;
        }
    }
    ex.forge_eta_hours = if ex.forge_goods > 0 && ex.forge_covered == ex.forge_goods {
        Some(eta)
    } else {
        None
    };
    ex
}

fn round4(x: f64) -> f64 {
    (x * 1e4).round() / 1e4
}

pub fn deck_for(data: &GameData, prog: &Progression, st: &PlayerState) -> Deck {
    let stats = prog.stats(st);
    Deck::new(data, prog.open_zones(&stats), st.deck_north_first)
}

pub fn solve(data: &GameData, st: &PlayerState, opt: &Options) -> Result<Solution, String> {
    let prog = Progression::new(data);
    let stats = prog.stats(st);
    if !prog.has_factory(&stats) {
        return Err("the factory is not unlocked yet".into());
    }
    let settings = prog.factory_settings(&stats);
    let mut ctx = Ctx::new(data, &prog, st);
    ctx.rates.mix = opt.mix;
    ctx.rates.filter_hit = opt.filter_hit;
    let deck = Deck::new(data, ctx.rates.open_zones, st.deck_north_first);
    let cons = &opt.constraints;
    let plans = plan::enumerate(&ctx, cons);
    if plans.is_empty() {
        return Err("no plan satisfies the constraints (budget / machine count)".into());
    }
    let score = Score::new(&ctx, cons, &plans);
    let mut best: Option<(Plan, Blueprint, Eval, f64)> = None;
    let mut cands = Vec::new();
    let (mut tried, mut failed) = (0, 0);
    let mut seen = std::collections::HashSet::new();
    for p in plans.iter() {
        if tried >= opt.candidates.max(1) || failed >= opt.candidates.max(1) * 3 {
            break;
        }
        if !seen.insert(p.label.clone()) {
            continue;
        }
        let mut p = p.clone();
        let mut note = String::new();
        let mut result = None;
        // refine machine counts until the simulation shows no capacity shortfall
        for _round in 0..4 {
            let bp = match layout::layout(data, &deck, &p, opt.layout_attempts) {
                Ok(b) => b,
                Err(e) => {
                    note = format!("layout failed: {e}");
                    break;
                }
            };
            let cost = bp.cost(data, st.price_percent, true);
            if let Some(b) = cons.budget {
                if cost > b + 1e-6 {
                    note = "over budget after layout".into();
                    break;
                }
            }
            let ev = match validate::evaluate(data, &deck, settings, &ctx.rates, &bp, opt.sim) {
                Ok(e) => e,
                Err(e) => {
                    note = format!("simulation failed: {e}");
                    break;
                }
            };
            let bump = explain::saturated_stage(&p, &bp, &ev);
            result = Some((bp, ev, cost));
            match bump {
                Some((g, l, s)) if cons.max_machines.map(|m| p.machines < m).unwrap_or(true) => {
                    p.groups[g].lines[l].stages[s].count += 1;
                    p.machines += 1;
                    let n = p.groups[g].lines[l].stages[s].count as f64;
                    let st = &mut p.groups[g].lines[l].stages[s];
                    st.util = st.in_rate * st.cycle / n;
                    note = "machine count refined by simulation".into();
                    // keep the previous result if the refinement cannot be laid out
                }
                _ => break,
            }
        }
        match result {
            Some((bp, ev, cost)) => {
                // a layout that lost a forge connection does not use up a try: keep looking for one
                // that has them all
                if measured_forge(&p.extras, &ev).forge_covered < p.extras.forge_covered {
                    failed += 1;
                    note = "a forge connection did not fit".into();
                } else {
                    tried += 1;
                }
                cands.push(Candidate {
                    label: p.label.clone(),
                    analytic_income: p.income,
                    sim_income: Some(ev.income),
                    sim_scrap: Some(ev.scrap),
                    cost,
                    note,
                });
                let better = match &best {
                    None => true,
                    Some((bp_, _, be, bc)) => {
                        measured_key(&score, &p, &ev, cost) > measured_key(&score, bp_, be, *bc)
                    }
                };
                if better {
                    best = Some((p, bp, ev, cost));
                }
            }
            None => {
                failed += 1;
                cands.push(Candidate {
                    label: p.label.clone(),
                    analytic_income: p.income,
                    sim_income: None,
                    sim_scrap: None,
                    cost: p.cost,
                    note,
                })
            }
        }
    }
    let (mut plan, bp, eval, cost) = best.ok_or_else(|| {
        format!(
            "no candidate could be laid out: {}",
            cands
                .iter()
                .map(|c| c.note.clone())
                .collect::<Vec<_>>()
                .join("; ")
        )
    })?;
    if !plan.extras.forge.is_empty() {
        plan.extras = measured_forge(&plan.extras, &eval);
    }
    let violations = validate::check(
        data,
        &deck,
        settings,
        &ctx.rates,
        &bp,
        ctx.rates.max_cranes.max(cons.fixed_cranes.len()),
    );
    let upgrades = if opt.upgrade_roi {
        // compare calculated with calculated: the best plan now against the best one after buying
        upgrade_roi(data, st, opt, plan::long_run_income(&plans[0]))
    } else {
        vec![]
    };
    let tradeoff = tradeoff(&score, &plan, &eval);
    let explanation = explain::explain(
        data, &ctx, &plan, &bp, &eval, cost, cons, &cands, &upgrades, &tradeoff,
    );
    Ok(Solution {
        objective: cons.objective,
        tradeoff,
        plan,
        blueprint: bp,
        eval,
        cost,
        budget: cons.budget,
        violations,
        explanation,
        candidates: cands,
        upgrades,
        drones_total: ctx.rates.drones.total,
        drone_rate: ctx.rates.drones.per_drone,
        drone_rate_measured: ctx.rates.drones.measured,
    })
}

/// Payback of each *visible* next upgrade level (owned and not maxed, or available to unlock):
/// analytic income of the best plan with that level, versus now.
pub fn upgrade_roi(
    data: &GameData,
    st: &PlayerState,
    opt: &Options,
    base_income: f64,
) -> Vec<UpgradeRoi> {
    let prog = Progression::new(data);
    let mut out = Vec::new();
    let mut cons = opt.constraints.clone();
    cons.budget = None;
    for i in prog.visible_upgrades(st, opt.show_available) {
        let u = &data.upgrades[i];
        let vis = prog.visibility(st, i);
        if !matches!(vis, Visibility::Owned | Visibility::Available) {
            continue;
        }
        let cost = match prog.next_cost(st, i) {
            Some(c) if c > 0.0 => c,
            _ => continue,
        };
        let lvl = prog.level(st, &u.id);
        if lvl >= u.max_level {
            continue;
        }
        let mut s2 = st.clone();
        if prog.set_level(&mut s2, &u.id, lvl + 1).is_err() {
            continue;
        }
        let stats2 = prog.stats(&s2);
        if !prog.has_factory(&stats2) {
            continue;
        }
        let mut ctx = Ctx::new(data, &prog, &s2);
        ctx.rates.mix = opt.mix;
        ctx.rates.filter_hit = opt.filter_hit;
        let plans = plan::enumerate(&ctx, &cons);
        let inc = plans.first().map(plan::long_run_income).unwrap_or(0.0);
        let gain = inc - base_income;
        if gain > 1e-6 {
            out.push(UpgradeRoi {
                id: u.id.clone(),
                name: u.name.clone(),
                cost,
                gain_per_second: gain,
                payback_seconds: cost / gain,
            });
        }
    }
    out.sort_by(|a, b| a.payback_seconds.partial_cmp(&b.payback_seconds).unwrap());
    out
}

/// Analyse an existing layout (e.g. imported from the save) in the exact simulation.
pub fn analyze_blueprint(
    data: &GameData,
    st: &PlayerState,
    bp: &Blueprint,
    opt: &Options,
) -> Result<(Eval, Vec<String>), String> {
    let prog = Progression::new(data);
    let stats = prog.stats(st);
    let settings = prog.factory_settings(&stats);
    let mut ctx = Ctx::new(data, &prog, st);
    ctx.rates.mix = opt.mix;
    ctx.rates.filter_hit = opt.filter_hit;
    let deck = Deck::new(data, ctx.rates.open_zones, st.deck_north_first);
    let ev = validate::evaluate(data, &deck, settings, &ctx.rates, bp, opt.sim)?;
    let v = validate::check(
        data,
        &deck,
        settings,
        &ctx.rates,
        bp,
        ctx.rates.max_cranes.max(1),
    );
    Ok((ev, v))
}
