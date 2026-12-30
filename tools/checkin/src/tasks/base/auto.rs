use super::{array, number, rows, table, text};
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

mod conditions;
mod evaluation;
mod morale;
mod production;
mod timeline;

use evaluation::Global;

const DEFAULT_FACILITIES: [&str; 5] = ["CONTROL", "POWER", "MANUFACTURE", "TRADING", "DORMITORY"];
const OPTIONAL_FACILITIES: [&str; 3] = ["MEETING", "HIRE", "TRAINING"];

fn amount(value: &Value) -> f64 {
    value.as_f64().unwrap_or_default()
}

struct Operator {
    id: String,
    morale: Option<f64>,
    meta: &'static Value,
    buffs: Vec<(&'static str, &'static Value)>,
}

impl Operator {
    fn load(skills: &'static Value, id: &str, character: &Value, ap: Option<f64>) -> Self {
        let spec = &skills["operators"][id];
        let maximum = spec["maxManpower"]
            .as_f64()
            .filter(|&n| n > 0.0)
            .unwrap_or(8_640_000.0);
        let morale = ap.map(|n| ((n * 2400.0 / maximum).round() / 100.0).clamp(0.0, 24.0));
        let phase = number(&character["evolvePhase"]);
        let level = number(&character["level"]).max(1);
        let mut buffs = Vec::new();
        for slot in array(&spec["slots"]) {
            let Some(active) = array(slot)
                .iter()
                .filter(|v| number(&v["phase"]) <= phase && number(&v["level"]) <= level)
                .max_by_key(|v| (number(&v["phase"]), number(&v["level"])))
            else {
                continue;
            };
            let key = text(&active["buffId"]);
            if let Some(buff) = skills["buffs"].get(key) {
                if !buffs.iter().any(|&(id, _)| id == key) {
                    buffs.push((key, buff));
                }
            }
        }
        Self {
            id: id.to_owned(),
            morale,
            meta: &spec["meta"],
            buffs,
        }
    }

    fn mood(&self) -> f64 {
        self.morale.unwrap_or(24.0)
    }

    fn name(&self) -> &str {
        self.meta["name"].as_str().unwrap_or(&self.id)
    }

    fn effects(&self) -> impl Iterator<Item = &'static Value> + '_ {
        self.buffs.iter().flat_map(|&(_, b)| array(&b["effects"]))
    }
}

struct Room {
    slot: String,
    kind: &'static str,
    managed: bool,
    level: usize,
    phase: &'static Value,
    comfort: Option<f64>,
    current: Vec<usize>,
    training: Option<bool>,
    locked: Vec<usize>,
    trainer: Option<usize>,
    product: String,
    formula: String,
}

impl Room {
    fn capacity(&self) -> usize {
        number(&self.phase["maxStationedNum"]).max(0) as usize
    }

    fn work(&self) -> bool {
        self.managed && self.kind != "DORMITORY"
    }
}

struct Plan {
    skills: &'static Value,
    roster: Vec<Operator>,
    rooms: Vec<Room>,
    assignments: Vec<Vec<usize>>,
    threshold: f64,
    global: Global,
    resources: HashMap<&'static str, f64>,
    facility_bonus: HashMap<&'static str, f64>,
}

