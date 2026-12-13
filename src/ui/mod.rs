//! egui desktop application.
//!
//! * Left: spoiler-free upgrade editor (owned + optional "Available to Unlock"), deck, budget,
//!   objective and constraints.
//! * Centre: the deck grid with every building, tooltips and bottleneck highlighting.
//! * Right: measured stats, cost, bottlenecks, explanation and the best visible next upgrades.
//!
//! Spoiler rule: nothing that is not owned or immediately unlockable is ever listed or drawn.

pub mod theme;

use crate::data::{GameData, Kind};
use crate::progression::{PlayerState, Progression, Visibility};
use crate::solver::layout::Blueprint;
use crate::solver::plan::{
    AssemblyGoal, Ctx, Goals, Mix, MixGoal, Objective, Priority, RefineryMode,
};
use crate::solver::validate::Eval;
use crate::solver::{self, Options, Solution};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Vec2,
};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

pub fn run(
    data: GameData,
    save: Option<PathBuf>,
    state: Option<PlayerState>,
    solve_now: bool,
    open_current: bool,
    show_available: bool,
    start: (Objective, Goals),
) -> anyhow::Result<()> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1640.0, 960.0])
            .with_min_inner_size([1100.0, 640.0])
            .with_title("Lost Bitcoin Factory Planner"),
        ..Default::default()
    };
    eframe::run_native(
        "Lost Bitcoin Factory Planner",
        opts,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            let mut app = App::new(data);
            if let Some(p) = save {
                app.save_path = p.display().to_string();
                app.load_save();
            }
            if let Some(st) = state {
                let prog = Progression::new(&app.data);
                app.st = st;
                prog.sanitize(&mut app.st);
                app.save_info = "Progress loaded from file.".into();
            }
            app.show_available = show_available;
            (app.objective, app.goals) = start;
            app.open_current = open_current;
            if solve_now {
                app.start_solve();
            } else if open_current {
                app.start_analyze(true);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

#[derive(PartialEq, Clone, Copy)]
enum BudgetMode {
    Auto,
    Custom,
    Unlimited,
}

#[derive(PartialEq, Clone, Copy)]
enum View {
    Plan,
    Current,
    Guide,
}

enum Job {
    Solved(Result<Solution, String>),
    Analyzed(Result<(Eval, Vec<String>), String>),
}

struct App {
    data: Arc<GameData>,
    st: PlayerState,
    save_path: String,
    save_info: String,
    existing: Option<Blueprint>,
    refund: f64,
    refund_cranes: f64,
    show_available: bool,
    objective: Objective,
    goals: Goals,
    budget_mode: BudgetMode,
    budget: f64,
    limit_machines: bool,
    max_machines: usize,
    fix_cranes: bool,
    crane_count: usize,
    keep_cranes: bool,
    filter_hit: f64,
    fps: f32,
    solution: Option<Solution>,
    current: Option<(Eval, Vec<String>)>,
    error: String,
    busy: Option<Receiver<Job>>,
    view: View,
    status: String,
    export_path: String,
    state_path: String,
    zoom: f32,
    pan: Vec2,
    animate: bool,
    open_current: bool,
    buy_upgrades: bool,
    roadmap: bool,
    /// The "Write to save" confirmation is open.
    confirm_write: bool,
}

impl App {
    fn new(data: GameData) -> App {
        App {
            data: Arc::new(data),
            st: PlayerState::default(),
            save_path: String::new(),
            save_info: "No save loaded - set your upgrades manually or load a save.".into(),
            existing: None,
            refund: 0.0,
            refund_cranes: 0.0,
            show_available: true,
            objective: Objective::Coins,
            goals: Goals::default(),
            budget_mode: BudgetMode::Auto,
            budget: 100000.0,
            limit_machines: false,
            max_machines: 30,
            fix_cranes: false,
            crane_count: 1,
            keep_cranes: false,
            filter_hit: 1.0,
            fps: 60.0,
            solution: None,
            current: None,
            error: String::new(),
            busy: None,
            view: View::Plan,
            status: String::new(),
            export_path: "factory_blueprint.json".into(),
            state_path: "my_progress.json".into(),
            zoom: 1.0,
            pan: Vec2::ZERO,
            animate: true,
            open_current: false,
            buy_upgrades: true,
            roadmap: true,
            confirm_write: false,
        }
    }

    fn load_save(&mut self) {
        let path = if self.save_path.trim().is_empty() {
            match crate::save::find_saves().into_iter().next() {
                Some(p) => p,
                None => {
                    self.error = "No save file found in the game's save folder.".into();
                    return;
                }
            }
        } else {
            PathBuf::from(self.save_path.trim())
        };
        match crate::save::read_save(&path) {
            Ok(s) => {
                let trip = self.st.drone_trip;
                self.st = crate::save::player_state(&self.data, &s);
                self.st.drone_trip.distance = trip.distance;
                self.st.drone_trip.depth = trip.depth;
                let prog = Progression::new(&self.data);
                let fixes = prog.sanitize(&mut self.st);
                self.existing = Some(crate::save::blueprint(&self.data, &s));
                self.refund = crate::save::refund_value(&s, false);
                self.refund_cranes = self.refund - crate::save::refund_value(&s, true);
                self.save_path = path.display().to_string();
                self.save_info = format!(
                    "Save loaded: {} buildings, {:.0} coins{}",
                    s.buildings.len(),
                    self.st.coins,
                    if fixes.is_empty() {
                        String::new()
                    } else {
                        format!(" ({} inconsistent level(s) fixed)", fixes.len())
                    }
                );
                self.solution = None;
                self.current = None;
                self.error.clear();
                let stats = prog.stats(&self.st);
                self.crane_count = prog.max_cranes(&stats).max(1) as usize;
            }
            Err(e) => self.error = format!("{e:#}"),
        }
    }

    /// Reloads the save after writing it, keeping the plan on screen.
    fn load_save_keep_plan(&mut self) {
        let sol = self.solution.take();
        self.load_save();
        self.solution = sol;
        self.current = None;
    }

    fn options(&self) -> Options {
        let mut o = Options::default();
        o.constraints.objective = self.objective;
        o.constraints.goals = self.goals.clone();
        o.constraints.goals.follow(self.objective);
        o.constraints.budget = match self.budget_mode {
            BudgetMode::Auto => Some(
                self.st.coins + self.refund
                    - if self.keep_cranes {
                        self.refund_cranes
                    } else {
                        0.0
                    },
            ),
            BudgetMode::Custom => Some(self.budget),
            BudgetMode::Unlimited => None,
        };
        o.constraints.max_machines = self.limit_machines.then_some(self.max_machines);
        o.constraints.crane_count = self.fix_cranes.then_some(self.crane_count);
        if self.keep_cranes {
            if let Some(bp) = &self.existing {
                o.constraints.fixed_cranes = bp
                    .items
                    .iter()
                    .filter(|i| i.def == "crane")
                    .map(|i| (i.x, i.z, i.rot, i.setting >> 8, i.setting & 0xFF))
                    .collect();
            }
        }
        o.filter_hit = self.filter_hit;
        o.show_available = self.show_available;
        o.buy_upgrades = self.buy_upgrades;
        o.roadmap = self.roadmap;
        o.sim.fps = self.fps;
        o
    }

    fn start_solve(&mut self) {
        let (tx, rx) = channel();
        let data = self.data.clone();
        let st = self.st.clone();
        let o = self.options();
        std::thread::spawn(move || {
            let r = solver::solve(&data, &st, &o);
            let _ = tx.send(Job::Solved(r));
        });
        self.busy = Some(rx);
        self.confirm_write = false;
        self.status = "Solving: laying out and simulating candidates...".into();
        self.view = View::Plan;
    }

    fn start_analyze(&mut self, switch_view: bool) {
        let bp = match &self.existing {
            Some(b) => b.clone(),
            None => return,
        };
        let (tx, rx) = channel();
        let data = self.data.clone();
        let st = self.st.clone();
        let o = self.options();
        std::thread::spawn(move || {
            let r = solver::analyze_blueprint(&data, &st, &bp, &o);
            let _ = tx.send(Job::Analyzed(r));
        });
        self.busy = Some(rx);
        self.status = "Simulating the current factory...".into();
        if switch_view {
            self.view = View::Current;
        }
    }

    fn poll(&mut self) {
        let job = match &self.busy {
            Some(rx) => rx.try_recv().ok(),
            None => None,
        };
        if let Some(j) = job {
            self.busy = None;
            self.status.clear();
            match j {
                Job::Solved(Ok(s)) => {
                    self.solution = Some(s);
                    self.error.clear();
                    // measure the save's factory too, for the "vs current" comparison
                    if self.existing.is_some() && self.current.is_none() {
                        self.start_analyze(self.open_current);
                    }
                }
                Job::Solved(Err(e)) => self.error = e,
                Job::Analyzed(Ok(r)) => {
                    self.current = Some(r);
                    self.error.clear();
                }
                Job::Analyzed(Err(e)) => self.error = e,
            }
        }
    }

    // ------------------------------------------------------------------ header

    fn header(&mut self, ui: &mut egui::Ui, has_factory: bool) {
        let full = ui.max_rect();
        ui.horizontal_centered(|ui| {
            theme::logo(ui, 30.0);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.add_space(9.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(
                    RichText::new("LOST BITCOIN")
                        .font(theme::bold(11.0))
                        .color(theme::BTC),
                );
                ui.label(
                    RichText::new("Factory Planner")
                        .font(theme::bold(17.0))
                        .color(theme::TEXT),
                );
            });
            ui.add_space(28.0);
            let has_existing = self.existing.is_some();
            theme::segmented(
                ui,
                &mut self.view,
                &[
                    (View::Plan, "  Planned layout  ", true),
                    (View::Current, "  Current factory  ", has_existing),
                    (View::Guide, "  Guide  ", true),
                ],
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let busy = self.busy.is_some();
                if theme::primary(ui, "Solve", !busy && has_factory)
                    .on_hover_text("Lay out and simulate the best factory for your progress")
                    .clicked()
                {
                    self.start_solve();
                }
                if theme::secondary(ui, "Simulate current", !busy && has_existing)
                    .on_hover_text("Run the exact simulation on the factory in your save")
                    .clicked()
                {
                    self.start_analyze(true);
                }
                if busy {
                    ui.add_space(6.0);
                    ui.add(egui::Spinner::new().color(theme::BTC));
                    ui.label(RichText::new(&self.status).color(theme::MUTED));
                }
            });
        });
        // hazard strip along the bottom edge
        let strip = Rect::from_min_max(
            Pos2::new(full.min.x - 16.0, full.max.y - 3.0),
            Pos2::new(full.max.x + 16.0, full.max.y),
        );
        theme::hazard(
            ui.painter(),
            strip,
            theme::alpha(theme::BTC, 200),
            theme::BG,
            7.0,
        );
    }

    // ------------------------------------------------------------------ goals

    /// Goal controls for the machines beyond the basic chains (only those the player has).
    fn goals_ui(&mut self, ui: &mut egui::Ui, ctx: &Ctx) {
        let data = self.data.clone();
        let bname = |id: &str| {
            data.building(id)
                .map(|b| b.name.clone())
                .unwrap_or_default()
        };
        let pname = |k| solver::goals::product_name(&data, k).unwrap_or_default();
        let has_vault = ctx.has("vault");
        let has_asm = ctx.has("assembly") && !ctx.assembly_jobs.is_empty();
        let has_forge = ctx.forge.is_some();
        let has_ref = ctx.has("refinery");
        if !(has_vault || has_asm || has_forge || has_ref) {
            return;
        }
        ui.add_space(6.0);
        theme::section(ui, "Goals");
        egui::Grid::new("goals")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                if has_vault {
                    ui.checkbox(
                        &mut self.goals.catch_finds,
                        format!("Catch finds ({})", bname("vault")),
                    )
                    .on_hover_text(
                        "Put vaults in front of the Rest seller so finds are kept, not sold.",
                    );
                    ui.add_enabled(
                        self.goals.catch_finds,
                        egui::DragValue::new(&mut self.goals.vault_hours)
                            .range(0.0..=48.0)
                            .speed(0.25)
                            .suffix(" h room"),
                    )
                    .on_hover_text("Plan enough vault places for this many hours of finds.");
                    ui.end_row();
                }
                if has_asm {
                    ui.label(bname("assembly"));
                    let label = |g: AssemblyGoal| match g {
                        AssemblyGoal::Off => "Off".to_string(),
                        AssemblyGoal::Auto => "Auto (best)".to_string(),
                        AssemblyGoal::Job(j) => pname((4, 5, j as i32)),
                    };
                    egui::ComboBox::from_id_salt("asm_goal")
                        .selected_text(label(self.goals.assembly))
                        .show_ui(ui, |ui| {
                            let mut opts = vec![AssemblyGoal::Off, AssemblyGoal::Auto];
                            opts.extend(ctx.assembly_jobs.iter().map(|&j| AssemblyGoal::Job(j)));
                            for o in opts {
                                ui.selectable_value(&mut self.goals.assembly, o, label(o));
                            }
                        });
                    ui.end_row();
                    if let AssemblyGoal::Job(j) = self.goals.assembly {
                        if !ctx.assembly_jobs.contains(&j) {
                            self.goals.assembly = AssemblyGoal::Auto;
                        }
                    }
                }
                if has_forge && self.objective != Objective::Mix {
                    let forced = self.objective == Objective::Forge;
                    let mut on = self.goals.forge || forced;
                    if ui
                        .add_enabled(
                            !forced,
                            egui::Checkbox::new(&mut on, format!("Feed the {}", bname("forge"))),
                        )
                        .on_hover_text(
                            "Tap lines whose product the current forge stage still needs.",
                        )
                        .changed()
                    {
                        self.goals.forge = on;
                    }
                    ui.label("");
                    ui.end_row();
                }
                if has_ref {
                    ui.label(bname("refinery"));
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.goals.refinery_auto, "Suggest")
                            .on_hover_text(
                                "Let the planner add them one at a time for as long as your drums last and the factory gets better.",
                            );
                        if !self.goals.refinery_auto {
                            ui.add(
                                egui::DragValue::new(&mut self.goals.refineries)
                                    .range(0..=solver::MAX_REFINERIES),
                            );
                        }
                        let label = |m: RefineryMode| match m {
                            RefineryMode::Auto => "Auto".to_string(),
                            RefineryMode::Granulate => pname((1, 2, 0)),
                            RefineryMode::Fuel => pname((3, 3, 0)),
                        };
                        let on = self.goals.refinery_auto || self.goals.refineries > 0;
                        ui.add_enabled_ui(on, |ui| {
                            egui::ComboBox::from_id_salt("ref_mode")
                                .selected_text(label(self.goals.refinery_mode))
                                .show_ui(ui, |ui| {
                                    for m in [
                                        RefineryMode::Auto,
                                        RefineryMode::Granulate,
                                        RefineryMode::Fuel,
                                    ] {
                                        ui.selectable_value(
                                            &mut self.goals.refinery_mode,
                                            m,
                                            label(m),
                                        );
                                    }
                                });
                        });
                    });
                    ui.end_row();
                    let mut given = self.goals.drums_per_hour.is_some();
                    let calculated = ctx.rates.drums.per_hour;
                    if ui
                        .checkbox(&mut given, "Drums per hour")
                        .on_hover_text(
                            "Full drums you can bring to the factory. Unticked: calculated from your upgrades.",
                        )
                        .changed()
                    {
                        self.goals.drums_per_hour = given.then_some(calculated.max(4.0));
                    }
                    match &mut self.goals.drums_per_hour {
                        Some(d) => {
                            ui.add(
                                egui::DragValue::new(d)
                                    .range(0.0..=10000.0)
                                    .speed(0.5)
                                    .max_decimals(1),
                            );
                        }
                        None => {
                            ui.label(
                                RichText::new(format!("{calculated:.0} (calculated)"))
                                    .color(theme::MUTED),
                            );
                        }
                    }
                    ui.end_row();
                }
            });
    }

    /// Presets and one priority row per goal for combined plans.
    fn mix_ui(&mut self, ui: &mut egui::Ui, ctx: &Ctx) {
        use Priority::{First, High, Low, Normal, Off};
        ui.add_space(6.0);
        theme::section(ui, "Combine");
        // coins, finds, forge, assembly, scrap
        let presets = [
            (
                "Finds + forge + coins",
                Mix([High, First, Normal, Off, Off]),
                "Catch every find, fill the forge stage on the side, sell the rest.",
            ),
            (
                "Forge + coins",
                Mix([High, Off, High, Off, Off]),
                "Fill the forge stage without giving up much income.",
            ),
            (
                "Everything",
                Mix([High, First, Normal, Normal, Low]),
                "All goals at once: finds always, then income, forge, assembled parts and scrap.",
            ),
        ];
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (name, mix, tip) in presets {
                // leave out presets whose name mentions something that is not unlocked yet
                let shown = MixGoal::ALL
                    .iter()
                    .all(|&g| mix.get(g) == Off || g.unlocked(ctx) || name == "Everything");
                if shown
                    && theme::secondary(ui, name, true)
                        .on_hover_text(tip)
                        .clicked()
                {
                    self.goals.mix = mix;
                }
            }
        });
        ui.add_space(4.0);
        egui::Grid::new("mix")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                for g in MixGoal::ALL {
                    if !g.unlocked(ctx) {
                        continue;
                    }
                    ui.label(g.label());
                    let mut p = self.goals.mix.get(g);
                    egui::ComboBox::from_id_salt(("mix", g as usize))
                        .selected_text(p.label())
                        .width(96.0)
                        .show_ui(ui, |ui| {
                            for o in Priority::ALL {
                                ui.selectable_value(&mut p, o, o.label());
                            }
                        });
                    self.goals.mix.set(g, p);
                    ui.end_row();
                }
            });
        ui.label(
            RichText::new(
                "Always = as much as possible before anything else. The rest is balanced by priority.",
            )
            .size(11.5)
            .color(theme::FAINT),
        );
    }

    // ------------------------------------------------------------------ guide

    fn guide(&mut self, ui: &mut egui::Ui) {
        let sections = crate::guide::build(&self.data, &self.st);
        if sections.is_empty() {
            empty_state(
                ui,
                "Guide",
                "Load your save or set your upgrades. The guide covers only what you have unlocked.",
            );
            return;
        }
        let cols = if ui.available_width() > 900.0 { 2 } else { 1 };
        ui.columns(cols, |c| {
            for (i, sec) in sections.iter().enumerate() {
                let ui = &mut c[i % cols];
                theme::card(ui, |ui| {
                    theme::section(ui, &sec.title);
                    if !sec.intro.is_empty() {
                        ui.label(RichText::new(&sec.intro).size(12.0).color(theme::FAINT));
                        ui.add_space(4.0);
                    }
                    for r in &sec.rows {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(RichText::new(&r.head).strong().color(theme::BTC));
                            ui.label(RichText::new(&r.text).size(12.5));
                        });
                        ui.add_space(2.0);
                    }
                });
                ui.add_space(8.0);
            }
        });
    }

    // ------------------------------------------------------------------ left panel

    fn left(&mut self, ui: &mut egui::Ui) {
        let data = self.data.clone();
        let prog = Progression::new(&data);
        let stats = prog.stats(&self.st);

        theme::card(ui, |ui| {
            theme::section(ui, "Save & progress");
            ui.label(
                RichText::new(&self.save_info)
                    .color(theme::MUTED)
                    .size(12.5),
            );
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.save_path)
                        .hint_text("save.json (empty = newest)")
                        .desired_width(ui.available_width() - 84.0),
                );
                if ui.button("Load save").clicked() {
                    self.load_save();
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Coins").color(theme::MUTED));
                ui.add(
                    egui::DragValue::new(&mut self.st.coins)
                        .speed(100.0)
                        .range(0.0..=1e15)
                        .custom_formatter(|v, _| thousands(v)),
                );
                ui.label(RichText::new("Prices").color(theme::MUTED));
                ui.add(
                    egui::DragValue::new(&mut self.st.price_percent)
                        .range(100..=400)
                        .suffix(" %"),
                );
            });
            ui.collapsing(RichText::new("Progress file").color(theme::MUTED), |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.state_path)
                            .desired_width(ui.available_width() - 120.0),
                    );
                    if ui
                        .small_button("Save")
                        .on_hover_text("Write your upgrade levels to a JSON file")
                        .clicked()
                    {
                        self.status = match serde_json::to_string_pretty(&self.st)
                            .map_err(|e| e.to_string())
                            .and_then(|t| {
                                std::fs::write(&self.state_path, t).map_err(|e| e.to_string())
                            }) {
                            Ok(_) => format!("Progress written to {}", self.state_path),
                            Err(e) => format!("Could not save progress: {e}"),
                        };
                    }
                    if ui.small_button("Load").clicked() {
                        match std::fs::read_to_string(&self.state_path)
                            .map_err(|e| e.to_string())
                            .and_then(|t| {
                                serde_json::from_str::<PlayerState>(&t).map_err(|e| e.to_string())
                            }) {
                            Ok(mut st) => {
                                let fixes = Progression::new(&self.data).sanitize(&mut st);
                                self.st = st;
                                self.solution = None;
                                self.save_info = format!(
                                    "Progress loaded from file{}",
                                    if fixes.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" ({} level(s) fixed)", fixes.len())
                                    }
                                );
                            }
                            Err(e) => self.error = format!("Could not load progress: {e}"),
                        }
                    }
                });
            });
        });
        ui.add_space(8.0);

        theme::card(ui, |ui| {
            theme::section(ui, "Objective");
            let ctx = Ctx::new(&data, &prog, &self.st);
            let has_vault = ctx.has("vault");
            let has_asm = ctx.has("assembly") && !ctx.assembly_jobs.is_empty();
            let has_forge = ctx.forge.is_some();
            theme::segmented(
                ui,
                &mut self.objective,
                &[
                    (Objective::Coins, "Max coins", true),
                    (Objective::Scrap, "Max scrap", true),
                    (Objective::Roi, "Best ROI", true),
                ],
            );
            if has_vault || has_asm || has_forge {
                ui.add_space(2.0);
                theme::segmented(
                    ui,
                    &mut self.objective,
                    &[
                        (Objective::Finds, "Catch finds", has_vault),
                        (Objective::Assembly, "Assembly", has_asm),
                        (Objective::Forge, "Tool forge", has_forge),
                        (Objective::Mix, "Combine", true),
                    ],
                );
            }
            ui.label(
                RichText::new(match self.objective {
                    Objective::Coins => "Highest simulated income per second.",
                    Objective::Scrap => "Most scrap loads processed per second.",
                    Objective::Roi => "Fastest payback of the build cost within the budget.",
                    Objective::Finds => "Catch every find in a vault, then the most coins.",
                    Objective::Assembly => "Most assembled parts per hour, then the most coins.",
                    Objective::Forge => "Fill the tool forge's current stage fastest.",
                    Objective::Mix => "Several goals in one factory, each with its own priority.",
                })
                .size(11.5)
                .color(theme::FAINT),
            );
            if self.objective == Objective::Mix {
                self.mix_ui(ui, &ctx);
            }
            self.goals_ui(ui, &ctx);
            ui.add_space(6.0);
            theme::section(ui, "Budget");
            theme::segmented(
                ui,
                &mut self.budget_mode,
                &[
                    (BudgetMode::Auto, "Coins + refund", true),
                    (BudgetMode::Custom, "Custom", true),
                    (BudgetMode::Unlimited, "Unlimited", true),
                ],
            );
            match self.budget_mode {
                BudgetMode::Auto => {
                    let refund = self.refund
                        - if self.keep_cranes {
                            self.refund_cranes
                        } else {
                            0.0
                        };
                    ui.label(
                        RichText::new(format!(
                            "{} coins + {} refund for tearing down the current factory",
                            thousands(self.st.coins),
                            thousands(refund)
                        ))
                        .size(11.5)
                        .color(theme::FAINT),
                    );
                }
                BudgetMode::Custom => {
                    ui.add(
                        egui::DragValue::new(&mut self.budget)
                            .speed(500.0)
                            .range(0.0..=1e15)
                            .prefix("Budget ")
                            .custom_formatter(|v, _| thousands(v)),
                    );
                }
                BudgetMode::Unlimited => {}
            }
            ui.add_space(6.0);
            theme::section(ui, "Constraints");
            egui::Grid::new("constraints")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.checkbox(&mut self.limit_machines, "Max machines");
                    ui.add_enabled(
                        self.limit_machines,
                        egui::DragValue::new(&mut self.max_machines).range(1..=500),
                    );
                    ui.end_row();
                    let maxc = prog.max_cranes(&stats).max(1) as usize;
                    ui.checkbox(&mut self.fix_cranes, "Crane count");
                    ui.add_enabled(
                        self.fix_cranes,
                        egui::DragValue::new(&mut self.crane_count).range(1..=maxc),
                    );
                    ui.end_row();
                });
            ui.add_enabled(
                self.existing.is_some(),
                egui::Checkbox::new(&mut self.keep_cranes, "Keep existing cranes in place"),
            );
            ui.checkbox(&mut self.buy_upgrades, "Buy upgrades when they pay")
                .on_hover_text(
                    "Coins spent on an upgrade are coins not spent on buildings. With this on, the \
                     planner buys the levels that leave the best factory for your budget. Only \
                     upgrades you can see, and only ones that change numbers, never content.",
                );
            ui.checkbox(&mut self.roadmap, "Roadmap: what to save for next")
                .on_hover_text(
                    "With Max coins: the upgrades and factory growth to save for, in order.",
                );
            if prog.crane_filter_available(&stats) {
                ui.add(
                    egui::Slider::new(&mut self.filter_hit, 0.3..=1.0)
                        .text("filter hit rate")
                        .custom_formatter(|v, _| format!("{:.0} %", v * 100.0)),
                )
                .on_hover_text(
                    "Share of a filtered crane's lifts that match its filter. Depends on the scrap \
                     heap around the crane; 100 % = matching scrap always on top.",
                );
            }
            if Ctx::new(&data, &prog, &self.st).rates.drones.total > 0 {
                let t = &mut self.st.drone_trip;
                ui.add(
                    egui::Slider::new(&mut t.distance, 0.0..=80.0)
                        .text("drone flight (m)")
                        .fixed_decimals(0),
                )
                .on_hover_text(
                    "How far your drones fly from a crane's belt to the scrap they pick up. Scrap next to the deck is about 8 to 10 m away; raise it when that is used up.",
                );
                ui.add(
                    egui::Slider::new(&mut t.depth, 0.0..=90.0)
                        .text("pickup depth (m)")
                        .fixed_decimals(0),
                )
                .on_hover_text(
                    "How far the scrap surface next to the deck lies below ground level.",
                );
            }
            ui.add(egui::Slider::new(&mut self.fps, 20.0..=120.0).text("sim fps"))
                .on_hover_text("Simulation step rate. 60 matches the game.");
        });
        ui.add_space(8.0);

        // upgrades (spoiler-safe: owned + optionally the next unlockable step)
        let mut owned: Vec<usize> = Vec::new();
        let mut avail: Vec<usize> = Vec::new();
        for i in prog.visible_upgrades(&self.st, self.show_available) {
            match prog.visibility(&self.st, i) {
                Visibility::Owned => owned.push(i),
                Visibility::Available => avail.push(i),
                Visibility::Hidden => {}
            }
        }
        let mut change: Option<(String, i32)> = None;
        theme::card(ui, |ui| {
            ui.horizontal(|ui| {
                theme::section(ui, "Upgrades");
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    theme::pill(ui, &format!("{} owned", owned.len()), theme::MUTED);
                });
            });
            let mut cat = String::new();
            for &i in &owned {
                let u = &data.upgrades[i];
                if u.category != cat {
                    cat = u.category.clone();
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(cat.to_uppercase())
                            .size(10.5)
                            .color(theme::FAINT),
                    );
                }
                let lvl = prog.level(&self.st, &u.id);
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 92.0).max(40.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(w, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add(egui::Label::new(RichText::new(&u.name).size(13.0)).truncate())
                                .on_hover_text(&u.description);
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        if ui
                            .add_enabled(lvl < u.max_level, egui::Button::new("+").small())
                            .clicked()
                        {
                            change = Some((u.id.clone(), lvl + 1));
                        }
                        let done = lvl >= u.max_level;
                        ui.label(
                            RichText::new(format!("{lvl}/{}", u.max_level))
                                .monospace()
                                .color(if done { theme::OK } else { theme::TEXT }),
                        );
                        if ui
                            .add_enabled(lvl > 0, egui::Button::new("−").small())
                            .clicked()
                        {
                            change = Some((u.id.clone(), lvl - 1));
                        }
                    });
                });
            }
            ui.add_space(6.0);
            ui.checkbox(&mut self.show_available, "Show \"Available to Unlock\"")
                .on_hover_text("Upgrades whose prerequisites you already have. Nothing further down the tree is ever shown.");
            if self.show_available && !avail.is_empty() {
                ui.add_space(4.0);
                egui::Frame::NONE
                    .fill(theme::alpha(theme::BTC, 14))
                    .stroke(Stroke::new(1.0_f32, theme::alpha(theme::BTC, 70)))
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(format!("AVAILABLE TO UNLOCK ({})", avail.len()))
                                .font(theme::bold(11.0))
                                .color(theme::BTC),
                        );
                        for &i in &avail {
                            let u = &data.upgrades[i];
                            ui.horizontal(|ui| {
                                let cost = prog
                                    .next_cost(&self.st, i)
                                    .map(thousands)
                                    .unwrap_or_default();
                                let w = (ui.available_width() - 120.0).max(40.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(w, 22.0),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(RichText::new(&u.name).size(13.0))
                                                .truncate(),
                                        )
                                        .on_hover_text(&u.description);
                                    },
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .small_button("Unlock")
                                        .on_hover_text("Mark as bought (level 1)")
                                        .clicked()
                                    {
                                        change = Some((u.id.clone(), 1));
                                    }
                                    ui.label(RichText::new(cost).size(12.0).color(theme::MUTED));
                                });
                            });
                        }
                    });
            }
        });
        if let Some((id, l)) = change {
            match prog.set_level(&mut self.st, &id, l) {
                Ok(c) if !c.is_empty() => {
                    self.status = format!("{} dependent level(s) lowered with it.", c.len())
                }
                Ok(_) => {}
                Err(e) => self.error = e,
            }
            self.solution = None;
        }
        ui.add_space(8.0);

        theme::card(ui, |ui| {
            theme::section(ui, "Deck");
            if !prog.has_factory(&stats) {
                ui.colored_label(
                    theme::AMBER,
                    "The factory is not unlocked in this progress state.",
                );
            }
            egui::Grid::new("deck").num_columns(2).show(ui, |ui| {
                ui.label(RichText::new("Open zones").color(theme::MUTED));
                ui.label(format!("{} + start zone", prog.open_zones(&stats)));
                ui.end_row();
                ui.label(RichText::new("Cranes allowed").color(theme::MUTED));
                ui.label(format!("{}", prog.max_cranes(&stats)));
                ui.end_row();
            });
            if prog.open_zones(&stats) > 0 {
                ui.checkbox(
                    &mut self.st.deck_north_first,
                    "Zones were opened north side first",
                );
            }
        });
        ui.add_space(8.0);
    }

    // ------------------------------------------------------------------ right panel

    fn right(&mut self, ui: &mut egui::Ui) {
        if !self.error.is_empty() {
            egui::Frame::NONE
                .fill(theme::alpha(theme::BAD, 24))
                .stroke(Stroke::new(1.0_f32, theme::alpha(theme::BAD, 110)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.colored_label(theme::BAD, &self.error);
                });
            ui.add_space(8.0);
        }
        let w = ui.available_width();
        let tw = (w - 8.0) / 2.0;
        match self.view {
            View::Current => {
                let (ev, notes) = match &self.current {
                    Some(c) => (&c.0, &c.1),
                    None => {
                        empty_state(
                            ui,
                            "Current factory",
                            "Press \"Simulate current\" to measure the factory in your save with the exact game simulation.",
                        );
                        return;
                    }
                };
                kpis(ui, ev, tw, None, None);
                ui.add_space(8.0);
                if notes.is_empty() {
                    theme::pill(ui, "✔  All connection rules hold", theme::OK);
                } else {
                    theme::pill(ui, &format!("⚠  {} note(s)", notes.len()), theme::AMBER);
                }
                ui.add_space(8.0);
                if let Some(bp) = &self.existing {
                    theme::card(ui, |ui| {
                        theme::section(ui, "Buildings");
                        building_table(ui, &self.data, bp, ev);
                    });
                    ui.add_space(8.0);
                }
                if !notes.is_empty() {
                    theme::card(ui, |ui| {
                        theme::section(ui, "Notes");
                        for n in notes {
                            ui.label(RichText::new(n).size(12.5));
                        }
                    });
                }
            }
            View::Plan | View::Guide => {
                let sol = match &self.solution {
                    Some(s) => s,
                    None => {
                        empty_state(
                            ui,
                            "No plan yet",
                            "Load your save (or set your upgrades), pick an objective and press Solve. The planner lays out candidates and measures each one with the exact factory simulation.",
                        );
                        return;
                    }
                };
                kpis(ui, &sol.eval, tw, Some(sol.cost), sol.budget);
                goal_kpis(ui, &self.data, sol, tw);
                if let Some(sh) = &sol.shopping {
                    ui.add_space(8.0);
                    theme::card(ui, |ui| shopping_ui(ui, sh, sol.cost));
                }
                if !sol.roadmap.is_empty() {
                    ui.add_space(8.0);
                    theme::card(ui, |ui| roadmap_ui(ui, &sol.roadmap));
                }
                if !sol.tradeoff.is_empty() {
                    ui.add_space(8.0);
                    theme::card(ui, |ui| tradeoff_ui(ui, sol));
                }
                if let Some(a) = &sol.refinery {
                    ui.add_space(8.0);
                    theme::card(ui, |ui| refinery_ui(ui, &self.data, a));
                }
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if sol.violations.is_empty() {
                        theme::pill(
                            ui,
                            &format!("✔  Valid · {} buildings", sol.blueprint.items.len()),
                            theme::OK,
                        );
                    } else {
                        theme::pill(
                            ui,
                            &format!("✖  {} rule violation(s)", sol.violations.len()),
                            theme::BAD,
                        );
                    }
                    if let Some((ev, _)) = &self.current {
                        let d = sol.eval.income - ev.income;
                        theme::pill(
                            ui,
                            &format!("{:+} /min vs current", thousands(d * 60.0)),
                            if d >= 0.0 { theme::BTC } else { theme::BAD },
                        );
                        if d > 0.0 && sol.cost > 0.0 {
                            theme::pill(
                                ui,
                                &format!(
                                    "pays back in {}",
                                    crate::solver::explain::fmt_secs(sol.cost.max(0.0) / d)
                                ),
                                theme::MUTED,
                            );
                        }
                    }
                });
                for v in &sol.violations {
                    ui.colored_label(theme::BAD, v);
                }
                ui.add_space(8.0);
                theme::card(ui, |ui| {
                    theme::section(ui, "Why this layout");
                    let advice: Vec<String> = sol
                        .refinery
                        .iter()
                        .flat_map(|a| crate::solver::explain::refinery_advice(&self.data, a))
                        .collect();
                    for l in sol.explanation.iter().skip(1).filter(|l| {
                        // shown in their own cards
                        !l.starts_with("Simulated alternatives")
                            && !l.starts_with("Goal - ")
                            && !advice.contains(l)
                    }) {
                        explain_line(ui, l);
                    }
                });
                ui.add_space(8.0);
                theme::card(ui, |ui| {
                    theme::section(ui, "Next upgrades");
                    let ups: Vec<_> = sol
                        .upgrades
                        .iter()
                        .filter(|u| self.show_available || self.st.levels.contains_key(&u.id))
                        .take(8)
                        .collect();
                    if ups.is_empty() {
                        ui.label(
                            RichText::new("No visible upgrade raises factory income.")
                                .color(theme::MUTED),
                        );
                    } else {
                        egui::Grid::new("roi")
                            .num_columns(4)
                            .spacing([12.0, 5.0])
                            .striped(true)
                            .show(ui, |ui| {
                                for h in ["Upgrade", "Cost", "+coins/min", "Payback"] {
                                    ui.label(RichText::new(h).size(11.0).color(theme::FAINT));
                                }
                                ui.end_row();
                                for (k, u) in ups.iter().enumerate() {
                                    ui.label(RichText::new(&u.name).color(if k == 0 {
                                        theme::BTC
                                    } else {
                                        theme::TEXT
                                    }));
                                    ui.label(thousands(u.cost));
                                    ui.label(
                                        RichText::new(format!(
                                            "+{}",
                                            thousands(u.gain_per_second * 60.0)
                                        ))
                                        .color(theme::OK),
                                    );
                                    ui.label(crate::solver::explain::fmt_secs(u.payback_seconds));
                                    ui.end_row();
                                }
                            });
                    }
                });
                ui.add_space(8.0);
                theme::card(ui, |ui| {
                    theme::section(ui, "Simulated candidates");
                    let best = sol
                        .candidates
                        .iter()
                        .filter_map(|c| c.sim_income)
                        .fold(0.0f64, f64::max)
                        .max(1e-9);
                    for c in &sol.candidates {
                        ui.horizontal(|ui| match c.sim_income {
                            Some(i) => {
                                theme::meter(ui, (i / best) as f32, 46.0);
                                ui.label(
                                    RichText::new(format!("{}/min", thousands(i * 60.0)))
                                        .monospace()
                                        .size(12.0),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&c.label).size(11.5).color(theme::MUTED),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(format!(
                                    "{}\ncost {}",
                                    c.label,
                                    thousands(c.cost)
                                ));
                            }
                            None => {
                                ui.label(
                                    RichText::new(format!("{}: {}", c.label, c.note))
                                        .size(11.5)
                                        .color(theme::FAINT),
                                );
                            }
                        });
                    }
                });
                ui.add_space(8.0);
                let mut written: Option<Result<crate::save::write::WriteReport, String>> = None;
                let mut undone: Option<Result<PathBuf, String>> = None;
                theme::card(ui, |ui| {
                    theme::section(ui, "Build it in your save");
                    let path = PathBuf::from(self.save_path.trim());
                    let loaded = self.existing.is_some() && path.is_file();
                    if !loaded {
                        ui.label(
                            RichText::new("Load a save to write this plan into it.")
                                .color(theme::MUTED),
                        );
                        return;
                    }
                    ui.label(
                        RichText::new(
                            "Tears down the factory in the save (every building refunds what it \
                             cost), buys the upgrades above and places this layout with its \
                             settings and drones, paid from your coins. The save is backed up first.",
                        )
                        .size(12.0)
                        .color(theme::MUTED),
                    );
                    ui.add_space(4.0);
                    if !self.confirm_write {
                        ui.horizontal(|ui| {
                            if theme::primary(ui, "Write to save...", sol.violations.is_empty())
                                .clicked()
                            {
                                self.confirm_write = true;
                            }
                            let has_backup = !crate::save::write::backups(&path).is_empty();
                            if theme::secondary(ui, "Undo last write", has_backup).clicked() {
                                undone = Some(
                                    crate::save::write::restore_latest(&path)
                                        .map_err(|e| format!("{e:#}")),
                                );
                            }
                        });
                    } else {
                        let up = sol.shopping.as_ref().map_or(0.0, |s| s.spent);
                        egui::Frame::NONE
                            .fill(theme::alpha(theme::BTC, 18))
                            .stroke(Stroke::new(1.0_f32, theme::alpha(theme::BTC, 120)))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new("Write this plan into the save?").strong());
                                ui.label(format!(
                                    "Removes {} building(s) for {} back, places {} for {}{}.",
                                    self.existing.as_ref().map_or(0, |b| b.items.len()),
                                    thousands(self.refund),
                                    sol.blueprint.items.iter().filter(|i| !i.fixed).count(),
                                    thousands(sol.cost),
                                    if up > 0.0 {
                                        format!(" and buys upgrades for {}", thousands(up))
                                    } else {
                                        String::new()
                                    }
                                ));
                                ui.label(
                                    RichText::new(format!(
                                        "Close Lost Bitcoin first. File: {}",
                                        path.display()
                                    ))
                                    .size(11.5)
                                    .color(theme::MUTED),
                                );
                                ui.horizontal(|ui| {
                                    if theme::primary(ui, "Write it", true).clicked() {
                                        written = Some(
                                            crate::save::write::apply(&self.data, &path, sol)
                                                .map_err(|e| format!("{e:#}")),
                                        );
                                    }
                                    if theme::secondary(ui, "Cancel", true).clicked() {
                                        self.confirm_write = false;
                                    }
                                });
                            });
                    }
                });
                if let Some(r) = written {
                    self.confirm_write = false;
                    match r {
                        Ok(rep) => {
                            self.status = crate::report::write_report(&rep).join(" ");
                            self.error.clear();
                            self.load_save_keep_plan();
                        }
                        Err(e) => self.error = e,
                    }
                }
                if let Some(r) = undone {
                    match r {
                        Ok(b) => {
                            self.status = format!("Save restored from {}", b.display());
                            self.error.clear();
                            self.load_save_keep_plan();
                        }
                        Err(e) => self.error = e,
                    }
                }
                let Some(sol) = &self.solution else {
                    return;
                };
                ui.add_space(8.0);
                theme::card(ui, |ui| {
                    theme::section(ui, "Export");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.export_path)
                                .desired_width(ui.available_width() - 104.0),
                        );
                        if ui.button("Export JSON").clicked() {
                            let txt = crate::report::json(&self.data, sol);
                            self.status = match std::fs::write(&self.export_path, txt) {
                                Ok(_) => format!("Blueprint written to {}", self.export_path),
                                Err(e) => format!("Export failed: {e}"),
                            };
                        }
                    });
                    if ui.button("Copy ASCII diagram").clicked() {
                        let prog = Progression::new(&self.data);
                        let deck = solver::deck_for(&self.data, &prog, &sol.state(&self.st));
                        ui.ctx()
                            .copy_text(crate::report::ascii(&self.data, &deck, &sol.blueprint));
                        self.status = "ASCII diagram copied to the clipboard.".into();
                    }
                });
            }
        }
    }

    // ------------------------------------------------------------------ canvas

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let prog = Progression::new(&self.data);
        let planned = match (&self.view, &self.solution) {
            (View::Plan, Some(sol)) => sol.state(&self.st),
            _ => self.st.clone(),
        };
        let deck = solver::deck_for(&self.data, &prog, &planned);
        let full = ui.max_rect();
        let resp = ui.allocate_rect(full, Sense::click_and_drag());

        // zoom / pan
        if resp.double_clicked() {
            self.zoom = 1.0;
            self.pan = Vec2::ZERO;
        }
        if resp.dragged() {
            self.pan += resp.drag_delta();
        }
        // default view: the open part of the deck plus everything placed, with a small margin
        let (mut bx0, mut bz0, mut bx1, mut bz1) = (deck.w, deck.h, 0, 0);
        let mut grow = |x0: i32, z0: i32, x1: i32, z1: i32| {
            bx0 = bx0.min(x0);
            bz0 = bz0.min(z0);
            bx1 = bx1.max(x1);
            bz1 = bz1.max(z1);
        };
        for z in 0..deck.h {
            for x in 0..deck.w {
                if deck.zone[deck.idx(x, z)] <= deck.open_zones && deck.buildable[deck.idx(x, z)] {
                    grow(x, z, x + 1, z + 1);
                }
            }
        }
        let shown = match self.view {
            View::Plan | View::Guide => self.solution.as_ref().map(|s| &s.blueprint),
            View::Current => self.existing.as_ref(),
        };
        if let Some(bp) = shown {
            for it in &bp.items {
                grow(it.x, it.z, it.x + 3, it.z + 3);
            }
        }
        if bx1 <= bx0 || bz1 <= bz0 {
            (bx0, bz0, bx1, bz1) = (0, 0, deck.w, deck.h);
        }
        let (bx0, bz0) = ((bx0 - 2).max(0), (bz0 - 2).max(0));
        let (bx1, bz1) = ((bx1 + 2).min(deck.w), (bz1 + 2).min(deck.h));
        let fit = ((full.width() - 40.0) / (bx1 - bx0) as f32)
            .min((full.height() - 90.0) / (bz1 - bz0) as f32)
            .max(3.0);
        if let Some(hp) = resp.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                let old = self.zoom;
                self.zoom = (self.zoom * (scroll * 0.0025).exp()).clamp(0.6, 8.0);
                // keep the point under the cursor fixed
                let c = full.center() + self.pan;
                self.pan += (hp - c) * (1.0 - self.zoom / old);
            }
        }
        let cell = fit * self.zoom;
        let size = Vec2::new(cell * deck.w as f32, cell * deck.h as f32);
        // focus point (centre of the default view) in deck-local pixels
        let focus = Vec2::new(
            (bx0 + bx1) as f32 * 0.5 * cell,
            (deck.h as f32 - (bz0 + bz1) as f32 * 0.5) * cell,
        );
        let o = full.center() + self.pan - focus + Vec2::new(0.0, 10.0);
        let painter = ui.painter_at(full);
        let time = ui.input(|i| i.time) as f32;

        // background: dark blueprint with a faint dot grid
        painter.rect_filled(full, 0.0, theme::BG);
        let step = 22.0;
        let mut y = full.min.y + (self.pan.y.rem_euclid(step));
        while y < full.max.y {
            let mut x = full.min.x + (self.pan.x.rem_euclid(step));
            while x < full.max.x {
                painter.circle_filled(Pos2::new(x, y), 0.8, theme::alpha(theme::BP_LINE, 120));
                x += step;
            }
            y += step;
        }

        let cell_rect = |x: i32, z: i32, w: i32, h: i32| {
            Rect::from_min_size(
                Pos2::new(o.x + x as f32 * cell, o.y + (deck.h - z - h) as f32 * cell),
                Vec2::new(w as f32 * cell, h as f32 * cell),
            )
        };

        // deck plate
        let deck_rect = Rect::from_min_size(o, size);
        painter.rect_filled(
            deck_rect.expand(6.0),
            CornerRadius::same(4),
            theme::alpha(Color32::BLACK, 90),
        );
        painter.rect_filled(deck_rect, 0.0, theme::BP_BG);
        for z in 0..deck.h {
            for x in 0..deck.w {
                let i = deck.idx(x, z);
                if deck.zone[i] <= deck.open_zones && !deck.landing[i] {
                    painter.rect_filled(cell_rect(x, z, 1, 1), 0.0, theme::BP_OPEN);
                }
            }
        }
        // closed zones: faint hatch
        for z in 0..deck.h {
            for x in 0..deck.w {
                let i = deck.idx(x, z);
                if deck.zone[i] > deck.open_zones && (x + z) % 3 == 0 {
                    let r = cell_rect(x, z, 1, 1);
                    painter.line_segment(
                        [r.left_bottom(), r.right_top()],
                        Stroke::new(1.0_f32, theme::alpha(theme::BP_LINE, 90)),
                    );
                }
            }
        }
        // grid lines
        if cell >= 6.0 {
            for x in 0..=deck.w {
                let px = o.x + x as f32 * cell;
                let c = if x % 5 == 0 {
                    theme::BP_LINE_HI
                } else {
                    theme::BP_LINE
                };
                painter.line_segment(
                    [Pos2::new(px, o.y), Pos2::new(px, o.y + size.y)],
                    Stroke::new(if x % 5 == 0 { 1.0_f32 } else { 0.5 }, theme::alpha(c, 150)),
                );
            }
            for z in 0..=deck.h {
                let py = o.y + z as f32 * cell;
                let c = if z % 5 == 0 {
                    theme::BP_LINE_HI
                } else {
                    theme::BP_LINE
                };
                painter.line_segment(
                    [Pos2::new(o.x, py), Pos2::new(o.x + size.x, py)],
                    Stroke::new(if z % 5 == 0 { 1.0_f32 } else { 0.5 }, theme::alpha(c, 150)),
                );
            }
        }
        painter.rect_stroke(
            deck_rect,
            0.0,
            Stroke::new(1.5_f32, theme::BP_LINE_HI),
            StrokeKind::Outside,
        );
        // landing pad (hazard) and masts (bolted posts)
        for z in 0..deck.h {
            for x in 0..deck.w {
                let i = deck.idx(x, z);
                let r = cell_rect(x, z, 1, 1);
                if deck.landing[i] {
                    theme::hazard(
                        &painter,
                        r,
                        theme::alpha(theme::AMBER, 170),
                        Color32::from_rgb(30, 30, 24),
                        cell * 0.25,
                    );
                } else if deck.mast[i] {
                    painter.rect_filled(
                        r.shrink(cell * 0.08),
                        CornerRadius::same(2),
                        Color32::from_rgb(58, 66, 78),
                    );
                    painter.circle(
                        r.center(),
                        cell * 0.26,
                        Color32::from_rgb(88, 98, 112),
                        Stroke::new(1.0_f32, Color32::from_rgb(130, 140, 155)),
                    );
                }
            }
        }

        let (bp, ev): (Option<&Blueprint>, Option<&Eval>) = match self.view {
            View::Plan | View::Guide => (
                self.solution.as_ref().map(|s| &s.blueprint),
                self.solution.as_ref().map(|s| &s.eval),
            ),
            View::Current => (self.existing.as_ref(), self.current.as_ref().map(|c| &c.0)),
        };
        let title = match self.view {
            View::Plan | View::Guide => "PLANNED LAYOUT",
            View::Current => "CURRENT FACTORY",
        };
        painter.text(
            Pos2::new(full.min.x + 16.0, full.min.y + 14.0),
            Align2::LEFT_TOP,
            title,
            theme::bold(12.0),
            theme::MUTED,
        );
        painter.text(
            Pos2::new(full.max.x - 16.0, full.min.y + 14.0),
            Align2::RIGHT_TOP,
            "scroll to zoom · drag to pan · double-click to reset · north is up",
            FontId::proportional(11.0),
            theme::FAINT,
        );
        let bp = match bp {
            Some(b) => b,
            None => {
                let c = deck_rect.center();
                painter.rect_filled(
                    Rect::from_center_size(c, Vec2::new(330.0, 70.0)),
                    CornerRadius::same(8),
                    theme::alpha(theme::PANEL, 235),
                );
                painter.text(
                    c - Vec2::new(0.0, 10.0),
                    Align2::CENTER_CENTER,
                    match self.view {
                        View::Plan | View::Guide => "No layout yet",
                        View::Current => "No save loaded",
                    },
                    theme::bold(17.0),
                    theme::TEXT,
                );
                painter.text(
                    c + Vec2::new(0.0, 14.0),
                    Align2::CENTER_CENTER,
                    match self.view {
                        View::Plan | View::Guide => "Press Solve to design your factory",
                        View::Current => "Load a save to see your factory",
                    },
                    FontId::proportional(12.5),
                    theme::MUTED,
                );
                return;
            }
        };
        for &(x, z) in &bp.keepouts {
            painter.rect_stroke(
                cell_rect(x, z, 1, 1).shrink(cell * 0.18),
                CornerRadius::same(1),
                Stroke::new(1.0_f32, theme::alpha(theme::RUST, 60)),
                StrokeKind::Inside,
            );
        }
        // bottleneck = busiest machine
        let mut hottest = 0.0f64;
        if let Some(e) = ev {
            for (i, it) in bp.items.iter().enumerate() {
                if matches!(it.kind, Kind::Machine | Kind::Assembler) {
                    hottest = hottest.max(e.items.get(i).map(|s| s.util).unwrap_or(0.0));
                }
            }
        }
        let animate = self.animate && ev.is_some();
        let hover = resp.hover_pos();
        let mut hovered: Option<usize> = None;
        let mut present: Vec<(String, Kind)> = Vec::new();
        // belts first, buildings on top
        for pass in 0..2 {
            for (i, it) in bp.items.iter().enumerate() {
                let belt_like = it.kind.is_belt_like() || it.kind == Kind::Bridge;
                if (pass == 0) != belt_like {
                    continue;
                }
                let b = match self.data.building(&it.def) {
                    Some(b) => b,
                    None => continue,
                };
                if !present.iter().any(|(d, _)| *d == it.def) {
                    present.push((it.def.clone(), it.kind));
                }
                let (fx, fz) = if it.rot & 1 == 1 {
                    (b.size_z, b.size_x)
                } else {
                    (b.size_x, b.size_z)
                };
                let r = cell_rect(it.x, it.z, fx, fz);
                if !full.intersects(r) {
                    continue;
                }
                let st = ev.and_then(|e| e.items.get(i));
                let util = st.map(|s| s.util as f32);
                draw_item(&painter, it, r, cell, util, animate, time);
                if let (Some(u), true) = (util, hottest > 0.0) {
                    if matches!(it.kind, Kind::Machine | Kind::Assembler)
                        && u as f64 >= hottest - 0.01
                        && u > 0.85
                    {
                        let pulse = 0.5 + 0.5 * (time * 3.0).sin();
                        painter.rect_stroke(
                            r.expand(1.5),
                            CornerRadius::same(4),
                            Stroke::new(
                                2.0_f32,
                                theme::alpha(theme::BAD, (140.0 + 100.0 * pulse) as u8),
                            ),
                            StrokeKind::Outside,
                        );
                    }
                }
                if it.kind == Kind::Crane && st.map(|s| s.blocked > 0.02).unwrap_or(false) {
                    painter.rect_stroke(
                        r.expand(1.5),
                        CornerRadius::same(4),
                        Stroke::new(2.0_f32, theme::AMBER),
                        StrokeKind::Outside,
                    );
                }
                if let Some(h) = hover {
                    if r.contains(h) && (hovered.is_none() || !belt_like) {
                        hovered = Some(i);
                    }
                }
            }
        }
        if let Some(i) = hovered {
            let it = &bp.items[i];
            if let Some(b) = self.data.building(&it.def) {
                let (fx, fz) = if it.rot & 1 == 1 {
                    (b.size_z, b.size_x)
                } else {
                    (b.size_x, b.size_z)
                };
                painter.rect_stroke(
                    cell_rect(it.x, it.z, fx, fz).expand(2.0),
                    CornerRadius::same(4),
                    Stroke::new(1.5_f32, Color32::WHITE),
                    StrokeKind::Outside,
                );
            }
        }
        legend(&painter, &self.data, full, &present, ev.is_some());
        if animate {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }

        if let Some(h) = hover {
            let gx = ((h.x - o.x) / cell).floor() as i32;
            let gz = deck.h - 1 - ((h.y - o.y) / cell).floor() as i32;
            if hovered.is_none() && !(0..deck.w).contains(&gx) {
                return;
            }
            let data = self.data.clone();
            resp.on_hover_ui_at_pointer(|ui| {
                if let Some(i) = hovered {
                    let it = &bp.items[i];
                    let name = data
                        .building(&it.def)
                        .map(|b| b.name.clone())
                        .unwrap_or_default();
                    ui.label(
                        RichText::new(name)
                            .font(theme::bold(14.0))
                            .color(theme::BTC),
                    );
                    ui.label(
                        RichText::new(format!(
                            "({}, {}) facing {}",
                            it.x,
                            it.z,
                            ["north", "east", "south", "west"][it.rot as usize & 3]
                        ))
                        .color(theme::MUTED),
                    );
                    if it.kind == Kind::Crane {
                        let f = match it.setting & 0xFF {
                            1 => "Metal",
                            2 => "Plastic",
                            _ => "none",
                        };
                        ui.label(format!("filter {f} · drones {}", it.setting >> 8));
                    } else if it.kind == Kind::Sorter {
                        let way = |c: i32| {
                            ["ahead", "right", "left", "ahead"]
                                [((it.setting >> (2 * c)) & 3) as usize]
                        };
                        ui.label(format!(
                            "Metal {} · Plastic {} · Rest {}",
                            way(0),
                            way(1),
                            way(2)
                        ));
                    }
                    let makes = |s: i32| {
                        let key = match it.def.as_str() {
                            "printer" => (4, 2, s),
                            "assembly" => (4, 5, s),
                            "refinery" if s == 1 => (3, 3, 0),
                            "refinery" => (1, 2, 0),
                            _ => return None,
                        };
                        solver::goals::product_name(&self.data, key)
                    };
                    if let Some(p) = makes(it.setting) {
                        ui.label(match it.first_setting.and_then(makes) {
                            Some(f) => {
                                format!("set to {f} until the forge stage is full, then {p}")
                            }
                            None => format!("set to {p}"),
                        });
                    }
                    if it.role != "existing" {
                        ui.label(RichText::new(&it.role).color(theme::FAINT));
                    }
                    if let Some(s) = ev.and_then(|e| e.items.get(i)) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("busy").color(theme::MUTED));
                            theme::meter(ui, s.util as f32, 70.0);
                            ui.label(format!("{:.0} %", s.util * 100.0));
                        });
                        if s.blocked > 0.005 {
                            ui.label(
                                RichText::new(format!("blocked {:.0} %", s.blocked * 100.0))
                                    .color(theme::AMBER),
                            );
                        }
                        if s.produced > 0 {
                            ui.label(
                                RichText::new(format!("{} items handled", s.produced))
                                    .color(theme::FAINT),
                            );
                        }
                    }
                } else {
                    ui.label(RichText::new(format!("cell ({gx}, {gz})")).color(theme::MUTED));
                }
            });
        }
    }
}

