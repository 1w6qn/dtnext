use super::{array, first_number, first_str, int, n, rows, s, scale, table, Attributes, Cell};
use anyhow::{ensure, Context as _, Result};
use serde_json::Value;
use std::collections::HashSet;

mod talents;
mod token;
pub(super) use talents::{Effect, Talents};
pub(super) use token::{append_token, prepare_summons, Summon, Token, TokenTrigger};

pub(super) struct Range {
    direction: i32,
    cells: Vec<Cell>,
}

impl Range {
    fn load(id: &str) -> Result<Option<Self>> {
        let range = &table("ranges")?[id];
        let cells: Vec<_> = array(&range["cells"])
            .iter()
            .map(|p| Cell(int(&p[0]) as i32, int(&p[1]) as i32))
            .collect();
        Ok((!cells.is_empty()).then_some(Self {
            direction: int(&range["d"]) as i32,
            cells,
        }))
    }

    pub fn covers(&self, from: Cell, direction: i32, target: Cell) -> bool {
        let offset = Cell(target.0 - from.0, target.1 - from.1);
        self.cells
            .contains(&offset.rotate(self.direction - direction))
    }
}

pub(super) struct Skill {
    pub id: String,
    pub kind: &'static str,
    pub sp_type: &'static str,
    pub sp_cost: f64,
    pub sp_init: f64,
    pub sp_inc: f64,
    pub duration: f64,
    pub range: Option<Range>,
    pub board: &'static Value,
    pub index: usize,
    pub rank: usize,
    pub raw: &'static Value,
    pub description: &'static str,
    pub token: String,
    pub usage: Option<i64>,
    pub times: i64,
}

pub(super) struct Member {
    pub id: String,
    pub inst: i64,
    pub level: i64,
    pub phase: i64,
    pub equip: Option<String>,
    pub role: &'static str,
    pub class: &'static str,
    pub position: &'static str,
    pub stats: Attributes,
    pub block: i64,
    pub cost: f64,
    pub respawn: f64,
    pub sp_recovery: f64,
    pub hp_recovery: f64,
    pub damage: f64,
    pub healing: f64,
    pub reduction: f64,
    pub range: Option<Range>,
    pub skill: Skill,
    pub talents: Talents,
    pub token: Option<Token>,
    pub summon: Option<Summon>,
}

impl Member {
    pub fn melee(&self) -> bool {
        self.position == "MELEE"
            || (self.position == "ALL"
                && matches!(self.role, "PIONEER" | "WARRIOR" | "TANK" | "SPECIAL"))
    }

    pub fn covers(&self, from: Cell, direction: i32, target: Cell, skill: bool) -> bool {
        let range = if skill {
            self.skill.range.as_ref().or(self.range.as_ref())
        } else {
            self.range.as_ref()
        };
        range.map_or_else(
            || !self.melee() && from.distance(target) <= 3,
            |r| r.covers(from, direction, target),
        )
    }

    fn modify(&mut self, buff: &Value) {
        if !buff.is_object() {
            return;
        }
        self.stats.modify(buff);
        self.cost = ((self.cost + n(&buff["costAdd"])) * scale(&buff["costScale"]))
            .max(0.0)
            .round();
        self.block = ((self.block as f64 + n(&buff["blockAdd"])) * scale(&buff["blockScale"]))
            .round()
            .max(0.0) as i64;
        self.respawn *= scale(&buff["respawnScale"]);
        self.sp_recovery += n(&buff["spRecoveryAdd"]);
        self.skill.sp_cost *= scale(&buff["spCostScale"]);
        self.skill.sp_init += n(&buff["initialSpAdd"]) + n(&buff["initialSpBonus"]);
        self.damage *= scale(&buff["damageScale"]);
        self.healing *= scale(&buff["healingScale"]);
        self.reduction =
            1.0 - (1.0 - self.reduction) * (1.0 - n(&buff["damageReduction"]).clamp(0.0, 1.0));
    }
}

fn unlocked(value: &Value, phase: i64, level: i64) -> bool {
    let required = s(&value["phase"])
        .strip_prefix("PHASE_")
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| int(&value["phase"]));
    phase > required || (phase == required && level >= int(&value["level"]))
}

