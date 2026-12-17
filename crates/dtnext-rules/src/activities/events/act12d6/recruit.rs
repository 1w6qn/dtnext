use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Record;

use super::dungeon::{amount, blackboard};
use super::*;
use crate::char_growth::official_skills;
use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER, max_potential_rank};
use dtnext_rules_core::character::PROFESSION_ENUM;
use crate::random::next_u64;

const ELITE_OPERATORS: [&str; 4] = [
    "char_508_aguard",
    "char_509_acast",
    "char_510_amedic",
    "char_511_asnipe",
];

struct Ticket<'a> {
    feature: &'a Value,
    count: i64,
    upgrade_only: bool,
}

impl<'a> Ticket<'a> {
    fn load(run: &Run<'a>, index: &str) -> Result<Self, RuleError> {
        let entry = &run.current["inventory"][index];
        let count = number(&entry["count"]);
        let id = entry["id"]
            .as_str()
            .filter(|_| count > 0)
            .ok_or_else(|| RuleError::bad_request("招募券或进阶券不存在"))?;
        let content = run.content;
        let items = &content["itemTable"];
        let (feature, upgrade_only) = match items["items"][id]["type"].as_str() {
            Some("RECRUIT_TICKET") => (&items["recruitTickets"][id], false),
            Some("UPGRADE_TICKET") => (&items["upgradeTickets"][id], true),
            _ => return Err(RuleError::bad_request("该道具不能用于招募或进阶")),
        };
        if !feature.is_object() {
            return Err(RuleError::internal("缺少灰蕈迷境招募券配置"));
        }
        Ok(Self {
            feature,
            count,
            upgrade_only,
        })
    }

    fn allows_rarity(&self, rarity: i64) -> bool {
        number(&self.feature["rarity"]) & (1_i64 << rarity) != 0
    }

    fn allows(&self, operator: &Operator<'_>) -> bool {
        self.allows_rarity(operator.rarity)
            && number(&self.feature["profession"]) & operator.profession != 0
    }
}

struct Operator<'a> {
    id: &'a str,
    rarity: i64,
    profession: i64,
    data: Record<'a>,
}

impl<'a> Operator<'a> {
    fn load(package: &'a Package, id: &'a str) -> Option<Self> {
        let data = package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)?;
        let rarity = data
            .i64("Rarity")
            .filter(|rarity| (0..=5).contains(rarity))?;
        let profession = data.i64("Profession")?;
        Some(Self {
            id,
            rarity,
            profession,
            data,
        })
    }
}

#[derive(Clone, Copy)]
enum Origin {
    Owned,
    Reserve,
    Temporary,
    Elite,
}

impl Origin {
    fn of(character: &Value) -> Self {
        if character["isAddition"] == 1 {
            Self::Reserve
        } else if character["isElite"] == 1 {
            Self::Elite
        } else if character["isFree"] == 1 {
            Self::Temporary
        } else {
            Self::Owned
        }
    }
}

struct Rules<'a> {
    package: &'a Package,
    constants: &'a Value,
    buffs: Vec<&'a Value>,
    now: i64,
}

impl<'a> Rules<'a> {
    fn new(run: &'a Run<'_>, package: &'a Package) -> Self {
        let held: BTreeSet<_> = run.current["inventory"]
            .as_object()
            .into_iter()
            .flat_map(|items| items.values())
            .filter(|item| number(&item["count"]) > 0)
            .filter_map(|item| item["id"].as_str())
            .collect();
        let relics = &run.content["itemTable"]["relics"];
        let buffs = held
            .into_iter()
            .flat_map(|id| relics[id]["buffs"].as_array().into_iter().flatten())
            .collect();
        Self {
            package,
            constants: &run.content["constTable"],
            buffs,
            now: run.now,
        }
    }

    fn profession(&self, operator: &Operator<'_>) -> &str {
        self.package
            .enum_name(PROFESSION_ENUM, operator.profession)
            .unwrap_or_default()
    }