// ---------------------------------------------------------------------- drawing helpers

fn dir_vec(rot: i32) -> Vec2 {
    Vec2::new(
        crate::sim::DIR_X[rot as usize & 3] as f32,
        -crate::sim::DIR_Z[rot as usize & 3] as f32,
    )
}

fn chevron(p: &egui::Painter, c: Pos2, d: Vec2, s: f32, col: Color32, w: f32) {
    let n = Vec2::new(-d.y, d.x);
    let tip = c + d * s * 0.45;
    p.add(egui::Shape::line(
        vec![
            tip - d * s * 0.5 + n * s * 0.5,
            tip,
            tip - d * s * 0.5 - n * s * 0.5,
        ],
        Stroke::new(w, col),
    ));
}

fn item_color(kind: Kind) -> Color32 {
    match kind {
        Kind::Crane => theme::BTC,
        Kind::Seller => theme::OK,
        Kind::Sorter => Color32::from_rgb(160, 120, 240),
        Kind::Splitter | Kind::Merger | Kind::Crossing | Kind::Bridge => theme::STEEL,
        Kind::Vault => Color32::from_rgb(220, 190, 90),
        Kind::Forge | Kind::Refinery => theme::RUST,
        Kind::Machine | Kind::Assembler => Color32::from_rgb(96, 140, 190),
        _ => theme::MUTED,
    }
}