impl Plan {
    fn load(data: &Value, config: &Value, notes: &mut Vec<String>) -> Result<Self> {
        let skills = table("base-skills")?;
        let building = &data["building"];
        let morale: HashMap<_, _> = rows(&building["chars"])
            .filter_map(|(_, c)| Some((c["charId"].as_str()?, c["ap"].as_f64()?)))
            .collect();
        let mut roster = Vec::new();
        let mut by_id = HashMap::new();
        let mut instances = HashMap::new();
        let mut missing = 0;
        for (key, character) in rows(&data["troop"]["chars"]) {
            let Some(id) = character["charId"].as_str() else {
                continue;
            };
            let index = *by_id.entry(id).or_insert_with(|| {
                if skills["operators"].get(id).is_none() {
                    missing += 1;
                }
                roster.push(Operator::load(
                    skills,
                    id,
                    character,
                    morale.get(id).copied(),
                ));
                roster.len() - 1
            });
            if let Some(inst) = character["instId"].as_i64().or_else(|| key.parse().ok()) {
                instances.insert(inst, index);
            }
        }
        ensure!(!roster.is_empty(), "玩家数据中没有干员");
        if missing > 0 {
            notes.push(format!("{missing} 名干员缺少基建技能数据，按无技能处理"));
        }
        let include = array(&config["include"]);
        let selectable =
            |kind: &str| DEFAULT_FACILITIES.contains(&kind) || OPTIONAL_FACILITIES.contains(&kind);
        if config.get("include").is_some_and(|v| !v.is_array()) {
            notes.push("include 须为设施列表，按默认范围换班".into());
        } else if include.iter().any(|v| !selectable(text(v))) {
            notes.push("自动换班已忽略 include 中不支持的设施".into());
        }
        let mut rooms = Vec::new();
        // 加工站和回收站参与全基建技能计数，进驻人员不进入自动换班候选池。
        for kind in DEFAULT_FACILITIES
            .into_iter()
            .chain(OPTIONAL_FACILITIES)
            .chain(["WORKSHOP", "RECYCLE"])
        {
            let managed = if include.is_empty() {
                DEFAULT_FACILITIES.contains(&kind)
            } else {
                selectable(kind) && include.iter().any(|v| v == kind)
            };
            for (slot, detail) in rows(&building["rooms"][kind]) {
                let info = &building["roomSlots"][slot];
                let level = number(&info["level"]).max(1) as usize;
                let phase = &skills["rooms"][kind]["phases"][level - 1];
                let operator = |v: &Value| instances.get(&v.as_i64()?).copied();
                let mut current: Vec<_> = array(&info["charInstIds"])
                    .iter()
                    .filter_map(operator)
                    .collect();
                let mut training = None;
                let mut trainer = None;
                let mut locked = Vec::new();
                if kind == "TRAINING"
                    && (detail.get("trainee").is_some() || detail.get("trainer").is_some())
                {
                    training = Some(detail["trainee"]["state"] == 1);
                    trainer = operator(&detail["trainer"]["charInstId"]);
                    if training == Some(true) {
                        for id in [operator(&detail["trainee"]["charInstId"]), trainer]
                            .into_iter()
                            .flatten()
                        {
                            locked.push(id);
                            if !current.contains(&id) {
                                current.push(id);
                            }
                        }
                    }
                }
                let formula = text(&detail["formulaId"]).to_owned();
                let product = match kind {
                    "MANUFACTURE" => {
                        text(&skills["formulas"]["manufacture"][&formula]["formulaType"])
                    }
                    "TRADING" => text(&detail["strategy"]),
                    _ => "",
                }
                .to_owned();
                rooms.push(Room {
                    slot: slot.to_owned(),
                    kind,
                    managed,
                    level,
                    phase,
                    comfort: detail["comfort"].as_f64().filter(|&value| value >= 0.0),
                    current,
                    training,
                    locked,
                    trainer,
                    product,
                    formula,
                });
            }
        }
        let assignments = rooms
            .iter()
            .map(|room| {
                if room.managed {
                    Vec::new()
                } else {
                    room.current.clone()
                }
            })
            .collect();
        let threshold = match config.get("thresholdMorale") {
            None => 4.8,
            Some(value) => value
                .as_f64()
                .filter(|n| (0.0..=24.0).contains(n))
                .unwrap_or_else(|| {
                    notes.push("thresholdMorale 须在 0..24，按默认 4.8 换班".into());
                    4.8
                }),
        };
        if !rooms.iter().any(|r| r.managed) {
            notes.push("没有纳入自动换班的房间，请检查 include 配置".into());
        }
        Ok(Self {
            skills,
            roster,
            rooms,
            assignments,
            threshold,
            global: Global::default(),
            resources: HashMap::new(),
            facility_bonus: HashMap::new(),
        })
    }

    fn fill(&mut self, notes: &mut Vec<String>) {
        // 所有工作间的在岗人员先保留给原房间。未托管设施的干员也不能被挪走。
        let reserved: HashSet<_> = self
            .rooms
            .iter()
            .filter(|r| r.work() || !r.managed)
            .flat_map(|r| r.current.iter().copied())
            .collect();
        let mut used: HashSet<_> = self.assignments.iter().flatten().copied().collect();
        let mut candidates: Vec<_> = (0..self.roster.len())
            .filter(|i| !reserved.contains(i) && self.roster[*i].mood() >= self.threshold)
            .collect();
        candidates.sort_by_key(|i| &self.roster[*i].id);
        for (index, room) in self.rooms.iter().enumerate() {
            if !room.work() {
                if room.kind == "CONTROL" {
                    self.global = self.control(room, &room.current, false);
                }
                continue;
            }
            let capacity = room.capacity();
            if capacity == 0 {
                notes.push(format!("{} 等级 {} 没有可用工位", room.slot, room.level));
                continue;
            }
            let mut staff = Vec::new();
            for &id in room.locked.iter().chain(&room.current) {
                if staff.len() >= capacity {
                    break;
                }
                if (room.locked.contains(&id) || self.roster[id].mood() >= self.threshold)
                    && used.insert(id)
                {
                    staff.push(id);
                }
            }
            while staff.len() < capacity {
                let mut best = None;
                let mut best_score = f64::NEG_INFINITY;
                for &candidate in &candidates {
                    if used.contains(&candidate) {
                        continue;
                    }
                    staff.push(candidate);
                    let score = if room.kind == "CONTROL" {
                        self.control(room, &staff, false).score()
                    } else {
                        let evaluation = self.evaluate(room, &staff, false);
                        evaluation.multiplier + evaluation.order_limit * 0.0001
                    };
                    staff.pop();
                    if score > best_score {
                        best = Some(candidate);
                        best_score = score;
                    }
                }
                let Some(id) = best else { break };
                staff.push(id);
                used.insert(id);
            }
            if room.kind == "CONTROL" {
                self.global = self.control(room, &staff, false);
            }
            if staff.len() < capacity {
                notes.push(format!(
                    "{} 缺 {} 名心情达标的干员",
                    room.slot,
                    capacity - staff.len()
                ));
            }
            self.assignments[index] = staff;
        }
        let mut rest: Vec<_> = self
            .rooms
            .iter()
            .filter(|r| r.managed)
            .flat_map(|r| r.current.iter().copied())
            .filter(|i| self.roster[*i].morale.is_some() && used.insert(*i))
            .collect();
        rest.sort_by(|&a, &b| {
            self.roster[a]
                .mood()
                .total_cmp(&self.roster[b].mood())
                .then_with(|| self.roster[a].id.cmp(&self.roster[b].id))
        });
        let mut rest = rest.into_iter();
        for (room, staff) in self.rooms.iter().zip(&mut self.assignments) {
            if room.managed && room.kind == "DORMITORY" {
                staff.extend(rest.by_ref().take(room.capacity()));
            }
        }
        if rest.len() > 0 {
            notes.push(format!("宿舍床位不足，{} 名干员未能入住", rest.len()));
        }
    }