fn skill(
    raw: &Value,
    owned: &Value,
    definition: &Value,
    phase: i64,
    level: i64,
    mode: &str,
) -> Result<Skill> {
    let index = first_number(
        &[
            &raw["skillIndex"],
            &raw["defaultSkillIndex"],
            &owned["defaultSkillIndex"],
        ],
        0.0,
    )
    .max(0.0) as usize;
    let mut entry = &raw["skills"][index];
    if entry.is_null() && mode == "roguelike" {
        entry = &raw["skills"][0];
    }
    if entry.is_null() {
        entry = &owned["skills"][index];
    }
    let spec = &definition["skills"][index];
    let mut id = first_str(&[&raw["skillId"], &entry["skillId"], entry]);
    if id.is_empty()
        && !spec.is_null()
        && unlocked(&spec["unlockCond"], phase, level)
        && raw["skillIndex"] != -1
    {
        id = s(&spec["skillId"]);
    }
    if !id.is_empty() {
        if let Some(skill) = array(&definition["skills"])
            .iter()
            .find(|item| item["skillId"] == id)
        {
            if !unlocked(&skill["unlockCond"], phase, level) {
                id = "";
            }
        }
    }
    let mastery = int(&entry["specializeLevel"]);
    let fallback = if mode == "roguelike" { 7.0 } else { 1.0 };
    let rank = if mastery > 0 && matches!(mode, "roguelike" | "tower") {
        (7 + mastery) as f64
    } else {
        first_number(
            &[&raw["skillLvl"], &raw["skillLevel"], &raw["mainSkillLvl"]],
            fallback,
        )
    }
    .max(1.0) as usize;
    let levels = array(&table("skills")?[id]);
    let data = levels
        .get(rank - 1)
        .or_else(|| levels.last())
        .unwrap_or(&Value::Null);
    let sp = &data["sp"];
    let details = array(&table("v5-skills")?["skills"][id]["levels"]);
    let original = details
        .get(rank - 1)
        .or_else(|| details.last())
        .unwrap_or(&Value::Null);
    let index = array(&definition["skills"])
        .iter()
        .position(|item| item["skillId"] == id)
        .unwrap_or(index);
    Ok(Skill {
        id: id.to_owned(),
        kind: s(&data["type"]),
        sp_type: s(&sp["type"]),
        sp_cost: n(&sp["cost"]),
        sp_init: n(&sp["init"]),
        sp_inc: sp["inc"].as_f64().unwrap_or(1.0),
        duration: n(&data["duration"]),
        range: Range::load(s(&data["rangeId"]))?,
        board: &data["blackboard"],
        index,
        rank,
        raw: &original["blackboard"],
        description: s(&original["description"]),
        token: s(&definition["skills"][index]["overrideTokenKey"]).to_owned(),
        usage: raw["skillUsage"].as_i64(),
        times: int(&raw["skillTimes"]).max(1),
    })
}