fn draw_item(
    p: &egui::Painter,
    it: &crate::solver::layout::BpItem,
    r: Rect,
    cell: f32,
    util: Option<f32>,
    animate: bool,
    time: f32,
) {
    let d = dir_vec(it.rot);
    match it.kind {
        Kind::Belt | Kind::Bridge => {
            let track = r.shrink(cell * 0.12);
            p.rect_filled(track, CornerRadius::same(1), Color32::from_rgb(30, 42, 56));
            let flow = util.unwrap_or(0.0).clamp(0.0, 1.0);
            let col = if util.is_some() {
                theme::lerp(Color32::from_rgb(70, 90, 110), theme::AMBER, flow.sqrt())
            } else {
                Color32::from_rgb(110, 130, 150)
            };
            let phase = if animate && flow > 0.01 {
                (time * 1.6).fract() - 0.5
            } else {
                0.0
            };
            let c = r.center() + d * cell * phase * 0.5;
            chevron(p, c, d, cell * 0.55, col, (cell * 0.09).clamp(1.0, 2.2));
        }
        Kind::Splitter | Kind::Merger | Kind::Crossing | Kind::Sorter => {
            let col = item_color(it.kind);
            p.rect_filled(
                r.shrink(cell * 0.1),
                CornerRadius::same(2),
                Color32::from_rgb(30, 42, 56),
            );
            let c = r.center();
            let s = cell * 0.36;
            let pts = vec![
                c + Vec2::new(0.0, -s),
                c + Vec2::new(s, 0.0),
                c + Vec2::new(0.0, s),
                c + Vec2::new(-s, 0.0),
            ];
            p.add(egui::Shape::convex_polygon(
                pts,
                theme::alpha(col, 210),
                Stroke::new(1.0_f32, col),
            ));
            if it.kind != Kind::Merger {
                chevron(
                    p,
                    c + d * cell * 0.1,
                    d,
                    cell * 0.35,
                    theme::BG,
                    (cell * 0.08).clamp(1.0, 2.0),
                );
            }
        }
        _ => {
            let col = item_color(it.kind);
            let body = r.shrink(cell * 0.08);
            let rad = CornerRadius::same((cell * 0.18).clamp(2.0, 6.0) as u8);
            let base = Color32::from_rgb(30, 40, 54);
            let (fill, edge) = match (it.kind, util) {
                (Kind::Machine | Kind::Assembler, Some(u)) => {
                    (theme::lerp(base, theme::heat(u), 0.30), theme::heat(u))
                }
                _ => (theme::lerp(base, col, 0.22), col),
            };
            p.rect_filled(body, rad, fill);
            p.rect_stroke(body, rad, Stroke::new(1.2_f32, edge), StrokeKind::Inside);
            // header strip
            let strip =
                Rect::from_min_size(body.min, Vec2::new(body.width(), (cell * 0.16).max(2.0)));
            p.rect_filled(
                strip
                    .shrink2(Vec2::new(cell * 0.15, 0.0))
                    .translate(Vec2::new(0.0, cell * 0.12)),
                CornerRadius::same(1),
                theme::alpha(edge, 200),
            );
            let c = body.center();
            match it.kind {
                Kind::Crane => {
                    // gantry + hook
                    let s = body.width().min(body.height()) * 0.32;
                    p.line_segment(
                        [c + Vec2::new(-s, -s * 0.6), c + Vec2::new(s, -s * 0.6)],
                        Stroke::new((cell * 0.12).max(1.5), col),
                    );
                    p.line_segment(
                        [c + Vec2::new(0.0, -s * 0.6), c + Vec2::new(0.0, s * 0.35)],
                        Stroke::new((cell * 0.06).max(1.0), theme::TEXT),
                    );
                    p.circle_stroke(
                        c + Vec2::new(0.0, s * 0.55),
                        s * 0.22,
                        Stroke::new((cell * 0.07).max(1.0), theme::TEXT),
                    );
                    let drones = it.setting >> 8;
                    let filt = match it.setting & 0xFF {
                        1 => "M",
                        2 => "P",
                        _ => "",
                    };
                    if cell >= 8.0 && (drones > 0 || !filt.is_empty()) {
                        let mut t = String::from(filt);
                        if drones > 0 {
                            if !t.is_empty() {
                                t.push(' ');
                            }
                            t += &format!("{drones}✈");
                        }
                        p.text(
                            body.right_bottom() - Vec2::new(cell * 0.15, cell * 0.1),
                            Align2::RIGHT_BOTTOM,
                            t,
                            theme::bold((cell * 0.42).clamp(8.0, 13.0)),
                            theme::AMBER,
                        );
                    }
                }
                Kind::Seller => {
                    p.circle(
                        c,
                        body.width().min(body.height()) * 0.28,
                        theme::alpha(theme::OK, 60),
                        Stroke::new(1.2_f32, theme::OK),
                    );
                    p.text(
                        c,
                        Align2::CENTER_CENTER,
                        "₿",
                        theme::bold((cell * 0.8).clamp(8.0, 22.0)),
                        theme::OK,
                    );
                }
                _ => {
                    let label = crate::report::glyph(&it.def, it.kind, it.rot).to_string();
                    p.text(
                        c,
                        Align2::CENTER_CENTER,
                        label,
                        theme::bold((cell * 0.8).clamp(8.0, 24.0)),
                        theme::alpha(theme::TEXT, 230),
                    );
                    if let Some(u) = util {
                        if cell >= 9.0 && body.width() >= cell * 1.8 {
                            p.text(
                                body.center_bottom() - Vec2::new(0.0, cell * 0.12),
                                Align2::CENTER_BOTTOM,
                                format!("{:.0}%", u * 100.0),
                                FontId::proportional((cell * 0.4).clamp(7.0, 12.0)),
                                theme::alpha(theme::TEXT, 190),
                            );
                        }
                    }
                }
            }
            // output side marker
            if matches!(
                it.kind,
                Kind::Machine | Kind::Assembler | Kind::Crane | Kind::Refinery
            ) {
                let half = Vec2::new(body.width() * 0.5, body.height() * 0.5);
                let e = c + Vec2::new(d.x * half.x, d.y * half.y);
                let n = Vec2::new(-d.y, d.x);
                let s = (cell * 0.22).max(2.5);
                p.add(egui::Shape::convex_polygon(
                    vec![e + d * s * 0.9, e + n * s, e - n * s],
                    theme::BTC,
                    Stroke::NONE,
                ));
            }
        }
    }
}

