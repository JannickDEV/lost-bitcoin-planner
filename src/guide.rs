//! In-app game guide, built only from what the player has unlocked.
//!
//! Every name in here comes from a building, product or job the spoiler filter allows
//! (`Progression::usable_buildings` / `usable_jobs`), or from the tool forge's *current*
//! stage. Goods the player cannot make yet are described neutrally.

use crate::data::{GameData, Kind, MachineType};
use crate::progression::{PlayerState, Progression};
use crate::solver::explain::fmt_secs;
use crate::solver::goals;
use crate::solver::plan::{chain, Ctx, CAT_METAL, CAT_PLASTIC, CAT_REST};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub head: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Section {
    pub title: String,
    pub intro: String,
    pub rows: Vec<Row>,
}

fn row(head: impl Into<String>, text: impl Into<String>) -> Row {
    Row {
        head: head.into(),
        text: text.into(),
    }
}

fn coins(v: f64) -> String {
    if v >= 1000.0 {
        let s = format!("{:.0}", v);
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && (s.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        out
    } else if v.fract().abs() < 1e-9 {
        format!("{v:.0}")
    } else {
        format!("{v:.2}")
    }
}

fn cat_label(cat: usize) -> &'static str {
    match cat {
        CAT_METAL => "Metal",
        CAT_PLASTIC => "Plastic",
        _ => "Rest",
    }
}