    fn cost(&self, operator: &Operator<'_>, upgrade: bool) -> i64 {
        let rarity = operator.rarity.to_string();
        let cost = &self.constants["recruitPopulationTable"][&rarity];
        if upgrade {
            return number(&cost["upgradePopulation"]).max(0);
        }
        let profession = self.profession(operator);
        let rarity_name = format!("TIER_{}", operator.rarity + 1);
        let discounts = self.buffs.iter().filter_map(|buff| {
            if buff["key"] != "recruit_cost" {
                return None;
            }
            let matches = |key, name| {
                blackboard(buff, key)["valueStr"]
                    .as_str()
                    .is_some_and(|list| list.split(',').any(|entry| entry == name))
            };
            (matches("profession", profession) && matches("rarity", &rarity_name))
                .then(|| amount(blackboard(buff, "delta")))
        });
        discounts
            .fold(number(&cost["recruitPopulation"]), i64::saturating_add)
            .max(0)
    }

    fn direct_upgrade(&self, operator: &Operator<'_>) -> bool {
        let key = format!(
            "recruit_upgrade_{}",
            self.profession(operator).to_ascii_lowercase()
        );
        operator.rarity >= 3
            && self.buffs.iter().any(|buff| {
                buff["key"] == "dynamic_update"
                    && blackboard(buff, "key")["valueStr"].as_str() == Some(key.as_str())
                    && amount(blackboard(buff, "value")) > 0
            })
    }

    fn snapshot(
        &self,
        operator: &Operator<'_>,
        source: Option<&Value>,
        origin: Origin,
        promoted: bool,
    ) -> Option<Value> {
        let phase_rules = &self.constants["charUpgradeTable"][if promoted { "1" } else { "0" }];
        let cap = phase_rules["evolvePhase"].as_i64()?;
        let phases = operator.data.list("Phases")?;
        let max_phase = phases.len().checked_sub(1)? as i64;
        let owned_phase = source
            .map_or(max_phase, |source| number(&source["evolvePhase"]))
            .clamp(0, max_phase);
        let phase = owned_phase.min(cap);
        let level_cap = phases.table(phase as usize)?.i64("MaxLevel")?.max(1);
        let use_owned_level = source.filter(|_| phase == owned_phase);
        let level = use_owned_level.map_or(level_cap, |source| {
            number(&source["level"]).clamp(1, level_cap)
        });
        let value = |key: &str| {
            source
                .and_then(|source| source.get(key))
                .cloned()
                .unwrap_or_default()
        };
        let existing_skills = value("skills");
        let mastery = number(&phase_rules["skillSpecializeLevel"]);
        let skills = official_skills(self.package, operator.id).iter().map(|(id, required)| {
            let skill = existing_skills.as_array().into_iter().flatten().find(|skill| skill["skillId"] == id.as_str());
            let specialize = skill.map_or(source.map_or(mastery, |_| 0), |skill| number(&skill["specializeLevel"]).min(mastery));
            json!({"skillId":id,"unlock":i64::from(*required <= phase),
                "specializeLevel":if phase >= 2 && *required <= phase { specialize.max(0) } else { 0 }})
        }).collect::<Vec<_>>();
        let default_skill = value("defaultSkillIndex")
            .as_u64()
            .map(|index| index as usize)
            .filter(|&index| skills.get(index).is_some_and(|skill| skill["unlock"] == 1))
            .or_else(|| skills.iter().position(|skill| skill["unlock"] == 1))
            .map_or(-1, |index| index as i64);
        let skin = value("skin");
        let skin = skin
            .as_str()
            .filter(|id| !id.is_empty())
            .map_or_else(|| format!("{}#1", operator.id), str::to_owned);
        let skill_level = number(&phase_rules["skillLevel"]).max(1);
        Some(json!({
            "charId":operator.id,"evolvePhase":phase,"level":level,
            "exp":use_owned_level.map_or(0, |source| number(&source["exp"])),
            "potentialRank":source.map_or_else(|| max_potential_rank(&operator.data), |source| number(&source["potentialRank"])),
            "favorPoint":source.map_or_else(|| dtnext_rules_core::character::load_max_favor(self.package), |source| number(&source["favorPoint"])),
            "mainSkillLvl":source.map_or(skill_level, |source| number(&source["mainSkillLvl"]).clamp(1, skill_level)),
            "gainTime":source.and_then(|source| source["gainTime"].as_i64()).unwrap_or(self.now),
            "currentTmpl":value("currentTmpl"),"tmpl":value("tmpl"),"skills":skills,
            "defaultSkillIndex":default_skill,"skin":skin,
            "isAddition":i64::from(matches!(origin, Origin::Reserve)),
            "isElite":i64::from(matches!(origin, Origin::Elite)),
            "isFree":i64::from(matches!(origin, Origin::Temporary)),
            "upgradePhase":i64::from(promoted),"upgradeLimited":owned_phase > phase,
        }))
    }
}

