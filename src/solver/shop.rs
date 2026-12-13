//! Upgrade purchases planned together with the factory.
//!
//! With a budget, coins spent on an upgrade are coins not spent on buildings. The shop tries,
//! one purchase at a time, every next level of the upgrades the player can see and keeps the
//! purchase that leaves the best factory the *remaining* budget can build. It stops when no
//! purchase beats spending the coins on buildings.
//!
//! Spoiler rule: a purchase may only change numbers (speeds, counts, capacities, room). If it
//! would make another building, machine job or product usable, it is never considered, so a
//! plan never shows content the player has not unlocked yet.

use super::plan::{self, Constraints, Ctx, Objective, Plan, Score};
use super::Options;
use crate::data::GameData;
use crate::progression::{PlayerState, Progression, Visibility};
use serde::Serialize;

/// One upgrade level bought before building.
#[derive(Debug, Clone, Serialize)]
pub struct Purchase {
    pub id: String,
    pub name: String,
    /// Level after buying.
    pub level: i32,
    pub cost: f64,
}

/// Purchases planned for a factory.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Shopping {
    pub purchases: Vec<Purchase>,
    pub spent: f64,
    /// Calculated value of the objective's main measure without / with the purchases.
    pub before: f64,
    pub after: f64,
    /// Unit of `before` / `after` (for example "coins/s").
    pub unit: String,
}

/// The objective's main measure of a calculated plan, and its unit.
fn headline(obj: Objective, p: &Plan) -> (f64, &'static str) {
    match obj {
        Objective::Scrap => (p.scrap_rate, "loads/s"),
        Objective::Finds => (p.extras.finds_caught_per_hour, "finds/h"),
        Objective::Assembly => (p.extras.assembled_per_hour, "assembled parts/h"),
        _ => (plan::long_run_income(p), "coins/s"),
    }
}

/// How many levels of one upgrade are tried at once (one level alone may not be enough, say
/// a crane licence without the room to place the crane).
const STEP_LEVELS: i32 = 2;
/// Share a purchase must add to the objective to count (less is rounding).
const MIN_GAIN: f64 = 0.002;
/// Share a purchase must add to a goal other than coins.
const GOAL_GAIN: f64 = 0.03;
/// Upper bound on purchases in one plan.
const MAX_PURCHASES: usize = 24;

fn ctx_for<'a>(
    data: &'a GameData,
    prog: &Progression<'a>,
    st: &PlayerState,
    opt: &Options,
) -> Ctx<'a> {
    let mut c = Ctx::new(data, prog, st);
    c.rates.mix = opt.mix;
    c.rates.filter_hit = opt.filter_hit;
    c
}

/// Whether two progress states can use exactly the same content.
fn same_content(a: &Ctx, b: &Ctx) -> bool {
    a.usable == b.usable
        && a.printer_jobs == b.printer_jobs
        && a.assembly_jobs == b.assembly_jobs
        && a.rates.filter == b.rates.filter
}

fn best_key(score: &Score, plans: &[Plan]) -> Option<(f64, f64)> {
    plans
        .iter()
        .map(|p| score.plan_key(p))
        .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
}

fn improves(obj: Objective, new: (f64, f64), cur: (f64, f64)) -> bool {
    match obj {
        // logarithmic shares: +0.002 is about +0.2 % of a goal
        Objective::Mix => {
            new.0 > cur.0 + 1e-9 || (new.0 >= cur.0 - 1e-9 && new.1 > cur.1 + MIN_GAIN)
        }
        Objective::Coins => new.0 > cur.0 * (1.0 + MIN_GAIN) + 1e-9,
        // goals measured from calculated rates: a purchase must add a clear margin, or keep the
        // goal and raise income
        _ => {
            new.0 > cur.0 * (1.0 + GOAL_GAIN) + 1e-9
                || (new.0 >= cur.0 - 1e-9 && new.1 > cur.1 * (1.0 + MIN_GAIN) + 1e-9)
        }
    }
}

