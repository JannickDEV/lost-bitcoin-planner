//! Writes a planned factory into a save file: refunds and removes the old buildings, buys the
//! planned upgrades, pays for and places the new buildings (with their settings and the drones
//! of each crane), exactly as if the player had done it by hand.
//!
//! Only three top-level members of the JSON change (`coins`, `upgrades`, `buildings`), and
//! `dronesParked` when the plan needs parked drones. Every other byte of the file stays as the game
//! wrote it. The original file is copied next to it first, and the game must be closed: it
//! would otherwise overwrite the file at its next autosave.

use super::{read_save, BuildingSave, SaveData};
use crate::data::{round_price, GameData, Kind};
use crate::solver::layout::BpItem;
use crate::solver::Solution;
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Process name of the game.
pub const GAME_EXE: &str = "Lost Bitcoin.exe";
/// Suffix of the copies made before writing.
pub const BACKUP_TAG: &str = ".before-planner-";

/// What writing the plan changed.
#[derive(Debug, Clone, Serialize)]
pub struct WriteReport {
    pub path: PathBuf,
    pub backup: PathBuf,
    pub removed: usize,
    pub placed: usize,
    pub kept: usize,
    pub refund: f64,
    pub buildings_cost: f64,
    pub upgrades_cost: f64,
    pub upgrades: Vec<(String, i32, i32)>,
    pub coins_before: f64,
    pub coins_after: f64,
    pub drones_unparked: i32,
    /// Things to do by hand in the game (for example a printer setting to change later).
    pub notes: Vec<String>,
}

/// Whether the game is running (Windows `tasklist`; false when that cannot be asked).
pub fn game_running() -> bool {
    let out = std::process::Command::new("tasklist")
        .args([
            "/FI",
            &format!("IMAGENAME eq {GAME_EXE}"),
            "/NH",
            "/FO",
            "CSV",
        ])
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .to_ascii_lowercase()
            .contains(&GAME_EXE.to_ascii_lowercase()),
        Err(_) => false,
    }
}

// ------------------------------------------------------------------------- minimal JSON scanner
// JsonUtility writes compact JSON. These helpers find the byte spans of members and elements so
// that a member can be replaced without re-encoding anything else.

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn string_end(b: &[u8], mut i: usize) -> Result<usize> {
    // b[i] == '"'
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return Ok(i + 1),
            _ => i += 1,
        }
    }
    bail!("unterminated string in save")
}