fn resolve(
    id: &str,
    inst: i64,
    raw: &Value,
    owned: &Value,
    mode: &str,
    buffs: &Value,
) -> Result<Member> {
    let definition = &table("character_table")?[id];
    ensure!(
        definition.is_object()
            && (mode == "token" || !matches!(s(&definition["profession"]), "TOKEN" | "TRAP")),
        "干员数据缺失或为召唤物"
    );
    let phases = array(&definition["phases"]);
    let phase = first_number(
        &[&raw["phase"], &raw["evolvePhase"], &owned["evolvePhase"]],
        0.0,
    )
    .max(0.0) as i64;
    let level = first_number(&[&raw["level"], &owned["level"]], 1.0).max(1.0) as i64;
    let spec = phases.get(phase as usize).context("缺少该精英阶段的属性")?;
    let frames = array(&spec["attributesKeyFrames"]);
    let lower = frames
        .iter()
        .rev()
        .find(|f| int(&f["level"]) <= level)
        .or_else(|| frames.first())
        .context("缺少属性关键帧")?;
    let upper = frames
        .iter()
        .find(|f| int(&f["level"]) >= level)
        .unwrap_or(lower);
    let span = n(&upper["level"]) - n(&lower["level"]);
    let ratio = if span > 0.0 {
        ((level as f64 - n(&lower["level"])) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let rank = first_number(
        &[
            &owned["potentialRank"],
            &raw["potentialRank"],
            &raw["potential"],
        ],
        0.0,
    )
    .max(0.0) as usize;
    let mut modifiers = Vec::new();
    for rank in array(&definition["potentialRanks"]).iter().take(rank) {
        modifiers.extend(
            array(&rank["buff"]["attributes"]["attributeModifiers"])
                .iter()
                .filter(|v| v["formulaItem"] == "ADDITION"),
        );
    }
    let points = first_number(
        &[&owned["favorPoint"], &raw["favorPoint"], &raw["favor"]],
        0.0,
    );
    let percent = array(&table("trust-points")?["points"])
        .iter()
        .rev()
        .find(|p| n(&p[0]) <= points)
        .map_or(0, |p| int(&p[1]).min(100));
    let percent = if owned["favorPoint"].is_number() || raw["favorPoint"].is_number() {
        percent
    } else {
        first_number(
            &[&raw["favorPercent"], &raw["favorBattlePhase"]],
            percent as f64,
        )
        .clamp(0.0, 100.0) as i64
    };
    let favor = array(&definition["favorKeyFrames"])
        .iter()
        .rev()
        .find(|frame| percent > 0 && int(&frame["level"]) <= percent)
        .map_or(&Value::Null, |f| &f["data"]);
    let equip = first_str(&[
        &owned["currentEquip"],
        &raw["currentEquip"],
        &raw["uniequipId"],
        &raw["uniEquip"],
    ]);
    let equip_level = first_number(
        &[
            &owned["equip"][equip]["level"],
            &raw["equip"][equip]["level"],
            &raw["uniequipLevel"],
        ],
        1.0,
    );
    let module = if equip.is_empty() {
        &Value::Null
    } else {
        array(&table("uniequips")?["equips"][equip]["levels"])
            .iter()
            .rev()
            .find(|e| n(&e["level"]) <= equip_level)
            .map_or(&Value::Null, |e| &e["attrs"])
    };
    let talents = Talents::load(definition, phase, level, rank);
    let attr = |key: &str, modifier: &str, board: &str| {
        let base = lower["data"][key]
            .as_f64()
            .unwrap_or(if key == "spRecoveryPerSec" { 1.0 } else { 0.0 });
        let raw = base + (upper["data"][key].as_f64().unwrap_or(base) - base) * ratio;
        let potential: f64 = modifiers
            .iter()
            .filter(|m| m["attributeType"] == modifier)
            .map(|m| n(&m["value"]))
            .sum();
        let adjusted = raw + potential + n(&favor[key]) + n(&module[board]);
        talents.attribute(board, adjusted)
    };
    let stats = Attributes {
        hp: attr("maxHp", "MAX_HP", "max_hp").round_ties_even(),
        atk: attr("atk", "ATK", "atk").round_ties_even(),
        def: attr("def", "DEF", "def").round_ties_even(),
        res: attr("magicResistance", "MAGIC_RESISTANCE", "magic_resistance").round_ties_even(),
        speed: attr("attackSpeed", "ATTACK_SPEED", "attack_speed"),
        interval: attr("baseAttackTime", "BASE_ATTACK_TIME", "base_attack_time"),
    };
    ensure!(
        stats.hp > 0.0 && stats.interval > 0.0,
        "干员生命或攻击间隔无效"
    );
    let mut active = skill(raw, owned, definition, phase, level, mode)?;
    active.sp_init += talents.initial_sp;
    let mut member = Member {
        id: id.to_owned(),
        inst,
        phase,
        level,
        equip: (!equip.is_empty()).then(|| equip.to_owned()),
        role: s(&definition["profession"]),
        class: s(&definition["subProfessionId"]),
        position: s(&definition["position"]),
        stats,
        block: attr("blockCnt", "BLOCK_CNT", "block_cnt")
            .round_ties_even()
            .max(0.0) as i64,
        cost: attr("cost", "COST", "cost").round_ties_even().max(0.0),
        respawn: attr("respawnTime", "RESPAWN_TIME", "respawn_time").max(0.0),
        sp_recovery: attr(
            "spRecoveryPerSec",
            "SP_RECOVERY_PER_SEC",
            "sp_recovery_per_sec",
        )
        .max(0.0),
        hp_recovery: attr(
            "hpRecoveryPerSec",
            "HP_RECOVERY_PER_SEC",
            "hp_recovery_per_sec",
        ),
        damage: 1.0,
        healing: 1.0,
        reduction: 0.0,
        range: Range::load(s(&spec["rangeId"]))?,
        skill: active,
        talents,
        token: None,
        summon: None,
    };
    for buff in [&buffs["operator"], &buffs["operators"][id]] {
        member.modify(buff);
    }
    Ok(member)
}

pub(super) fn load(
    data: &Value,
    journal: &Value,
    mode: &str,
    buffs: &Value,
    notes: &mut Vec<String>,
) -> Result<Vec<Member>> {
    let raw = journal.get("squad").unwrap_or(journal);
    let entries: Vec<_> = if let Some(list) = raw.as_array() {
        list.iter().map(|row| ("", row)).collect()
    } else {
        rows(raw).collect()
    };
    let mut members = Vec::new();
    let mut seen = HashSet::new();
    for (key, row) in entries {
        if !row.is_object() {
            continue;
        }
        let inst = first_number(
            &[&row["instId"], &row["charInstId"], &row["uniqueId"]],
            key.parse().unwrap_or(0.0),
        ) as i64;
        let inst = if inst > 0 {
            inst
        } else if mode == "roguelike" {
            members.len() as i64 + 1
        } else {
            continue;
        };
        let owned = if matches!(mode, "quest" | "campaign") {
            &data["troop"]["chars"][inst.to_string()]
        } else {
            &Value::Null
        };
        let mut id = first_str(&[
            &row["charId"],
            &row["tmplId"],
            &row["characterKey"],
            &owned["charId"],
        ]);
        if id.is_empty() && key.starts_with("char_") {
            id = key;
        }
        if id.is_empty() || !seen.insert(inst) {
            continue;
        }
        match resolve(id, inst, row, owned, mode, buffs) {
            Ok(member) => {
                if member.range.is_none() {
                    notes.push(format!("{id} 缺少攻击范围，按职业近似"));
                }
                if !member.skill.id.is_empty() && member.skill.kind.is_empty() {
                    notes.push(format!("{} 未收录该技能，本次只计算普攻", member.id));
                }
                members.push(member);
            }
            Err(e) => notes.push(format!("跳过 {id}（{e}）")),
        }
    }
    ensure!(!members.is_empty(), "没有可用于模拟的干员属性");
    talents::apply_team(&mut members);
    Ok(members)
}