/// Main measure of the best plan (for reporting).
fn income_of(score: &Score, plans: &[Plan]) -> f64 {
    plans
        .iter()
        .max_by(|a, b| {
            score
                .plan_key(a)
                .partial_cmp(&score.plan_key(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|p| headline(score.objective, p).0)
        .unwrap_or(0.0)
}

struct Trial {
    key: (f64, f64),
    state: PlayerState,
    steps: Vec<Purchase>,
    cost: f64,
    income: f64,
}

/// Plans upgrade purchases for the budget in `opt`. Returns the progress after buying and what
/// to buy; `None` when nothing is worth buying (or there is no budget to share).
pub fn plan_purchases(
    data: &GameData,
    st: &PlayerState,
    opt: &Options,
) -> Option<(PlayerState, Shopping)> {
    let budget = opt.constraints.budget?;
    let obj = opt.constraints.objective;
    if obj == Objective::Roi || budget <= 0.0 {
        return None;
    }
    let prog = Progression::new(data);
    let base = ctx_for(data, &prog, st, opt);
    let cons = opt.constraints.clone();
    let plans = plan::enumerate(&base, &cons);
    if plans.is_empty() {
        return None;
    }
    // one fixed yardstick, so that plans of different progress states compare
    let score = Score::new(&base, &cons, &plans);
    let mut cur_key = best_key(&score, &plans)?;
    let before = income_of(&score, &plans);

    // candidates: next levels of what the player can see; drop those that cannot change the
    // factory even with unlimited coins
    let mut free = cons.clone();
    free.budget = None;
    let free_key = best_key(&score, &plan::enumerate(&base, &free));
    let mut cands: Vec<usize> = prog
        .visible_upgrades(st, opt.show_available)
        .into_iter()
        .filter(|&i| {
            matches!(
                prog.visibility(st, i),
                Visibility::Owned | Visibility::Available
            )
        })
        .filter(|&i| {
            let u = &data.upgrades[i];
            let lvl = prog.level(st, &u.id);
            if lvl >= u.max_level || prog.next_cost(st, i).is_none_or(|c| c <= 0.0) {
                return false;
            }
            let mut s2 = st.clone();
            if prog.set_level(&mut s2, &u.id, lvl + 1).is_err() {
                return false;
            }
            let c2 = ctx_for(data, &prog, &s2, opt);
            if !same_content(&base, &c2) {
                return false;
            }
            // two levels, for upgrades whose first level alone changes nothing
            let mut s3 = s2.clone();
            let two = (lvl + 2 <= u.max_level && prog.set_level(&mut s3, &u.id, lvl + 2).is_ok())
                .then(|| ctx_for(data, &prog, &s3, opt))
                .filter(|c3| same_content(&base, c3));
            let k2 = best_key(&score, &plan::enumerate(&c2, &free));
            let k3 = two.and_then(|c3| best_key(&score, &plan::enumerate(&c3, &free)));
            k2 != free_key || (k3.is_some() && k3 != free_key)
        })
        .collect();

    let mut cur = st.clone();
    let mut left = budget;
    let mut bought: Vec<Purchase> = Vec::new();
    let mut after = before;
    while bought.len() < MAX_PURCHASES && !cands.is_empty() {
        let trials = evaluate(data, &prog, &base, &score, &cons, opt, &cur, left, &cands);

        let best = trials.into_iter().flatten().max_by(|a, b| {
            a.key
                .partial_cmp(&b.key)
                .unwrap_or(std::cmp::Ordering::Equal)
                // cheaper first on a tie
                .then(
                    b.cost
                        .partial_cmp(&a.cost)
                        .unwrap_or(std::cmp::Ordering::Equal),
                )
        });
        match best {
            Some(t) if improves(obj, t.key, cur_key) => {
                cur_key = t.key;
                left -= t.cost;
                after = t.income;
                cur = t.state;
                bought.extend(t.steps);
                cands.retain(|&i| {
                    let u = &data.upgrades[i];
                    prog.level(&cur, &u.id) < u.max_level
                });
            }
            _ => break,
        }
    }
    if bought.is_empty() {
        return None;
    }
    let spent = budget - left;
    Some((
        cur,
        Shopping {
            purchases: bought,
            spent,
            before,
            after,
            unit: headline(obj, &plans[0]).1.to_string(),
        },
    ))
}

/// Tries one and two more levels of each candidate, in parallel.
#[allow(clippy::too_many_arguments)]
fn evaluate(
    data: &GameData,
    prog: &Progression,
    base: &Ctx,
    score: &Score,
    cons: &Constraints,
    opt: &Options,
    cur: &PlayerState,
    left: f64,
    cands: &[usize],
) -> Vec<Option<Trial>> {
    let one = |i: usize| -> Option<Trial> {
        let u = &data.upgrades[i];
        let mut s = cur.clone();
        let mut steps = Vec::new();
        let mut spent = 0.0;
        let mut best: Option<Trial> = None;
        for _ in 0..STEP_LEVELS {
            let lvl = prog.level(&s, &u.id);
            if lvl >= u.max_level {
                break;
            }
            let c = match prog.next_cost(&s, i) {
                Some(c) if c > 0.0 && spent + c <= left + 1e-6 => c,
                _ => break,
            };
            if prog.set_level(&mut s, &u.id, lvl + 1).is_err() {
                break;
            }
            spent += c;
            steps.push(Purchase {
                id: u.id.clone(),
                name: u.name.clone(),
                level: lvl + 1,
                cost: c,
            });
            let ctx = ctx_for(data, prog, &s, opt);
            if !same_content(base, &ctx) {
                break;
            }
            let mut c2 = cons.clone();
            c2.budget = Some(left - spent);
            let plans = plan::enumerate(&ctx, &c2);
            let Some(key) = best_key(score, &plans) else {
                continue;
            };
            if best.as_ref().is_none_or(|b| key > b.key) {
                best = Some(Trial {
                    key,
                    state: s.clone(),
                    steps: steps.clone(),
                    cost: spent,
                    income: income_of(score, &plans),
                });
            }
        }
        best
    };
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(cands.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut out: Vec<Option<Trial>> = (0..cands.len()).map(|_| None).collect();
    let results = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if k >= cands.len() {
                    break;
                }
                let r = one(cands[k]);
                results.lock().unwrap().push((k, r));
            });
        }
    });
    for (k, r) in results.into_inner().unwrap() {
        out[k] = r;
    }
    out
}