fn require_recruitment(run: &Run<'_>) -> Result<(), RuleError> {
    if !matches!(
        run.phase(),
        MOVE | FIRST_RECRUIT | SHOP | CHOICE | REWARD | BATTLE
    ) {
        return Err(RuleError::bad_request("当前探险阶段不能使用招募券或进阶券"));
    }
    Ok(())
}

fn characters(value: &Value) -> BTreeMap<&str, &Value> {
    value
        .as_object()
        .into_iter()
        .flat_map(|chars| chars.values())
        .filter_map(|char| Some((char["charId"].as_str()?, char)))
        .collect()
}

pub(super) fn clear_active(run: &mut Run<'_>) {
    if let Some(index) = run.meta.active_ticket.take() {
        if let Some(ticket) = run.current["inventory"].get_mut(&index) {
            ticket["recruit"] = json!([]);
            ticket["upgrade"] = json!([]);
        }
    }
}

pub(super) fn activate(
    run: &mut Run<'_>,
    state: &mut PlayerState,
    package: &Package,
    ticket_index: &str,
) -> Result<Value, RuleError> {
    require_recruitment(run)?;
    let ticket = Ticket::load(run, ticket_index)?;
    if run.meta.active_ticket.as_deref() == Some(ticket_index) {
        return Ok(json!({}));
    }
    let account = state.get(&["troop", "chars"]).unwrap_or_default();
    let owned = characters(&account);
    let hired = characters(&run.current["chars"]);
    let rules = Rules::new(run, package);
    let mut recruit = Vec::new();
    let mut upgrades = Vec::new();
    for (&id, existing) in &hired {
        let origin = Origin::of(existing);
        let source = owned
            .get(id)
            .copied()
            .filter(|_| matches!(origin, Origin::Owned));
        if existing["upgradeLimited"] != true || matches!(origin, Origin::Owned) && source.is_none()
        {
            continue;
        }
        let Some(operator) = Operator::load(package, id).filter(|op| ticket.allows(op)) else {
            continue;
        };
        if let Some(mut candidate) =
            rules
                .snapshot(&operator, source, origin, true)
                .filter(|candidate| {
                    candidate["evolvePhase"].as_i64() > existing["evolvePhase"].as_i64()
                })
        {
            candidate["instId"] = existing["instId"].clone();
            candidate["population"] = json!(if ticket.upgrade_only {
                0
            } else {
                rules.cost(&operator, true)
            });
            upgrades.push(candidate);
        }
    }
    if !ticket.upgrade_only {
        // 一张券的临时人选由对局与券实例固定，重新打开界面时不会重新抽签。
        let seed = format!(
            "{}:{ticket_index}:{}",
            run.current["status"]["uuid"], ticket.count
        );
        let mut rng = seed
            .bytes()
            .fold(0_u64, |seed, byte| seed.rotate_left(5) ^ u64::from(byte));
        let free_rarities = ticket.feature["extraFreeRarity"].as_array();
        let mut temporary = None;
        if let Some(rarities) = free_rarities.filter(|rarities| !rarities.is_empty()) {
            let mut pool = package
                .keys(CHARACTER_TABLE, CHARS_CONTAINER)
                .unwrap_or_default();
            pool.retain(|id| {
                id.starts_with("char_")
                    && !id.contains("amiya")
                    && !hired.contains_key(id.as_str())
                    && Operator::load(package, id).is_some_and(|op| {
                        ticket.allows(&op)
                            && rarities.contains(&json!(op.rarity))
                            && op.data.bool("IsNotObtainable") != Some(true)
                    })
            });
            pool.sort_unstable();
            if !pool.is_empty() {
                let pick = (next_u64(&mut rng) % pool.len() as u64) as usize;
                temporary = Some(pool.swap_remove(pick));
            }
        }
        let mut extras = BTreeMap::new();
        for id in ticket.feature["extraCharIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            extras.insert(id, Origin::Reserve);
        }
        if let Some(id) = &temporary {
            extras.insert(id.as_str(), Origin::Temporary);
        }
        let mut elites: Vec<_> = ELITE_OPERATORS
            .into_iter()
            .filter(|id| {
                !hired.contains_key(id)
                    && Operator::load(package, id).is_some_and(|op| ticket.allows(&op))
            })
            .collect();
        for _ in 0..elites
            .len()
            .min(number(&ticket.feature["extraEliteNum"]).max(0) as usize)
        {
            let pick = (next_u64(&mut rng) % elites.len() as u64) as usize;
            extras.insert(elites.swap_remove(pick), Origin::Elite);
        }
        for (&id, &source) in &owned {
            if hired.contains_key(id) || extras.contains_key(id) {
                continue;
            }
            let Some(operator) = Operator::load(package, id).filter(|op| ticket.allows(op)) else {
                continue;
            };
            if let Some(mut candidate) = rules.snapshot(
                &operator,
                Some(source),
                Origin::Owned,
                rules.direct_upgrade(&operator),
            ) {
                candidate["population"] = json!(rules.cost(&operator, false));
                recruit.push(candidate);
            }
        }
        for (id, origin) in extras {
            if hired.contains_key(id) {
                continue;
            }
            let Some(operator) =
                Operator::load(package, id).filter(|op| ticket.allows_rarity(op.rarity))
            else {
                continue;
            };
            if let Some(mut candidate) =
                rules.snapshot(&operator, None, origin, rules.direct_upgrade(&operator))
            {
                candidate["population"] = json!(0);
                recruit.push(candidate);
            }
        }
    }
    let mut next_id = hired
        .values()
        .map(|char| number(&char["instId"]))
        .max()
        .unwrap_or(0);
    for candidate in &mut recruit {
        next_id += 1;
        candidate["instId"] = json!(next_id);
    }
    // 旧客户端只读取当前券类型对应的候选列表，普通券的付费进阶也走招募请求。
    if !ticket.upgrade_only {
        recruit.append(&mut upgrades);
    }
    clear_active(run);
    let entry = &mut run.current["inventory"][ticket_index];
    entry["recruit"] = json!(recruit);
    entry["upgrade"] = json!(upgrades);
    run.meta.active_ticket = Some(ticket_index.to_owned());
    Ok(json!({}))
}