fn legend(p: &egui::Painter, data: &GameData, full: Rect, present: &[(String, Kind)], heat: bool) {
    // one entry per building type on the deck (never anything that is not placed)
    let rank = |k: Kind| match k {
        Kind::Crane => 0,
        Kind::Machine | Kind::Assembler | Kind::Refinery => 1,
        Kind::Sorter | Kind::Splitter | Kind::Merger | Kind::Crossing | Kind::Bridge => 2,
        _ => 3,
    };
    let mut entries: Vec<&(String, Kind)> =
        present.iter().filter(|(_, k)| *k != Kind::Belt).collect();
    entries.sort_by_key(|(_, k)| rank(*k));
    let row = 19.0;
    let cols = 2;
    let h = 32.0 + row * entries.len().div_ceil(cols) as f32 + if heat { 30.0 } else { 0.0 };
    let w = 300.0;
    let r = Rect::from_min_size(
        Pos2::new(full.min.x + 14.0, full.max.y - h - 14.0),
        Vec2::new(w, h),
    );
    p.rect_filled(r, CornerRadius::same(6), theme::alpha(theme::PANEL, 235));
    p.rect_stroke(
        r,
        CornerRadius::same(6),
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );
    p.text(
        r.min + Vec2::new(12.0, 9.0),
        Align2::LEFT_TOP,
        "LEGEND",
        theme::bold(10.5),
        theme::MUTED,
    );
    for (k, (def, kind)) in entries.iter().enumerate() {
        let x = r.min.x + 12.0 + (k % cols) as f32 * 145.0;
        let y = r.min.y + 30.0 + (k / cols) as f32 * row;
        let sw = Rect::from_min_size(Pos2::new(x, y), Vec2::new(15.0, 15.0));
        let col = item_color(*kind);
        p.rect_filled(
            sw,
            CornerRadius::same(3),
            theme::lerp(Color32::from_rgb(30, 40, 54), col, 0.35),
        );
        p.rect_stroke(
            sw,
            CornerRadius::same(3),
            Stroke::new(1.0_f32, col),
            StrokeKind::Inside,
        );
        let g = match kind {
            Kind::Seller => "₿".to_string(),
            Kind::Crane => "C".to_string(),
            _ => crate::report::glyph(def, *kind, 0).to_string(),
        };
        p.text(
            sw.center(),
            Align2::CENTER_CENTER,
            g,
            theme::bold(10.0),
            theme::TEXT,
        );
        let name = data
            .building(def)
            .map(|b| b.name.clone())
            .unwrap_or_else(|| def.clone());
        p.text(
            Pos2::new(x + 21.0, y + 1.0),
            Align2::LEFT_TOP,
            name,
            FontId::proportional(11.5),
            theme::TEXT,
        );
    }
    if heat {
        let y = r.max.y - 24.0;
        let bar = Rect::from_min_size(Pos2::new(r.min.x + 12.0, y + 4.0), Vec2::new(120.0, 7.0));
        let n = 24;
        for i in 0..n {
            let a = i as f32 / n as f32;
            let seg = Rect::from_min_max(
                Pos2::new(bar.min.x + bar.width() * a, bar.min.y),
                Pos2::new(
                    bar.min.x + bar.width() * (a + 1.0 / n as f32) + 0.5,
                    bar.max.y,
                ),
            );
            p.rect_filled(seg, 0.0, theme::heat(a));
        }
        p.text(
            Pos2::new(bar.max.x + 10.0, y),
            Align2::LEFT_TOP,
            "idle → saturated (machine load)",
            FontId::proportional(11.0),
            theme::MUTED,
        );
    }
}