/// Build the guide for the given progress. Returns an empty list without a factory.
pub fn build(data: &GameData, st: &PlayerState) -> Vec<Section> {
    let prog = Progression::new(data);
    let stats = prog.stats(st);
    if !prog.has_factory(&stats) {
        return vec![];
    }
    let ctx = Ctx::new(data, &prog, st);
    let r = &ctx.rates;
    let name = |id: &str| {
        data.building(id)
            .map(|b| b.name.clone())
            .unwrap_or_default()
    };
    let pname = |key: (i32, i32, i32)| goals::product_name(data, key).unwrap_or_default();
    let mut out = Vec::new();

    // ---------------------------------------------------------------- basics
    {
        let mut rows = vec![row(
            name("crane"),
            format!(
                "One lift every {:.2} s ({:.3} loads/s). You can place up to {} crane(s){}. Every load is worth {} coins raw before processing.",
                r.crane_period,
                1.0 / r.crane_period,
                r.max_cranes,
                if r.filter {
                    "; a crane can be filtered to Metal or Plastic, and lifts that do not match are set aside next to it"
                } else {
                    ""
                },
                coins(r.sale(r.raw_value))
            ),
        )];
        if r.drones.total > 0 {
            rows.push(row(
                "Drones",
                format!(
                    "{} drone(s), each adding about {:.3} loads/s to its crane ({}). A crane unloads one drone at a time, at most {:.2} drone loads/s. Drones follow the crane's filter and never carry finds.",
                    r.drones.total,
                    r.drones.per_drone,
                    if r.drones.measured { "measured in your save" } else { "default estimate" },
                    r.drones.unload_cap
                ),
            ));
        }
        rows.push(row(
            "Belts",
            format!(
                "A belt carries up to {:.2} items/s. Cycle times below are for your progress (x{:.2} of the base time).",
                r.belt_capacity(),
                r.machine_time
            ),
        ));
        if st.price_percent != 100 {
            rows.push(row(
                "Prices",
                format!(
                    "Sale prices run at {} % of base; values below include that.",
                    st.price_percent
                ),
            ));
        }
        out.push(Section {
            title: "Basics".into(),
            intro: "How fast scrap enters your factory.".into(),
            rows,
        });
    }

    // ---------------------------------------------------------------- chains
    {
        let mut rows = Vec::new();
        for cat in [CAT_METAL, CAT_PLASTIC] {
            let mut steps = Vec::new();
            let mut jobs = 0;
            for (n, job) in ctx.terminal_options(cat) {
                if n == 0 {
                    continue;
                }
                if job >= 0 {
                    jobs += 1;
                    continue;
                }
                let line = ctx.line(cat, 1.0, n, job);
                let st = line.stages.last().unwrap();
                let machine = name(&st.def);
                steps.push(format!(
                    "{machine} -> {} ({} coins, {:.2} s)",
                    pname(line.product),
                    coins(r.sale(line.value)),
                    st.cycle
                ));
            }
            if jobs > 0 {
                steps.push(format!(
                    "{} -> one of {jobs} print job(s), see below",
                    name("printer")
                ));
            }
            if steps.is_empty() {
                rows.push(row(
                    cat_label(cat),
                    format!("sold raw at {} coins per load.", coins(r.sale(r.raw_value))),
                ));
            } else {
                rows.push(row(
                    cat_label(cat),
                    format!(
                        "raw {} -> {}. Each step processes one item per cycle; a deeper step sells for more but needs more machines.",
                        coins(r.sale(r.raw_value)),
                        steps.join(" -> ")
                    ),
                ));
            }
        }
        rows.push(row(
            cat_label(CAT_REST),
            format!(
                "not processed; sold at {} coins per load. Finds travel with it.",
                coins(r.sale(r.raw_value))
            ),
        ));
        out.push(Section {
            title: "Product chains".into(),
            intro: "What each category becomes with your machines (value per item at the seller, cycle per machine).".into(),
            rows,
        });
    }

    // ---------------------------------------------------------------- printer + assembly
    if ctx.has("printer") && !ctx.printer_jobs.is_empty() {
        let mut rows = Vec::new();
        for &j in &ctx.printer_jobs {
            let line = ctx.line(CAT_PLASTIC, 1.0, 4, j as i32);
            let st = line.stages.last().unwrap();
            rows.push(row(
                pname(line.product),
                format!(
                    "{:.2} s per item, sells for {} coins.",
                    st.cycle,
                    coins(r.sale(line.value))
                ),
            ));
        }
        out.push(Section {
            title: name("printer"),
            intro: format!(
                "Prints from {}. Each printer is set to one job; pick the job in the machine.",
                pname((3, 2, 0))
            ),
            rows,
        });
    }
    if ctx.has("assembly") && !ctx.assembly_jobs.is_empty() {
        let mut rows = Vec::new();
        for &j in &ctx.assembly_jobs {
            let job = &data.factory.job_lists.assembly[j];
            let ins: Vec<String> = job
                .inputs
                .iter()
                .map(|i| {
                    data.product(&i.product)
                        .map(|p| p.name.clone())
                        .unwrap_or_default()
                })
                .collect();
            rows.push(row(
                pname((4, 5, j as i32)),
                format!(
                    "{} -> one part every {:.1} s, sells for {} coins.",
                    ins.join(" + "),
                    ctx.assembly_cycle(j),
                    coins(r.sale(job.price))
                ),
            ));
        }
        let b = data.building("assembly");
        out.push(Section {
            title: name("assembly"),
            intro: format!(
                "{}x{} machine with two inputs on opposite sides and the output at the front. Either input takes either part. Feed each side with a splitter chain so leftovers flow on to a seller.",
                b.map(|b| b.size_x).unwrap_or(3),
                b.map(|b| b.size_z).unwrap_or(3)
            ),
            rows,
        });
    }

    // ---------------------------------------------------------------- refinery
    if ctx.has("refinery") {
        let rr = &data.factory.refinery;
        let gran = ctx.refinery_cycle(0);
        let fuel = ctx.refinery_cycle(1);
        let rows = vec![
            row(
                pname((1, 2, 0)),
                format!(
                    "one every {:.2} s ({} per drum), worth {} coins. Enters the Plastic chain after the shredder, so it can run through your plastic machines.",
                    gran,
                    rr.granulate_per_drum,
                    coins(r.sale(
                        data.building("refinery").map(|b| b.value_factor as f64).unwrap_or(0.0)
                            * r.raw_value
                    ))
                ),
            ),
            row(
                pname((3, 3, 0)),
                format!(
                    "one every {:.2} s ({} per drum), sold as is for {} coins.",
                    fuel,
                    rr.fuel_per_drum,
                    coins(r.sale(data.factory.sim.fuel_value))
                ),
            ),
            row(
                "Drums",
                if ctx.refinery_fed {
                    format!(
                        "Each refinery holds {} drums and yours are delivered automatically.",
                        rr.tank
                    )
                } else {
                    format!(
                        "Each refinery holds {} drums; one lasts {} at your machine speed. Refill them by hand.",
                        rr.tank,
                        fmt_secs(rr.granulate_per_drum as f64 * gran)
                    )
                },
            ),
        ];
        out.push(Section {
            title: name("refinery"),
            intro: "Needs no scrap: it turns drums into a steady product at the front output."
                .into(),
            rows,
        });
    }

    // ---------------------------------------------------------------- finds + vault
    {
        let f = &ctx.finds;
        let per_crane_h = f.per_lift / r.crane_period * 3600.0;
        let sticks_h = f.sticks_per_lift / r.crane_period * 3600.0;
        let mut rows = vec![row(
            "Rate",
            format!(
                "About {:.1} finds per crane-hour ({:.1} of them USB sticks), from the spawn tables over the {} cell rows your cranes reach. Only the crane itself lifts finds; drones never do.",
                per_crane_h, sticks_h, f.reach_cells
            ),
        )];
        if r.filter {
            rows.push(row(
                "Filtered cranes",
                "set finds aside next to the crane, so nothing is lost; pick them up by hand.",
            ));
        }
        if ctx.has("vault") {
            rows.push(row(
                name("vault"),
                format!(
                    "Lets normal scrap pass and keeps finds, {} places each. With one unfiltered crane it fills in about {}. A full vault refuses finds and the belt in front of it stops, so empty it in time or chain more vaults behind a splitter.",
                    ctx.vault_places,
                    if per_crane_h > 0.0 {
                        fmt_secs(ctx.vault_places as f64 / per_crane_h * 3600.0)
                    } else {
                        "-".into()
                    }
                ),
            ));
        } else {
            rows.push(row(
                "Sellers",
                "Unfiltered cranes send finds to the seller with the Rest scrap.",
            ));
        }
        out.push(Section {
            title: "Finds".into(),
            intro: "Rare items in the scrap heap.".into(),
            rows,
        });
    }

    // ---------------------------------------------------------------- tool forge
    if ctx.has("forge") {
        let fr = &data.factory.forge;
        let mut rows = vec![row(
            "Intake",
            format!(
                "Takes one item every {:.1} s through any of its three ports. Only one can be built. It only accepts what the current stage still needs, so feed it from a splitter and let the rest flow to a seller.",
                fr.take_seconds
            ),
        )];
        match &ctx.forge {
            Some(t) if t.line.ready => rows.push(row(
                format!("Stage \"{}\"", t.name),
                "everything is delivered; finish the stage at the forge.",
            )),
            Some(t) => {
                let parts: Vec<String> = t
                    .needs
                    .iter()
                    .map(|n| {
                        let label = goals::forge_good_label(
                            data,
                            &ctx,
                            n.good,
                            if n.good == 3 { n.variant } else { t.line.pv },
                        );
                        format!("{}/{} {label}", n.delivered.min(n.needed), n.needed)
                    })
                    .collect();
                rows.push(row(format!("Stage \"{}\"", t.name), parts.join(", ")));
                if !t.description.is_empty() {
                    rows.push(row("About", t.description.clone()));
                }
            }
            None => rows.push(row("Stage", "no stage is waiting for parts.")),
        }
        rows.push(row(
            "Alongside selling",
            "A splitter skips the forge once it needs nothing more, so a line can feed it and still sell everything afterwards. A splitter between two machines works too: it takes half of the parts on their way to the next step. To plan this together with other goals, use the Combine objective.",
        ));
        out.push(Section {
            title: name("forge"),
            intro: "Only the current stage is shown.".into(),
            rows,
        });
    }

    // ---------------------------------------------------------------- your buildings
    {
        let mut ids: Vec<&crate::data::BuildingDef> = data
            .buildings
            .iter()
            .filter(|b| ctx.has(&b.id) && !matches!(b.kind, Kind::Unused))
            .collect();
        ids.sort_by_key(|b| b.sort_order);
        let mut rows = Vec::new();
        for b in ids {
            let mut t = format!(
                "{}x{}, {} coins",
                b.size_x,
                b.size_z,
                coins(ctx.cost_of(&b.id))
            );
            let cycle = b.seconds as f64 * r.machine_time;
            match b.machine {
                MachineType::None => {}
                MachineType::Printer | MachineType::Assembly => {}
                _ => {
                    let products: Vec<String> = [CAT_METAL, CAT_PLASTIC]
                        .iter()
                        .flat_map(|&cat| {
                            chain(cat)
                                .iter()
                                .enumerate()
                                .filter(|(_, (id, _))| *id == b.id)
                                .map(move |(n, _)| (cat, n))
                        })
                        .filter(|&(cat, n)| {
                            chain(cat).iter().take(n + 1).all(|(id, _)| ctx.has(id))
                        })
                        .map(|(cat, n)| pname(ctx.line(cat, 1.0, n + 1, -1).product))
                        .collect();
                    if !products.is_empty() {
                        t += &format!(", {:.2} s per item -> {}", cycle, products.join(" / "));
                    }
                }
            }
            rows.push(row(b.name.clone(), t));
        }
        out.push(Section {
            title: "Your buildings".into(),
            intro: "Everything you can build right now (size, price, cycle at your machine speed)."
                .into(),
            rows,
        });
    }

    // ---------------------------------------------------------------- tips
    {
        let mut rows = vec![row(
            "Ratios",
            "Machines needed = items/s x cycle. Keep every stage below about 92 % busy, or the line backs up to the cranes.",
        )];
        if r.splitters {
            rows.push(row(
                name("splitter"),
                "alternates between its outputs and skips any output that refuses an item, so a row of machines fed by splitters fills up evenly.",
            ));
        }
        if ctx.has("sorter") {
            rows.push(row(
                name("sorter"),
                "sends one category to the side and the rest straight on: one sorter per category on an unfiltered trunk.",
            ));
        }
        if ctx.has("crossing") {
            rows.push(row(
                name("crossing"),
                "lets two belts cross; items keep going straight.",
            ));
        }
        if r.mergers {
            rows.push(row(name("merger"), "joins two belts into one."));
        }
        rows.push(row(
            "Sellers",
            "pay for everything that reaches them; a line that ends nowhere stops.",
        ));
        out.push(Section {
            title: "Tips".into(),
            intro: String::new(),
            rows,
        });
    }
    redact(data, &prog, st, &ctx, &mut out);
    out
}