/// One step of the income roadmap.
#[derive(Debug, Clone, Serialize)]
pub struct RoadStep {
    /// Upgrade level to buy, or None for "spend the coins on a bigger factory".
    pub purchase: Option<Purchase>,
    /// Coins to save for this step.
    pub cost: f64,
    /// Seconds of saving at the income before the step.
    pub wait_seconds: f64,
    /// Calculated income after the step (coins per second).
    pub income: f64,
    /// Coins in the factory after the step (what a rebuild may spend).
    pub factory_budget: f64,
}

/// Most steps in a roadmap.
const ROAD_STEPS: usize = 10;
/// A roadmap stops once it reaches this many hours.
const ROAD_HOURS: f64 = 6.0;

/// What to save for next, in order: each step is the upgrade level (or the factory expansion)
/// that adds the most income per coin, given that a demolished building refunds all it cost,
/// so the factory can be rebuilt for the coins at hand at every step (the planner can write it
/// into the save). Calculated, not simulated; only upgrades that change numbers are considered.
pub fn roadmap(data: &GameData, st: &PlayerState, opt: &Options, budget: f64) -> Vec<RoadStep> {
    let prog = Progression::new(data);
    let mut cons = opt.constraints.clone();
    cons.objective = Objective::Coins;
    cons.goals.follow(Objective::Coins);
    let base = ctx_for(data, &prog, st, opt);
    let income = |s: &PlayerState, w: f64| -> f64 {
        let ctx = ctx_for(data, &prog, s, opt);
        let mut c = cons.clone();
        c.budget = Some(w.max(0.0));
        plan::enumerate(&ctx, &c)
            .first()
            .map(plan::long_run_income)
            .unwrap_or(0.0)
    };
    let cands: Vec<usize> = prog
        .visible_upgrades(st, opt.show_available)
        .into_iter()
        .filter(|&i| {
            matches!(
                prog.visibility(st, i),
                Visibility::Owned | Visibility::Available
            )
        })
        .collect();
    let mut s = st.clone();
    let mut w = budget.max(0.0);
    let mut now = income(&s, w);
    let mut out: Vec<RoadStep> = Vec::new();
    let mut hours = 0.0;
    while out.len() < ROAD_STEPS && hours < ROAD_HOURS && now > 1e-6 {
        let grow = (w * 0.25).max(25_000.0);
        // candidates in parallel: each upgrade's next level, and a bigger factory
        let options: Vec<Option<usize>> = std::iter::once(None)
            .chain(cands.iter().map(|&i| Some(i)))
            .collect();
        let eval = |o: &Option<usize>| -> Option<(f64, f64, PlayerState, Option<Purchase>, f64)> {
            match *o {
                None => {
                    let inc = income(&s, w + grow);
                    Some(((inc - now) / grow, grow, s.clone(), None, inc))
                }
                Some(i) => {
                    let u = &data.upgrades[i];
                    let lvl = prog.level(&s, &u.id);
                    if lvl >= u.max_level {
                        return None;
                    }
                    let c = prog.next_cost(&s, i).filter(|c| *c > 0.0)?;
                    let mut s2 = s.clone();
                    prog.set_level(&mut s2, &u.id, lvl + 1).ok()?;
                    if !same_content(&base, &ctx_for(data, &prog, &s2, opt)) {
                        return None;
                    }
                    // saving c (and maybe more for the machines the upgrade needs) and buying,
                    // against saving as much and building with it
                    let p = Purchase {
                        id: u.id.clone(),
                        name: u.name.clone(),
                        level: lvl + 1,
                        cost: c,
                    };
                    [0.0, 0.5, 1.0, 2.0]
                        .iter()
                        .map(|k| {
                            let extra = c * k;
                            let inc = income(&s2, w + extra);
                            let without = income(&s, w + c + extra);
                            ((inc - without) / (c + extra), extra, inc)
                        })
                        .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
                        .map(|(score, extra, inc)| (score, c + extra, s2, Some(p), inc))
                }
            }
        };
        let results: Vec<_> = std::thread::scope(|sc| {
            let hs: Vec<_> = options.iter().map(|o| sc.spawn(|| eval(o))).collect();
            hs.into_iter().map(|h| h.join().ok().flatten()).collect()
        });
        let best = results
            .into_iter()
            .flatten()
            .filter(|r| r.0 > 1e-9)
            .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let Some((_, cost, s2, purchase, inc)) = best else {
            break;
        };
        let wait = cost / now;
        hours += wait / 3600.0;
        w += cost - purchase.as_ref().map_or(0.0, |p| p.cost);
        s = s2;
        // merge consecutive expansions into one step
        match (out.last_mut(), &purchase) {
            (Some(last), None) if last.purchase.is_none() => {
                last.cost += cost;
                last.wait_seconds += wait;
                last.income = inc;
                last.factory_budget = w;
            }
            _ => out.push(RoadStep {
                purchase,
                cost,
                wait_seconds: wait,
                income: inc,
                factory_budget: w,
            }),
        }
        now = inc;
    }
    // a roadmap that only says "build bigger" at the end adds nothing after the last upgrade
    while out.last().is_some_and(|r| r.purchase.is_none()) && out.len() > 1 {
        out.pop();
    }
    out
}