// ---------------------------------------------------------------------- panel helpers

fn thousands(v: f64) -> String {
    let neg = v < 0.0;
    let n = v.abs().round() as u64;
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if neg {
        format!("-{out}")
    } else {
        out
    }
}

fn kpis(ui: &mut egui::Ui, ev: &Eval, tw: f32, cost: Option<f64>, budget: Option<f64>) {
    egui::Grid::new(ui.next_auto_id())
        .num_columns(2)
        .spacing([8.0, 8.0])
        .show(ui, |ui| {
            theme::tile(
                ui,
                "Income",
                &format!("{} /min", thousands(ev.income * 60.0)),
                &format!("{:.2} coins per second", ev.income),
                theme::BTC,
                tw,
            );
            theme::tile(
                ui,
                "Scrap processed",
                &format!("{:.2} /s", ev.scrap),
                &format!(
                    "{:.2} cranes · {:.2} drones",
                    ev.crane_loads, ev.drone_loads
                ),
                theme::STEEL,
                tw,
            );
            ui.end_row();
            match cost {
                Some(c) => theme::tile(
                    ui,
                    "Build cost",
                    &thousands(c),
                    &budget
                        .map(|b| format!("of {} budget", thousands(b)))
                        .unwrap_or_else(|| "no budget limit".into()),
                    theme::AMBER,
                    tw,
                ),
                None => theme::tile(
                    ui,
                    "Simulated",
                    &format!("{:.0} s", ev.seconds),
                    "after warm-up, exact game rules",
                    theme::AMBER,
                    tw,
                ),
            }
            theme::tile(
                ui,
                "Crane wait",
                &format!("{:.1} %", ev.max_crane_blocked * 100.0),
                if ev.max_crane_blocked > 0.1 {
                    "the line backs up to the cranes"
                } else {
                    "max share a crane is blocked"
                },
                if ev.max_crane_blocked > 0.1 {
                    theme::BAD
                } else {
                    theme::OK
                },
                tw,
            );
            ui.end_row();
        });
}

