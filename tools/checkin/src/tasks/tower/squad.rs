use super::*;
use std::cmp::Reverse;

pub(super) const ROLES: [&str; 8] = [
    "PIONEER", "WARRIOR", "TANK", "SNIPER", "CASTER", "SUPPORT", "MEDIC", "SPECIAL",
];
const SKIP: &str = "无需增调干员";

pub(super) fn role(raw: &str) -> &'static str {
    match raw.trim().to_ascii_uppercase().as_str() {
        "先锋" | "PIONEER" | "VANGUARD" => "PIONEER",
        "近卫" | "WARRIOR" | "GUARD" => "WARRIOR",
        "重装" | "TANK" | "DEFENDER" => "TANK",
        "狙击" | "SNIPER" => "SNIPER",
        "术师" | "术士" | "CASTER" => "CASTER",
        "辅助" | "SUPPORT" | "SUPPORTER" => "SUPPORT",
        "医疗" | "医师" | "MEDIC" => "MEDIC",
        "特种" | "SPECIAL" | "SPECIALIST" => "SPECIAL",
        _ => "",
    }
}

struct Candidate {
    inst: i64,
    id: String,
    group: String,
    name: String,
    profession: &'static str,
    rarity: i64,
}

impl Candidate {
    fn new(tower: &Tower, inst: i64, id: &str, group: &str) -> Option<Self> {
        if id.is_empty() {
            return None;
        }
        let row = &tower.chars[id];
        let name = row["name"].as_str().unwrap_or(id);
        let profession = role(text(&row["profession"]));
        let blacklisted = strings(&tower.plan["blacklist"])
            .chain(strings(&tower.config["blacklist"]))
            .any(|skip| {
                name.eq_ignore_ascii_case(skip)
                    || id.eq_ignore_ascii_case(skip)
                    || (!profession.is_empty() && role(skip) == profession)
            });
        if blacklisted {
            return None;
        }
        let rarity = text(&row["rarity"])
            .strip_prefix("TIER_")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        Some(Self {
            inst,
            id: id.into(),
            name: name.into(),
            profession,
            rarity,
            group: group.into(),
        })
    }

    fn rank(&self) -> (Reverse<i64>, &str, i64) {
        (Reverse(self.rarity), &self.id, self.inst)
    }

    fn named(&self, wanted: &str) -> bool {
        self.name.eq_ignore_ascii_case(wanted) || self.id.eq_ignore_ascii_case(wanted)
    }
}

fn drops(tower: &Tower) -> impl Iterator<Item = &str> {
    strings(if list(&tower.config["drops"]).is_empty() {
        &tower.plan["drops"]
    } else {
        &tower.config["drops"]
    })
}

fn pick<'a>(pool: &'a [Candidate], wanted: &str, used: &BTreeSet<String>) -> Option<&'a Candidate> {
    let class = role(wanted);
    pool.iter()
        .filter(|op| !used.contains(&op.id))
        .filter_map(|op| {
            let priority = if op.name.eq_ignore_ascii_case(wanted) {
                0
            } else if !class.is_empty() && class == op.profession {
                1
            } else if op.id.eq_ignore_ascii_case(wanted) {
                2
            } else {
                return None;
            };
            Some((priority, op))
        })
        .min_by_key(|(priority, _)| *priority)
        .map(|(_, op)| op)
}

fn slot(data: &Value, candidate: &Candidate, requested: usize) -> Value {
    let op = &data["troop"]["chars"][candidate.inst.to_string()];
    let profile = &op["tmpl"][text(&op["currentTmpl"])];
    let selected = if profile.is_object() { profile } else { op };
    let skill = &selected["skills"][requested];
    let index = if skill.is_null() || skill["unlock"] == 0 || skill["unlock"] == false {
        0
    } else {
        requested
    };
    let mut result = json!({"charInstId": candidate.inst, "skillIndex": index, "currentEquip": selected["currentEquip"]});
    if profile.is_object() {
        result["currentTmpl"] = op["currentTmpl"].clone();
        result["tmpl"] = json!({});
        for (id, entry) in entries(&op["tmpl"]) {
            let skill = if id == text(&op["currentTmpl"]) {
                index as i64
            } else {
                number(&entry["defaultSkillIndex"])
            };
            result["tmpl"][id] =
                json!({"skillIndex": skill, "currentEquip": entry["currentEquip"]});
        }
    }
    result
}