/// End (exclusive) of the JSON value starting at `i`.
fn value_end(b: &[u8], i: usize) -> Result<usize> {
    let i = skip_ws(b, i);
    match b.get(i) {
        Some(b'"') => string_end(b, i),
        Some(b'{') | Some(b'[') => {
            let mut depth = 0i32;
            let mut j = i;
            while j < b.len() {
                match b[j] {
                    b'"' => {
                        j = string_end(b, j)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Ok(j + 1);
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            bail!("unbalanced brackets in save")
        }
        Some(_) => {
            let mut j = i;
            while j < b.len() && !matches!(b[j], b',' | b'}' | b']') && !b[j].is_ascii_whitespace()
            {
                j += 1;
            }
            Ok(j)
        }
        None => bail!("unexpected end of save"),
    }
}

/// Members of the object spanning `text[start..]`: (key, value start, value end).
fn members(text: &str, start: usize) -> Result<Vec<(String, usize, usize)>> {
    let b = text.as_bytes();
    let mut i = skip_ws(b, start);
    if b.get(i) != Some(&b'{') {
        bail!("expected an object");
    }
    i += 1;
    let mut out = Vec::new();
    loop {
        i = skip_ws(b, i);
        match b.get(i) {
            Some(b'}') => return Ok(out),
            Some(b'"') => {
                let e = string_end(b, i)?;
                let key: String = serde_json::from_str(&text[i..e])?;
                i = skip_ws(b, e);
                if b.get(i) != Some(&b':') {
                    bail!("expected ':' after {key}");
                }
                let vs = skip_ws(b, i + 1);
                let ve = value_end(b, vs)?;
                out.push((key, vs, ve));
                i = skip_ws(b, ve);
                if b.get(i) == Some(&b',') {
                    i += 1;
                }
            }
            _ => bail!("malformed object"),
        }
    }
}

/// Elements of the array spanning `text[start..end]`: (start, end).
fn elements(text: &str, start: usize) -> Result<Vec<(usize, usize)>> {
    let b = text.as_bytes();
    let mut i = skip_ws(b, start);
    if b.get(i) != Some(&b'[') {
        bail!("expected an array");
    }
    i += 1;
    let mut out = Vec::new();
    loop {
        i = skip_ws(b, i);
        if b.get(i) == Some(&b']') {
            return Ok(out);
        }
        let e = value_end(b, i)?;
        out.push((i, e));
        i = skip_ws(b, e);
        if b.get(i) == Some(&b',') {
            i += 1;
        }
    }
}

/// Replaces the spans (sorted, non-overlapping) in `text`.
fn splice(text: &str, mut edits: Vec<(usize, usize, String)>) -> String {
    edits.sort_by_key(|e| e.0);
    let mut out = String::with_capacity(text.len() + 4096);
    let mut at = 0;
    for (s, e, v) in edits {
        out.push_str(&text[at..s]);
        out.push_str(&v);
        at = e;
    }
    out.push_str(&text[at..]);
    out
}

// --------------------------------------------------------------------------------- new entries

#[derive(Serialize)]
struct LoadOut {
    has: bool,
    stage: i32,
    group: i32,
    variant: i32,
    scrap: &'static str,
    value: f64,
}

const EMPTY: LoadOut = LoadOut {
    has: false,
    stage: 0,
    group: 0,
    variant: 0,
    scrap: "",
    value: 0.0,
};

#[derive(Serialize)]
struct V3 {
    x: f32,
    y: f32,
    z: f32,
}

/// `BuildingSave` with every key in the game's order (31 keys).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildingOut {
    #[serde(rename = "type")]
    kind_id: String,
    id: i32,
    x: i32,
    z: i32,
    rot: i32,
    setting: i32,
    turn: i32,
    reach: i32,
    input: LoadOut,
    input2: LoadOut,
    output: LoadOut,
    input3: LoadOut,
    progress: f32,
    progress2: f32,
    from: i32,
    from2: i32,
    holding: bool,
    phase: f32,
    aside: bool,
    aside_at: V3,
    parts_hulk: i32,
    parts_left: i32,
    kept: Vec<LoadOut>,
    paid: f64,
    fuel: f32,
    lifts: Vec<LoadOut>,
    lift_kinds: String,
    drone_rate: f32,
    drone_loads: Vec<LoadOut>,
    span: Vec<LoadOut>,
    span_at: Vec<f32>,
}

fn new_entry(item: &BpItem, id: i32, paid: f64) -> BuildingOut {
    BuildingOut {
        kind_id: item.def.clone(),
        id,
        x: item.x,
        z: item.z,
        rot: item.rot & 3,
        setting: item.first_setting.unwrap_or(item.setting),
        turn: 0,
        reach: 0,
        input: EMPTY,
        input2: EMPTY,
        output: EMPTY,
        input3: EMPTY,
        progress: 0.0,
        progress2: 0.0,
        from: 0,
        from2: 0,
        holding: false,
        phase: 0.0,
        aside: false,
        aside_at: V3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        parts_hulk: 0,
        parts_left: 0,
        kept: vec![],
        paid,
        fuel: 0.0,
        lifts: vec![],
        lift_kinds: String::new(),
        drone_rate: 0.0,
        drone_loads: vec![],
        span: vec![],
        span_at: vec![],
    }
}

fn priced(data: &GameData, def: &str, price_percent: i32) -> f64 {
    let c = data.building(def).map(|b| b.cost).unwrap_or(0.0);
    if price_percent == 100 || c <= 0.0 {
        c
    } else {
        round_price(price_percent as f64 * c / 100.0)
    }
}

fn cents(v: f64) -> f64 {
    crate::data::cents(v)
}

/// Saved building that a fixed blueprint item stands for.
fn matches(b: &BuildingSave, i: &BpItem) -> bool {
    b.kind_id == i.def && b.x == i.x && b.z == i.z && (b.rot & 3) == (i.rot & 3)
}

/// Checks that the plan can be written to this save. Returns the parsed save.
pub fn check(data: &GameData, path: &Path, sol: &Solution) -> Result<SaveData> {
    if !sol.violations.is_empty() {
        bail!(
            "the layout breaks {} placement rule(s); it is not written",
            sol.violations.len()
        );
    }
    let s = read_save(path)?;
    for b in &s.buildings {
        let fixed = sol.blueprint.items.iter().any(|i| i.fixed && matches(b, i));
        if !fixed && b.kept.iter().any(|k| k.has) {
            bail!(
                "the {} at ({}, {}) still holds {} item(s). Empty it in the game and save, then try again",
                data.building(&b.kind_id)
                    .map(|d| d.name.as_str())
                    .unwrap_or("building"),
                b.x,
                b.z,
                b.kept.iter().filter(|k| k.has).count()
            );
        }
    }
    Ok(s)
}

/// Writes the plan into the save at `path` (see the module documentation).
pub fn apply(data: &GameData, path: &Path, sol: &Solution) -> Result<WriteReport> {
    if game_running() {
        bail!("Lost Bitcoin is running. Close the game first: it would overwrite the save when it next saves");
    }
    let s = check(data, path, sol)?;
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let bom = text.starts_with('\u{feff}');
    let body = text.trim_start_matches('\u{feff}');
    let top = members(body, 0)?;
    let span = |k: &str| top.iter().find(|m| m.0 == k).map(|m| (m.1, m.2));
    let (bs, be) = span("buildings").context("save has no buildings list")?;
    let (cs, ce) = span("coins").context("save has no coins")?;
    let (us, ue) = span("upgrades").context("save has no upgrades list")?;
    let raw_buildings = elements(body, bs)?;
    if raw_buildings.len() != s.buildings.len() {
        bail!("could not read the buildings list");
    }

    // old buildings: kept (fixed cranes) or refunded
    let mut keep_raw: Vec<Option<usize>> = vec![None; sol.blueprint.items.len()];
    let mut used = vec![false; s.buildings.len()];
    for (k, item) in sol.blueprint.items.iter().enumerate() {
        if !item.fixed {
            continue;
        }
        let j = s
            .buildings
            .iter()
            .enumerate()
            .position(|(j, b)| !used[j] && matches(b, item))
            .with_context(|| {
                format!(
                    "kept {} at ({}, {}) is not in the save",
                    item.def, item.x, item.z
                )
            })?;
        used[j] = true;
        keep_raw[k] = Some(j);
    }
    let refund: f64 = s
        .buildings
        .iter()
        .zip(&used)
        .filter(|(_, u)| !**u)
        .map(|(b, _)| {
            if b.paid > 0.0 {
                b.paid
            } else {
                data.building(&b.kind_id).map(|d| d.cost).unwrap_or(0.0)
            }
        })
        .sum();
    let removed = used.iter().filter(|u| !**u).count();

    // upgrades: the plan's levels where they are higher than the save's
    let prog = crate::progression::Progression::new(data);
    let mut st = super::player_state(data, &s);
    let mut upgrades_cost = 0.0;
    let mut changed: Vec<(String, i32, i32)> = Vec::new();
    let idx = data.upgrade_index();
    for (id, &to) in &sol.levels {
        let from = st.levels.get(id).copied().unwrap_or(0);
        if to <= from {
            continue;
        }
        let i = *idx.get(id).context("unknown upgrade in plan")?;
        for _ in from..to {
            upgrades_cost += prog
                .next_cost(&st, i)
                .context("upgrade already at maximum")?;
            let l = prog.level(&st, id);
            prog.set_level(&mut st, id, l + 1).map_err(|e| {
                anyhow::anyhow!("{} cannot be bought yet: {e}", data.upgrades[i].name)
            })?;
        }
        changed.push((data.upgrades[i].name.clone(), from, to));
    }

    // new buildings
    let pp = s.price_percent.clamp(100, 400);
    let mut next_id = s.buildings.iter().map(|b| b.id).max().unwrap_or(0).max(0) + 1;
    let mut parts = Vec::with_capacity(sol.blueprint.items.len());
    let mut buildings_cost = 0.0;
    let mut placed = 0;
    let mut notes = Vec::new();
    for (k, item) in sol.blueprint.items.iter().enumerate() {
        if let Some(j) = keep_raw[k] {
            let (es, ee) = raw_buildings[j];
            let entry = &body[es..ee];
            // the crane keeps its history; only its setting (filter, drones) follows the plan
            let m = members(entry, 0)?;
            let (ss, se) = m
                .iter()
                .find(|x| x.0 == "setting")
                .map(|x| (x.1, x.2))
                .context("crane without setting")?;
            parts.push(splice(entry, vec![(ss, se, item.setting.to_string())]));
            continue;
        }
        let paid = priced(data, &item.def, pp);
        buildings_cost += paid;
        parts.push(serde_json::to_string(&new_entry(item, next_id, paid))?);
        if let Some(first) = item.first_setting {
            if first != item.setting {
                notes.push(format!(
                    "{} at ({}, {}) starts on its tool forge job; switch it to the other job once the forge stage is full",
                    data.building(&item.def).map(|d| d.name.as_str()).unwrap_or("printer"),
                    item.x,
                    item.z
                ));
            }
        }
        next_id += 1;
        placed += 1;
    }

    let coins_before = s.coins;
    let coins_after = cents(s.coins + refund - buildings_cost - upgrades_cost);
    if coins_after < -1e-6 {
        bail!(
            "not enough coins: the plan needs {:.0} but the save has {:.0} plus {:.0} refund",
            buildings_cost + upgrades_cost,
            s.coins,
            refund
        );
    }

    // drones: the plan may use drones the player parked
    let wanted: i32 = sol
        .blueprint
        .items
        .iter()
        .filter(|i| i.kind == Kind::Crane)
        .map(|i| i.setting >> 8)
        .sum();
    let stats = prog.stats(&st);
    let owned = crate::data::round_to_int(stats[crate::sim::drones::STAT_ROBOT_COUNT]).max(0);
    let parked_now = s.drones_parked.clamp(0, owned);
    let parked = parked_now.min((owned - wanted).max(0));

    let mut edits = vec![
        (cs, ce, serde_json::to_string(&coins_after)?),
        (bs, be, format!("[{}]", parts.join(","))),
    ];
    if !changed.is_empty() {
        let mut list: Vec<(String, i32)> =
            s.upgrades.iter().map(|u| (u.id.clone(), u.level)).collect();
        for (id, &to) in &sol.levels {
            match list.iter_mut().find(|u| &u.0 == id) {
                Some(u) => u.1 = u.1.max(to),
                None => list.push((id.clone(), to)),
            }
        }
        // the game writes them in its upgrade order
        let order = data.upgrade_index();
        list.sort_by_key(|u| order.get(&u.0).copied().unwrap_or(usize::MAX));
        let json: Vec<String> = list
            .iter()
            .filter(|u| u.1 > 0)
            .map(|u| {
                format!(
                    "{{\"id\":{},\"level\":{}}}",
                    serde_json::to_string(&u.0).unwrap(),
                    u.1
                )
            })
            .collect();
        edits.push((us, ue, format!("[{}]", json.join(","))));
    }
    if parked != parked_now {
        if let Some((ps, pe)) = span("dronesParked") {
            edits.push((ps, pe, parked.to_string()));
        }
    }
    let mut out = splice(body, edits);
    if bom {
        out.insert(0, '\u{feff}');
    }

    // backup, then write through a temporary file
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut backup = path.as_os_str().to_owned();
    backup.push(format!("{BACKUP_TAG}{stamp}"));
    let backup = PathBuf::from(backup);
    std::fs::copy(path, &backup).with_context(|| format!("backing up to {}", backup.display()))?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".planner-tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, out.as_bytes()).context("writing the new save")?;

    // the new file must read back as the plan before it replaces the save
    let verify = (|| -> Result<()> {
        let w = read_save(&tmp)?;
        if w.buildings.len() != sol.blueprint.items.len() {
            bail!("building count differs after writing");
        }
        for (b, i) in w.buildings.iter().zip(&sol.blueprint.items) {
            if !matches(b, i) {
                bail!("building {} differs after writing", i.def);
            }
        }
        if (w.coins - coins_after).abs() > 0.01 {
            bail!("coins differ after writing");
        }
        Ok(())
    })();
    if let Err(e) = verify {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.context("the new save did not check out; nothing was changed"));
    }
    std::fs::rename(&tmp, path).context("replacing the save")?;

    Ok(WriteReport {
        path: path.to_path_buf(),
        backup,
        removed,
        placed,
        kept: keep_raw.iter().filter(|k| k.is_some()).count(),
        refund,
        buildings_cost,
        upgrades_cost,
        upgrades: changed,
        coins_before,
        coins_after,
        drones_unparked: parked_now - parked,
        notes,
    })
}

/// Backups this planner made of `path`, newest first.
pub fn backups(path: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return vec![];
    };
    let prefix = format!("{}{BACKUP_TAG}", name.to_string_lossy());
    let mut v: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    let t = n.strip_prefix(&prefix)?.parse::<u64>().ok()?;
                    Some((t, e.path()))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|e| std::cmp::Reverse(e.0));
    v.into_iter().map(|e| e.1).collect()
}

/// Puts the newest backup back in place of `path` (the current file is backed up too).
pub fn restore_latest(path: &Path) -> Result<PathBuf> {
    if game_running() {
        bail!("Lost Bitcoin is running. Close the game first");
    }
    let b = backups(path)
        .into_iter()
        .next()
        .context("no backup made by the planner was found")?;
    read_save(&b).context("the backup is not a valid save")?;
    let mut undo = path.as_os_str().to_owned();
    undo.push(".undone");
    std::fs::copy(path, PathBuf::from(undo)).ok();
    std::fs::copy(&b, path).context("restoring the backup")?;
    std::fs::remove_file(&b).ok();
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanner_finds_members() {
        let t = r#"{"a":1,"b":[{"x":"]"},{"y":[1,2]}],"c":"q\"}","d":{"e":2.5}}"#;
        let m = members(t, 0).unwrap();
        let keys: Vec<&str> = m.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(keys, ["a", "b", "c", "d"]);
        let b = m.iter().find(|x| x.0 == "b").unwrap();
        assert_eq!(elements(t, b.1).unwrap().len(), 2);
        let out = splice(t, vec![(m[0].1, m[0].2, "7".into())]);
        assert!(out.starts_with(r#"{"a":7,"b""#));
    }
}