/// What a combined plan reaches for each goal, next to the best any plan could.
fn tradeoff_ui(ui: &mut egui::Ui, sol: &Solution) {
    theme::section(ui, "Goals reached");
    let w = ui.available_width();
    for t in &sol.tradeoff {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t.goal.label()).size(12.5).strong());
            ui.label(
                RichText::new(t.priority.label())
                    .size(11.0)
                    .color(theme::FAINT),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(&t.value).size(12.5).color(theme::BTC));
            });
        });
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w - 48.0, 6.0), egui::Sense::hover());
            let p = ui.painter();
            p.rect_filled(r, 3.0, theme::INPUT);
            let mut f = r;
            f.set_width(r.width() * t.share.clamp(0.0, 1.0) as f32);
            p.rect_filled(f, 3.0, theme::BTC);
            ui.label(
                RichText::new(format!("{:.0} %", t.share * 100.0))
                    .size(11.0)
                    .color(theme::MUTED),
            );
        });
        ui.add_space(3.0);
    }
    ui.label(
        RichText::new("100 % = the best calculated value if only this goal counted.")
            .size(11.0)
            .color(theme::FAINT),
    );
}

/// How many refineries the planner suggests, and what every number it tried brings.
fn refinery_ui(ui: &mut egui::Ui, data: &GameData, a: &solver::RefineryAdvice) {
    let name = data
        .building("refinery")
        .map(|b| b.name.clone())
        .unwrap_or_default();
    theme::section(ui, "Suggested count");
    ui.label(
        RichText::new(format!("{} x {name}", a.count))
            .size(17.0)
            .strong()
            .color(theme::AMBER),
    );
    if let Some(l) = crate::solver::explain::refinery_advice(data, a).first() {
        // the first sentence repeats the number
        let why = l.split_once("; ").map_or(l.as_str(), |x| x.1);
        let mut c = why.chars();
        let why: String = c
            .next()
            .map(|f| f.to_uppercase().chain(c).collect())
            .unwrap_or_default();
        ui.label(RichText::new(why).size(12.5).color(theme::MUTED));
    }
    if a.steps.len() < 2 {
        return;
    }
    ui.add_space(4.0);
    egui::Grid::new("refinery_steps")
        .num_columns(4)
        .spacing([14.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            for h in ["Count", "Coins/min", "Cost", "Drums/h"] {
                ui.label(RichText::new(h).size(11.0).color(theme::FAINT));
            }
            ui.end_row();
            for s in &a.steps {
                let c = if s.count == a.count {
                    theme::BTC
                } else {
                    theme::TEXT
                };
                ui.label(RichText::new(s.count.to_string()).color(c));
                match s.income {
                    Some(i) => {
                        ui.label(RichText::new(thousands(i * 60.0)).color(c));
                        ui.label(thousands(s.cost));
                    }
                    None => {
                        ui.label(RichText::new("does not fit").color(theme::FAINT));
                        ui.label("");
                    }
                }
                ui.label(format!("{:.1}", s.drums_per_hour));
                ui.end_row();
            }
        });
}