pub(super) fn slots(ctx: &mut Context, tower: &Tower) -> Vec<Value> {
    let mut pool: Vec<_> = entries(&ctx.data["troop"]["chars"])
        .filter_map(|(key, row)| {
            let inst = key.parse::<i64>().ok().filter(|n| *n > 0)?;
            Candidate::new(tower, inst, text(&row["charId"]), "")
        })
        .collect();
    pool.sort_by(|a, b| a.rank().cmp(&b.rank()));
    let cap = bounded(&tower.data["detailConst"]["initCharCount"], 20, 1, 20);
    let requested = bounded(&tower.config["squadSize"], 12, 1, cap as i64);
    let tools = entries(&tower.plan["tool_men"])
        .map(|(_, n)| bounded(n, 0, 0, 999))
        .sum::<usize>();
    let target = requested.max(tools).min(cap);
    if target != requested {
        ctx.detail(format!(
            "根据作业 tool_men 将编队从 {requested} 调整为 {target} 人"
        ));
    }
    let mut used = BTreeSet::new();
    let mut slots = Vec::new();
    for entry in list(&tower.plan["opers"]) {
        let name = text(&entry["name"]);
        let Some(op) = pool.iter().find(|op| op.named(name)) else {
            ctx.detail(format!("作业干员 {name} 未拥有或已列入黑名单"));
            continue;
        };
        if used.insert(op.id.clone()) {
            slots.push(slot(&ctx.data, op, bounded(&entry["skill"], 0, 0, 3)));
        }
    }
    for group in list(&tower.plan["groups"]) {
        let selected = list(&group["opers"]).iter().take(100).find_map(|entry| {
            pool.iter()
                .find(|op| op.named(text(&entry["name"])) && !used.contains(&op.id))
                .map(|op| (op, bounded(&entry["skill"], 0, 0, 3)))
        });
        if let Some((op, index)) = selected {
            used.insert(op.id.clone());
            slots.push(slot(&ctx.data, op, index));
        } else {
            ctx.detail(format!("作业编组 {} 没有可用干员", text(&group["name"])))
        }
    }
    if slots.len() > target {
        ctx.detail(format!("指定编队超出上限，保留前 {target} 名"));
        slots.truncate(target);
    }
    for wanted in drops(tower) {
        if slots.len() == target {
            break;
        }
        if wanted == SKIP {
            continue;
        }
        if let Some(op) = pick(&pool, wanted, &used) {
            used.insert(op.id.clone());
            slots.push(slot(&ctx.data, op, 0));
        }
    }
    for op in &pool {
        if slots.len() == target {
            break;
        }
        if used.insert(op.id.clone()) {
            slots.push(slot(&ctx.data, op, 0))
        }
    }
    if slots.len() < target {
        ctx.detail(format!(
            "可用干员不足，实际编队 {}/{target} 人",
            slots.len()
        ));
    }
    slots
}

pub(super) fn recruit(tower: &Tower, halftime: &Value) -> Result<(Value, String)> {
    let mut pool = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in list(&halftime["candidate"]) {
        for card in std::iter::once(entry).chain(list(&entry["cards"])) {
            let id = text(&card["charId"]);
            if !seen.insert(id) {
                continue;
            }
            if let Some(op) = Candidate::new(tower, 0, id, text(&entry["groupId"])) {
                pool.push(op)
            }
        }
    }
    pool.sort_by(|a, b| a.rank().cmp(&b.rank()));
    let mut selected = pool.first();
    for wanted in drops(tower) {
        if wanted == SKIP {
            selected = None;
            break;
        }
        if let Some(op) = pick(&pool, wanted, &BTreeSet::new()) {
            selected = Some(op);
            break;
        }
    }
    if let Some(op) = selected {
        let mut body = json!({"charId": op.id, "giveUp": 0});
        if !op.group.is_empty() {
            body["groupId"] = json!(op.group)
        }
        Ok((body, format!("中场增调{}", op.name)))
    } else {
        ensure!(
            halftime["canGiveUp"] != false && halftime["canGiveUp"] != 0,
            "作业不增调或候选均不可用，且当前轮不允许放弃"
        );
        Ok((json!({"charId": "", "giveUp": 1}), "中场放弃增调".into()))
    }
}

fn member(tower: &Tower, row: &Value, inst: i64, index: i64) -> Option<Value> {
    let template = text(&row["currentTmpl"]);
    let profile = &row["tmpl"][template];
    let (id, selected) = if profile.is_object() {
        (template, profile)
    } else {
        (text(&row["charId"]), row)
    };
    let meta = &tower.chars[id];
    if !meta.is_object() || number(&row["level"]) < 1 {
        return None;
    }
    let index = index.max(0) as usize;
    let skill = &selected["skills"][index];
    let mastery = number(&skill["specializeLevel"]);
    let skill_level = if mastery > 0 {
        7 + mastery
    } else {
        number(&row["mainSkillLvl"]).max(1)
    };
    let equip = text(&selected["currentEquip"]);
    let mut value = row.clone();
    value["instId"] = json!(inst);
    value["charInstId"] = json!(inst);
    value["charId"] = json!(id);
    value["name"] = meta["name"].clone();
    value["profession"] = meta["profession"].clone();
    value["groupId"] = meta["groupId"].clone();
    value["phase"] = row["evolvePhase"].clone();
    value["skills"] = selected["skills"].clone();
    value["skillIndex"] = json!(index);
    value["skillId"] = skill
        .get("skillId")
        .or_else(|| skill.as_str().map(|_| skill))
        .unwrap_or(&meta["skills"][index]["skillId"])
        .clone();
    value["skillLevel"] = json!(skill_level);
    value["currentEquip"] = selected["currentEquip"].clone();
    value["uniequipId"] = selected["currentEquip"].clone();
    value["uniequipLevel"] = json!(number(&selected["equip"][equip]["level"]).max(1));
    Some(value)
}

pub(super) fn members(data: &Value, tower: &Tower, slots: &[Value], use_cards: bool) -> Value {
    let current = &data["tower"]["current"];
    let mut members = Vec::new();
    if use_cards {
        for (key, card) in entries(&current["cards"]) {
            let inst = [text(&card["relation"]), text(&card["instId"]), key]
                .into_iter()
                .filter_map(|s| s.parse::<i64>().ok())
                .find(|n| *n > 0)
                .unwrap_or_else(|| number(&card["instId"]));
            if inst <= 0 {
                continue;
            }
            if let Some(value) = member(tower, card, inst, number(&card["defaultSkillIndex"])) {
                members.push(value);
            }
        }
    }
    if members.is_empty() {
        for slot in slots {
            let inst = number(&slot["charInstId"]);
            let row = &data["troop"]["chars"][inst.to_string()];
            if let Some(value) = member(tower, row, inst, number(&slot["skillIndex"])) {
                members.push(value)
            }
        }
    }
    Value::Array(members)
}