    fn refresh(&mut self) {
        self.aggregate();
        if let Some((room, staff)) = self
            .rooms
            .iter()
            .zip(&self.assignments)
            .find(|(r, _)| r.kind == "CONTROL")
        {
            self.global = self.control(room, staff, true);
        }
    }

    fn score(&self, room: &Room, staff: &[usize]) -> f64 {
        if room.kind == "CONTROL" {
            return self.control(room, staff, true).score();
        }
        let evaluation = self.evaluate(room, staff, true);
        let output = self.output(room, &evaluation);
        let value = output.value() * output.rate;
        if value == 0.0 {
            evaluation.efficiency
        } else {
            value
        }
    }

    fn improve(&mut self) {
        self.refresh();
        let mut occupied: HashSet<_> = self.assignments.iter().flatten().copied().collect();
        for (index, room) in self.rooms.iter().enumerate() {
            if !room.work() || room.kind == "CONTROL" {
                continue;
            }
            let mut staff = self.assignments[index].clone();
            if staff.iter().all(|id| room.current.contains(id)) {
                continue;
            }
            // 只复核新补的空位。每间房用第一轮汇总后的条件技能选出六名候选，严格增益才换人。
            let mut candidates: Vec<_> = (0..self.roster.len())
                .filter(|i| !occupied.contains(i) && self.roster[*i].mood() >= self.threshold)
                .map(|i| (i, self.evaluate(room, &[i], true).efficiency))
                .collect();
            candidates.sort_by(|&(a, x), &(b, y)| {
                y.total_cmp(&x)
                    .then_with(|| self.roster[a].id.cmp(&self.roster[b].id))
            });
            candidates.truncate(6);
            for position in 0..staff.len() {
                let original = staff[position];
                if room.current.contains(&original) {
                    continue;
                }
                let mut best = original;
                let mut best_score = self.score(room, &staff);
                for &(candidate, _) in &candidates {
                    if occupied.contains(&candidate) {
                        continue;
                    }
                    staff[position] = candidate;
                    let value = self.score(room, &staff);
                    if value > best_score + 1e-9 {
                        best = candidate;
                        best_score = value;
                    }
                }
                staff[position] = best;
                occupied.remove(&original);
                occupied.insert(best);
            }
            self.assignments[index] = staff;
        }
    }
}

pub(super) fn rotate(
    data: &Value,
    schedule: &Value,
    now: i64,
    notes: &mut Vec<String>,
) -> Result<Value> {
    let config = &schedule["auto"];
    let mut plan = Plan::load(data, config, notes)?;
    plan.products(config, notes);
    plan.fill(notes);
    plan.improve();
    let mut result = json!({"name": "今日换班", "rooms": {}});
    for (room, staff) in plan.rooms.iter().zip(&plan.assignments) {
        if !room.managed {
            continue;
        }
        let ids: Vec<_> = staff.iter().map(|&i| &plan.roster[i].id).collect();
        result["rooms"][&room.slot] = json!(ids);
        match room.kind {
            "MANUFACTURE" if !room.formula.is_empty() => {
                result["manufactureProducts"][&room.slot] = json!(room.formula)
            }
            "TRADING" => result["tradingOrders"][&room.slot] = json!(room.product),
            _ => {}
        }
    }
    let max_drones = amount(&data["building"]["status"]["labor"]["maxValue"]);
    let mode = match config.get("drones").and_then(Value::as_str) {
        Some(mode @ ("auto" | "manufacture" | "trading" | "off")) => mode,
        Some(_) => {
            notes.push("未知无人机模式，按 auto 选择目标".into());
            "auto"
        }
        None => "auto",
    };
    if let Some(room) = plan.forecast(mode, max_drones, notes) {
        let key = if room.kind == "TRADING" {
            "trading"
        } else {
            "manufacture"
        };
        result["drones"][key] = json!([room.slot]);
    }
    plan.timeline(schedule, now, notes);
    Ok(result)
}