/// Tiles for the goals beyond income (only those the plan uses).
fn goal_kpis(ui: &mut egui::Ui, data: &GameData, sol: &Solution, tw: f32) {
    let ex = &sol.plan.extras;
    let ev = &sol.eval;
    let mut tiles: Vec<(String, String, String, Color32)> = Vec::new();
    if ex.vaults > 0 {
        tiles.push((
            "Finds caught".into(),
            format!("{:.1} /h", ex.finds_caught_per_hour),
            format!(
                "{:.1} USB sticks/h · full in {}",
                ex.sticks_per_hour,
                ex.vault_full_hours
                    .map(|h| crate::solver::explain::fmt_secs(h * 3600.0))
                    .unwrap_or_else(|| "-".into())
            ),
            Color32::from_rgb(220, 190, 90),
        ));
    } else if ex.filtered_cranes > 0 && ex.finds_per_hour <= 0.0 {
        tiles.push((
            "Finds".into(),
            "set aside".into(),
            "filtered cranes put them next to the crane".into(),
            Color32::from_rgb(220, 190, 90),
        ));
    }
    if let Some(a) = &sol.plan.assembly {
        tiles.push((
            "Assembled".into(),
            format!(
                "{:.0} /h",
                if ev.assembled > 0.0 {
                    ev.assembled * 3600.0
                } else {
                    a.rate * 3600.0
                }
            ),
            format!(
                "{}x {} · {}",
                a.count,
                data.building("assembly")
                    .map(|b| b.name.as_str())
                    .unwrap_or(""),
                crate::solver::goals::product_name(data, a.product).unwrap_or_default()
            ),
            theme::STEEL,
        ));
    }
    if ex.forge_goods > 0 {
        tiles.push((
            "Forge stage".into(),
            ex.forge_eta_hours
                .map(|h| crate::solver::explain::fmt_secs(h * 3600.0))
                .unwrap_or_else(|| "partial".into()),
            match ev.income_filling {
                Some(f) => format!(
                    "{}/{} parts · {} /min meanwhile",
                    ex.forge_covered,
                    ex.forge_goods,
                    thousands(f * 60.0)
                ),
                None => format!("{}/{} parts supplied", ex.forge_covered, ex.forge_goods),
            },
            theme::RUST,
        ));
    }
    if ex.refineries > 0 {
        tiles.push((
            "Drums".into(),
            format!("{:.2} /h", ex.drums_per_hour),
            format!(
                "{}x {}",
                ex.refineries,
                data.building("refinery")
                    .map(|b| b.name.as_str())
                    .unwrap_or("")
            ),
            theme::AMBER,
        ));
    }
    if tiles.is_empty() {
        return;
    }
    ui.add_space(8.0);
    egui::Grid::new(ui.next_auto_id())
        .num_columns(2)
        .spacing([8.0, 8.0])
        .show(ui, |ui| {
            for (i, (l, v, sub, c)) in tiles.iter().enumerate() {
                theme::tile(ui, l, v, sub, *c, tw);
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
}

fn empty_state(ui: &mut egui::Ui, title: &str, text: &str) {
    theme::card(ui, |ui| {
        ui.add_space(10.0);
        ui.vertical_centered(|ui| {
            theme::logo(ui, 42.0);
            ui.add_space(6.0);
            ui.label(RichText::new(title).font(theme::bold(17.0)));
            ui.add_space(2.0);
            ui.label(RichText::new(text).color(theme::MUTED));
        });
        ui.add_space(10.0);
    });
}

/// Render "Prefix: rest" lines with a highlighted prefix.
fn explain_line(ui: &mut egui::Ui, l: &str) {
    let (head, rest) = match l.find(": ") {
        Some(i) if i <= 28 => (&l[..i], &l[i + 2..]),
        _ => ("", l),
    };
    let accent = if head.starts_with("Next bottleneck") {
        theme::BAD
    } else if head.starts_with("Best visible") {
        theme::OK
    } else {
        theme::BTC
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if !head.is_empty() {
            ui.label(RichText::new(head).font(theme::bold(13.0)).color(accent));
        }
        ui.label(RichText::new(rest).size(12.5).color(theme::TEXT));
    });
    ui.add_space(4.0);
}

fn building_table(ui: &mut egui::Ui, data: &GameData, bp: &Blueprint, ev: &Eval) {
    let mut kinds: Vec<(String, usize, f64, f64)> = Vec::new();
    for (it, s) in bp.items.iter().zip(&ev.items) {
        if matches!(it.kind, Kind::Belt | Kind::Splitter) {
            continue;
        }
        match kinds.iter_mut().find(|k| k.0 == it.def) {
            Some(k) => {
                k.1 += 1;
                k.2 += s.util;
                k.3 += s.blocked;
            }
            None => kinds.push((it.def.clone(), 1, s.util, s.blocked)),
        }
    }
    egui::Grid::new("buildings")
        .num_columns(4)
        .spacing([10.0, 5.0])
        .show(ui, |ui| {
            for h in ["Building", "#", "Busy", "Blocked"] {
                ui.label(RichText::new(h).size(11.0).color(theme::FAINT));
            }
            ui.end_row();
            for (def, n, u, b) in &kinds {
                let name = data.building(def).map(|d| d.name.as_str()).unwrap_or(def);
                ui.label(name);
                ui.label(RichText::new(n.to_string()).color(theme::MUTED));
                let busy = (*u / *n as f64) as f32;
                ui.horizontal(|ui| {
                    theme::meter(ui, busy, 60.0);
                    ui.label(RichText::new(format!("{:.0}%", busy * 100.0)).size(12.0));
                });
                let bl = *b / *n as f64;
                ui.label(
                    RichText::new(if bl > 0.005 {
                        format!("{:.0}%", bl * 100.0)
                    } else {
                        "–".into()
                    })
                    .color(if bl > 0.1 { theme::AMBER } else { theme::MUTED }),
                );
                ui.end_row();
            }
        });
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if self.busy.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let has_factory = {
            let prog = Progression::new(&self.data);
            prog.has_factory(&prog.stats(&self.st))
        };
        egui::TopBottomPanel::top("header")
            .exact_height(58.0)
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(16, 0)),
            )
            .show(ctx, |ui| self.header(ui, has_factory));
        egui::TopBottomPanel::bottom("status")
            .exact_height(26.0)
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG)
                    .inner_margin(Margin::symmetric(14, 0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(RichText::new("●").size(10.0).color(theme::OK));
                    ui.label(
                        RichText::new("Spoiler-safe: only owned and next-step upgrades are shown")
                            .size(11.5)
                            .color(theme::FAINT),
                    );
                    if !self.status.is_empty() && self.busy.is_none() {
                        ui.separator();
                        ui.label(RichText::new(&self.status).size(11.5).color(theme::MUTED));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                                .size(11.5)
                                .color(theme::FAINT),
                        );
                        ui.checkbox(&mut self.animate, RichText::new("animate belts").size(11.5));
                    });
                });
            });
        egui::SidePanel::left("left")
            .resizable(true)
            .default_width(340.0)
            .min_width(290.0)
            .max_width(460.0)
            .frame(
                egui::Frame::NONE
                    .fill(theme::PANEL)
                    .inner_margin(Margin::same(10)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.left(ui));
            });
        egui::SidePanel::right("right")
            .resizable(true)
            .default_width(430.0)
            .min_width(340.0)
            .max_width(600.0)
            .frame(
                egui::Frame::NONE
                    .fill(theme::PANEL)
                    .inner_margin(Margin::same(10)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.right(ui));
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(theme::BG))
            .show(ctx, |ui| {
                if self.view == View::Guide {
                    egui::Frame::NONE
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| self.guide(ui));
                        });
                } else {
                    self.canvas(ui);
                }
            });
    }
}