/// Last line of defence: drop any row that names something the player has not unlocked
/// (game texts such as stage descriptions can mention later content).
fn redact(data: &GameData, prog: &Progression, st: &PlayerState, ctx: &Ctx, out: &mut [Section]) {
    let vis = prog.visible_ids(st, false);
    let mut known: std::collections::HashSet<String> = data
        .upgrades
        .iter()
        .filter(|u| vis.contains(&u.id))
        .map(|u| u.name.clone())
        .chain(
            data.buildings
                .iter()
                .filter(|b| ctx.has(&b.id))
                .map(|b| b.name.clone()),
        )
        .collect();
    // products the player can make
    for cat in [CAT_METAL, CAT_PLASTIC] {
        for (n, job) in ctx.terminal_options(cat) {
            for k in 1..=n {
                let l = ctx.line(cat, 0.0, k, job);
                known.extend(goals::product_name(data, l.product));
            }
        }
    }
    for &j in &ctx.assembly_jobs {
        let job = &data.factory.job_lists.assembly[j];
        known.extend(data.product(&job.product).map(|p| p.name.clone()));
        for i in &job.inputs {
            known.extend(data.product(&i.product).map(|p| p.name.clone()));
        }
    }
    if ctx.has("refinery") {
        known.extend(goals::product_name(data, (1, 2, 0)));
        known.extend(goals::product_name(data, (3, 3, 0)));
    }
    let cur = ctx.forge.as_ref().map(|f| f.name.clone());
    let hidden: Vec<&str> = data
        .upgrades
        .iter()
        .map(|u| u.name.as_str())
        .chain(data.buildings.iter().map(|b| b.name.as_str()))
        .chain(
            data.products
                .iter()
                .filter(|p| p.stage >= 1)
                .map(|p| p.name.as_str()),
        )
        .chain(data.factory.forge.stages.iter().map(|s| s.name.as_str()))
        .filter(|n| n.len() > 3 && !known.contains(*n) && cur.as_deref() != Some(*n))
        .collect();
    for sec in out.iter_mut() {
        sec.rows.retain(|r| {
            !hidden
                .iter()
                .any(|h| r.text.contains(h) || r.head.contains(h))
        });
    }
}

/// Plain-text rendering for the CLI.
pub fn text(sections: &[Section]) -> String {
    let mut s = String::new();
    for sec in sections {
        s += &format!("== {} ==\n", sec.title);
        if !sec.intro.is_empty() {
            s += &format!("{}\n", sec.intro);
        }
        for r in &sec.rows {
            s += &format!("  {}: {}\n", r.head, r.text);
        }
        s += "\n";
    }
    s
}