pub(super) fn select(
    run: &mut Run<'_>,
    state: &mut PlayerState,
    package: &Package,
    ticket_index: &str,
    inst_id: &str,
    upgrade_ticket: bool,
) -> Result<Value, RuleError> {
    require_recruitment(run)?;
    let ticket = Ticket::load(run, ticket_index)?;
    if run.meta.active_ticket.as_deref() != Some(ticket_index) {
        return Err(RuleError::bad_request("请先激活这张招募券或进阶券"));
    }
    if upgrade_ticket != ticket.upgrade_only {
        return Err(RuleError::bad_request("提交的券类型与道具不符"));
    }
    let count = ticket.count;
    // 旧客户端提交 -1 表示放弃本张券。
    if inst_id == "-1" {
        consume_ticket(run, ticket_index, count);
        return Ok(json!({"chars":[]}));
    }
    let id = inst_id
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(|| RuleError::bad_request("候选干员编号无效"))?;
    let list = if upgrade_ticket { "upgrade" } else { "recruit" };
    let mut candidate = run.current["inventory"][ticket_index][list]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["instId"] == id))
        .cloned()
        .ok_or_else(|| RuleError::bad_request("候选干员不在该券的列表中"))?;
    let char_id = candidate["charId"].as_str().unwrap_or_default();
    let origin = Origin::of(&candidate);
    let operator =
        Operator::load(package, char_id).ok_or_else(|| RuleError::internal("候选干员数据缺失"))?;
    let reserves = ticket.feature["extraCharIds"].as_array();
    if !ticket.allows(&operator)
        && !(!upgrade_ticket
            && matches!(origin, Origin::Reserve)
            && ticket.allows_rarity(operator.rarity)
            && reserves.is_some_and(|ids| ids.contains(&json!(char_id))))
    {
        return Err(RuleError::bad_request("该券不适用于此干员"));
    }
    if matches!(origin, Origin::Owned) {
        let account = state.get(&["troop", "chars"]).unwrap_or_default();
        if !characters(&account).contains_key(char_id) {
            return Err(RuleError::bad_request("该干员未加入账号干员名册"));
        }
    }
    let key = id.to_string();
    let hired = &run.current["chars"];
    let upgrading = hired[&key]["charId"] == char_id;
    if (upgrade_ticket || upgrading) && (!upgrading || hired[&key]["upgradeLimited"] != true) {
        return Err(RuleError::bad_request("该干员当前无法进阶"));
    }
    if !upgrading && (hired.get(&key).is_some() || characters(hired).contains_key(char_id)) {
        return Err(RuleError::bad_request("该干员已在探险队伍中"));
    }
    let profession = package.enum_name(PROFESSION_ENUM, operator.profession);
    let rarity = operator.rarity.to_string();
    let rules = Rules::new(run, package);
    let cost = if upgrade_ticket || (!upgrading && !matches!(origin, Origin::Owned)) {
        0
    } else {
        rules.cost(&operator, upgrading)
    };
    let status = &mut run.current["status"];
    let available =
        number(&status["populationMax"]).saturating_sub(number(&status["populationCost"]));
    if cost > available {
        return Err(RuleError::bad_request(format!(
            "希望不足，需要 {cost}，当前可用 {available}"
        )));
    }

    candidate
        .as_object_mut()
        .expect("候选干员是对象")
        .remove("population");
    inc(&mut status["populationCost"], cost);
    run.current["chars"][&key] = candidate.clone();
    if !upgrading {
        inc(&mut run.current["record"]["recruitChars"], 1);
        inc(&mut run.meta.counters["roster_rarity"][&rarity], 1);
        if let Some(profession) = profession {
            inc(&mut run.meta.counters["roster_profession"][profession], 1);
        }
    }
    if run.meta.counters["initial_ticket"][ticket_index] != true {
        let counter = if upgrading {
            "upgrade_char"
        } else {
            "recruit_char"
        };
        inc(&mut run.meta.counters[counter], 1);
    }
    consume_ticket(run, ticket_index, count);
    Ok(json!({"chars":[candidate]}))
}

fn consume_ticket(run: &mut Run<'_>, ticket_index: &str, count: i64) {
    if count == 1 {
        run.current["inventory"]
            .as_object_mut()
            .expect("道具栏是对象")
            .remove(ticket_index);
    } else {
        run.current["inventory"][ticket_index]["count"] = json!(count - 1);
    }
    clear_active(run);
}