fn shopping_ui(ui: &mut egui::Ui, sh: &crate::solver::shop::Shopping, build: f64) {
    theme::section(ui, "Buy first");
    egui::Grid::new("shop")
        .num_columns(3)
        .spacing([12.0, 5.0])
        .striped(true)
        .show(ui, |ui| {
            for h in ["Upgrade", "Level", "Cost"] {
                ui.label(RichText::new(h).size(11.0).color(theme::FAINT));
            }
            ui.end_row();
            for p in &sh.purchases {
                ui.label(RichText::new(&p.name).color(theme::BTC));
                ui.label(p.level.to_string());
                ui.label(thousands(p.cost));
                ui.end_row();
            }
        });
    ui.add_space(4.0);
    ui.label(
        RichText::new(format!(
            "{} on upgrades, {} on buildings. Calculated {} {} instead of {} if all of it went into buildings.",
            thousands(sh.spent),
            thousands(build),
            fmt_measure(sh.after),
            sh.unit,
            fmt_measure(sh.before)
        ))
        .size(12.0)
        .color(theme::MUTED),
    );
}

fn fmt_measure(v: f64) -> String {
    if v.abs() >= 100.0 {
        thousands(v)
    } else {
        format!("{v:.2}")
    }
}

fn roadmap_ui(ui: &mut egui::Ui, steps: &[crate::solver::shop::RoadStep]) {
    theme::section(ui, "Roadmap");
    ui.label(
        RichText::new(
            "What to save for next. Each step adds the most income per coin; rebuild (or write) \
             the factory after each one. Calculated from your current income.",
        )
        .size(11.5)
        .color(theme::MUTED),
    );
    ui.add_space(4.0);
    egui::Grid::new("roadmap")
        .num_columns(4)
        .spacing([12.0, 5.0])
        .striped(true)
        .show(ui, |ui| {
            for h in ["Step", "Save", "After", "Coins/min"] {
                ui.label(RichText::new(h).size(11.0).color(theme::FAINT));
            }
            ui.end_row();
            let mut t = 0.0;
            for r in steps {
                t += r.wait_seconds;
                let what = match &r.purchase {
                    Some(p) if r.cost > p.cost + 0.5 => {
                        format!("{} {} + factory", p.name, p.level)
                    }
                    Some(p) => format!("{} {}", p.name, p.level),
                    None => format!("Factory to {}", thousands(r.factory_budget)),
                };
                ui.label(RichText::new(what).color(theme::TEXT));
                ui.label(thousands(r.cost));
                ui.label(crate::solver::explain::fmt_secs(t));
                ui.label(RichText::new(thousands(r.income * 60.0)).color(theme::OK));
                ui.end_row();
            }
        });
}
