use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use dtnext_data::Package;
use dtnext_rules_core::character::{
    CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, CHARACTER_TABLE, CHARS_CONTAINER as
    CHARACTERS_CONTAINER, PROFESSION_ENUM,
};
use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::RuleError;
use super::str_list;

const MISSION_CONTAINER: &str = "MissionList";
const EQUIP_CONTAINER: &str = "EquipDict";
const POSITION_MELEE: i64 = 1;
const POSITION_RANGED: i64 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquipMissionAdvance {
    pub mission_id: String,
    pub value: i64,
    pub target: i64,
}

pub struct EquipBattleInput<'a> {
    pub stage_id: &'a str,
    pub complete_state: i64,
    pub squad: &'a Value,
    /// 助战干员的战斗形态 ID。助战独立于开战编队的自有槽位。
    pub assist_char: Option<&'a str>,
    pub stats: &'a Value,
}

#[derive(Debug, Clone)]
struct MissionDef {
    id: String,
    template: String,
    params: Vec<String>,
    equip_id: String,
    char_id: String,
    show_phase: i64,
}

struct MissionIndex {
    defs: Vec<MissionDef>,
    by_char: HashMap<String, Vec<usize>>,
    by_owner: HashMap<String, Vec<usize>>,
}

static MISSION_INDEX: Mutex<Option<(usize, Arc<MissionIndex>)>> = Mutex::new(None);

fn mission_index(package: &Package) -> Arc<MissionIndex> {
    let key = package as *const Package as usize;
    if let Ok(guard) = MISSION_INDEX.lock() {
        if let Some((cached, index)) = guard.as_ref() {
            if *cached == key {
                return Arc::clone(index);
            }
        }
    }
    let mut defs = Vec::new();
    let mut by_owner: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_char: HashMap<String, Vec<usize>> = HashMap::new();
    if let Some(ids) = package.keys(UNIEQUIP_TABLE, MISSION_CONTAINER) {
        for id in ids {
            let Some(rec) = package.record(UNIEQUIP_TABLE, MISSION_CONTAINER, &id) else {
                continue;
            };
            let template = rec.str("Template").unwrap_or("").to_string();
            if template.is_empty() {
                continue;
            }
            let equip_id = rec.str("UniEquipId").unwrap_or("").to_string();
            let Some(equip) = package.record(UNIEQUIP_TABLE, EQUIP_CONTAINER, &equip_id) else {
                continue;
            };
            let owner_char_id = equip.str("CharId").unwrap_or_default().to_string();
            if owner_char_id.is_empty() {
                continue;
            }
            let equip_template_id = equip
                .str("TmplId")
                .filter(|id| !id.is_empty())
                .unwrap_or(&owner_char_id)
                .to_string();
            let index = defs.len();
            by_owner.entry(owner_char_id).or_default().push(index);
            by_char
                .entry(equip_template_id.clone())
                .or_default()
                .push(index);
            defs.push(MissionDef {
                id,
                template,
                params: str_list(&rec, "ParamList"),
                equip_id,
                char_id: equip_template_id,
                show_phase: equip.i64("ShowEvolvePhase").unwrap_or(2),
            });
        }
    }
    let index = Arc::new(MissionIndex { defs, by_char, by_owner });
    if let Ok(mut guard) = MISSION_INDEX.lock() {
        *guard = Some((key, Arc::clone(&index)));
    }
    index
}

fn param_num(params: &[String], index: usize, default: i64) -> i64 {
    params
        .get(index)
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .unwrap_or(default)
}

fn param_text<'a>(params: &'a [String], index: usize) -> &'a str {
    params.get(index).map(String::as_str).unwrap_or("")
}

fn split_list(text: &str) -> Vec<String> {
    text.split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// id 清单（分号或逗号分隔；`EquipmentBattleCharKilled` 的干员+召唤物清单实测用逗号）。
fn split_ids(text: &str) -> Vec<String> {
    text.split([';', ','])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

#[derive(Default)]
struct StatView {
    char_damage: HashMap<String, i64>,
    char_damage_by_type: HashMap<String, Vec<i64>>,
    char_element_damage: HashMap<String, Vec<i64>>,
    char_element_burst: HashMap<String, Vec<i64>>,
    skill_casts: HashMap<(String, String), i64>,
    /// ListCounterPool 保留不同键首次出现的顺序，重复部署只增加原位计数。
    first_deployed: Option<String>,
    deploy: HashMap<String, i64>,
    dead: HashMap<String, i64>,
    withdrawn: HashMap<String, i64>,
    extra: HashMap<String, i64>,
    /// 是否存在对应统计（区分「本场 0」与「无该字段」）。
    has_char_stats: bool,
    has_skill_stats: bool,
    has_extra: bool,
}

fn number_i64(value: Option<&Value>) -> i64 {
    match value {
        Some(Value::Number(number)) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value.ceil() as i64))
            .unwrap_or(0),
        Some(Value::String(text)) => text.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn damage_i64(value: Option<&Value>) -> i64 {
    // 客户端累计 HP/EP 变动，输出总伤害可能以负值记录。
    value
        .and_then(|value| {
            value
                .as_f64()
                .or_else(|| value.as_str()?.trim().parse().ok())
        })
        .filter(|value| value.is_finite())
        .map_or(0, |value| value.abs().ceil() as i64)
}

fn stat_values(value: Option<&Value>, convert: fn(Option<&Value>) -> i64) -> Vec<i64> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().map(|item| convert(Some(item))).collect())
        .unwrap_or_default()
}

impl StatView {
    fn parse(stats: &Value, inst_by_char: &HashMap<String, i64>) -> Self {
        let mut view = StatView::default();
        if let Some(advanced) = stats.get("charAdvancedStats").and_then(Value::as_object) {
            for (char_id, entry) in advanced {
                if let Some(entry) = entry.as_object() {
                    if let Some(damage) = entry.get("outputDamageTotal") {
                        view.char_damage
                            .insert(char_id.clone(), damage_i64(Some(damage)));
                    }
                    let by_type = stat_values(entry.get("outputDamageByTypeTotal"), damage_i64);
                    if !by_type.is_empty() {
                        view.char_damage_by_type.insert(char_id.clone(), by_type);
                    }
                    let element = stat_values(entry.get("outputElementDamageTotal"), damage_i64);
                    if !element.is_empty() {
                        view.char_element_damage.insert(char_id.clone(), element);
                    }
                    let burst = stat_values(entry.get("outputEpBreakCnt"), number_i64);
                    if !burst.is_empty() {
                        view.char_element_burst.insert(char_id.clone(), burst);
                    }
                }
            }
        }
        if let Some(rows) = stats.get("charStats").and_then(Value::as_array) {
            view.has_char_stats = !rows.is_empty();
            for row in rows {
                let key = row.get("Key");
                let Some(char_id) = key
                    .and_then(|key| key.get("charId"))
                    .and_then(Value::as_str)
                else {
                    continue;
                };
                let counter = key
                    .and_then(|key| key.get("counterType"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let value = number_i64(row.get("Value")).max(0);
                let slot = match counter {
                    "SPAWN" => {
                        if value > 0
                            && char_id.starts_with("char_")
                            && view.first_deployed.is_none()
                        {
                            view.first_deployed = Some(char_id.to_owned());
                        }
                        &mut view.deploy
                    }
                    "DEAD" => &mut view.dead,
                    "WITHDRAW" => &mut view.withdrawn,
                    _ => continue,
                };
                let count = slot.entry(char_id.to_owned()).or_default();
                *count = count.saturating_add(value);
            }
        }
        if let Some(rows) = stats.get("skillTrigStats").and_then(Value::as_array) {
            view.has_skill_stats = !rows.is_empty();
            for row in rows {
                let key = row.get("Key");
                let Some(char_id) = key
                    .and_then(|key| key.get("charId"))
                    .and_then(Value::as_str)
                else {
                    continue;
                };
                let Some(skill_id) = key
                    .and_then(|key| key.get("skillId"))
                    .and_then(Value::as_str)
                else {
                    continue;
                };
                let value = number_i64(row.get("Value")).max(0);
                let count = view
                    .skill_casts
                    .entry((char_id.to_string(), skill_id.to_string()))
                    .or_default();
                *count = count.saturating_add(value);
            }
        }
        if let Some(info) = stats.get("extraBattleInfo").and_then(Value::as_object) {
            view.has_extra = !info.is_empty();
            for (name, value) in info {
                if let Some(id) = name.strip_prefix("OUTPUT_DAMAGE_TOTAL,") {
                    let damage = number_i64(Some(value)).saturating_neg().max(0);
                    view.char_damage.insert(id.to_owned(), damage);
                    continue;
                }
                let value = number_i64(Some(value)).max(0);
                if value > 0 {
                    view.extra.insert(name.clone(), value);
                }
            }
        }
        if let Some(rows) = stats.get("charList").and_then(Value::as_object) {
            for (char_id, inst) in inst_by_char {
                let Some(row) = rows.get(&inst.to_string()).and_then(Value::as_array) else {
                    continue;
                };
                view.read_packed_char_stats(char_id, row);
            }
        }
        view
    }

    fn read_packed_char_stats(&mut self, char_id: &str, row: &[Value]) {
        // BattleStats._GetCharCommonLogList 先写三个伤害区间/快照字段和编队元数据。
        if let Some((total, elements)) = row
            .get(4)
            .and_then(Value::as_array)
            .and_then(|values| values.split_first())
        {
            self.char_damage
                .entry(char_id.to_owned())
                .or_insert_with(|| damage_i64(Some(total)));
            if !elements.is_empty() {
                self.char_element_damage
                    .entry(char_id.to_owned())
                    .or_insert_with(|| {
                        elements
                            .iter()
                            .map(|value| damage_i64(Some(value)))
                            .collect()
                    });
            }
        }
        if let Some(bursts) = row.get(5).filter(|value| value.is_array()) {
            self.char_element_burst
                .entry(char_id.to_owned())
                .or_insert_with(|| stat_values(Some(bursts), number_i64));
        }
        if let Some(by_type) = row.get(6).filter(|value| value.is_array()) {
            self.char_damage_by_type
                .entry(char_id.to_owned())
                .or_insert_with(|| stat_values(Some(by_type), damage_i64));
        }
    }

    fn damage(&self, char_id: &str) -> Option<i64> {
        self.char_damage.get(char_id).copied()
    }

    fn damage_sum(&self, ids: &[String]) -> Option<i64> {
        ids.iter()
            .filter_map(|id| self.damage(id))
            .reduce(i64::saturating_add)
    }

    fn damage_by_type(&self, char_id: &str, damage_type: i64) -> Option<i64> {
        let index = usize::try_from(damage_type).ok()?;
        self.char_damage_by_type
            .get(char_id)
            .and_then(|values| values.get(index).copied())
    }

    fn element_damage(&self, char_id: &str, element: i64) -> Option<i64> {
        let index = usize::try_from(element).ok()?.checked_sub(1)?;
        self.char_element_damage
            .get(char_id)
            .and_then(|values| values.get(index).copied())
    }

    fn element_burst(&self, char_id: &str, element: i64) -> Option<i64> {
        let index = usize::try_from(element).ok()?.checked_sub(1)?;
        self.char_element_burst
            .get(char_id)
            .and_then(|values| values.get(index).copied())
    }

    fn skill_casts(&self, char_id: &str, skill_ids: &[String]) -> Option<i64> {
        if !self.has_skill_stats {
            return None;
        }
        Some(
            skill_ids
                .iter()
                .filter_map(|skill| {
                    self.skill_casts
                        .get(&(char_id.to_string(), skill.clone()))
                        .copied()
                })
                .fold(0, i64::saturating_add),
        )
    }

    fn deploy_count(&self, char_id: &str) -> Option<i64> {
        if !self.has_char_stats {
            return None;
        }
        Some(self.deploy.get(char_id).copied().unwrap_or(0))
    }

    fn deploy_sum(&self, ids: &[String]) -> Option<i64> {
        if (!self.has_char_stats && !self.has_extra) || ids.is_empty() {
            return None;
        }
        Some(ids.iter().fold(0i64, |total, id| {
            let manual = self.deploy.get(id).copied().unwrap_or(0);
            let automatic = self.extra.get(&format!("SPAWN,{id}")).copied().unwrap_or(0);
            total.saturating_add(manual).saturating_add(automatic)
        }))
    }

    fn dead_count(&self, char_id: &str) -> Option<i64> {
        if !self.has_char_stats {
            return None;
        }
        Some(self.dead.get(char_id).copied().unwrap_or(0))
    }

    fn extra_sum(&self, spec: &str) -> Option<i64> {
        let patterns: Vec<Vec<&str>> = spec
            .split(';')
            .map(str::trim)
            .filter(|pattern| !pattern.is_empty())
            .map(|pattern| pattern.split(',').collect())
            .collect();
        if !self.has_extra || patterns.is_empty() {
            return None;
        }
        Some(
            self.extra
                .iter()
                .filter(|(name, _)| {
                    patterns.iter().any(|pattern| {
                        let mut fields = name.split(',');
                        pattern.iter().all(|part| {
                            fields
                                .next()
                                .is_some_and(|field| *part == "*" || *part == field)
                        }) && fields.next().is_none()
                    })
                })
                .fold(0i64, |total, (_, value)| total.saturating_add(*value)),
        )
    }

    fn kill_count(&self, char_id: &str) -> Option<i64> {
        if !self.has_extra || char_id.is_empty() {
            return None;
        }
        let key = format!("KILL_COUNT,{char_id}");
        Some(self.extra.get(&key).copied().unwrap_or(0))
    }

    fn kill_sum(&self, ids: &[String]) -> Option<i64> {
        ids.iter().try_fold(0i64, |total, id| {
            Some(total.saturating_add(self.kill_count(id)?))
        })
    }
}

fn fall_down_event(spec: &str) -> bool {
    spec.starts_with("SIMPLE,") && spec.ends_with(",fall_down")
}

struct BattleCtx {
    stage_id: String,
    complete_state: i64,
    assist_char: Option<String>,
    /// 编队槽位数，含助战。
    member_count: usize,
    has_unresolved_member: bool,
    inst_by_char: HashMap<String, i64>,
}

impl BattleCtx {
    fn build(state: &mut PlayerState, package: &Package, input: &EquipBattleInput<'_>) -> Self {
        let mut ctx = BattleCtx {
            stage_id: input.stage_id.to_string(),
            complete_state: input.complete_state,
            assist_char: None,
            member_count: 0,
            has_unresolved_member: false,
            inst_by_char: HashMap::new(),
        };
        if let Some(assist) = input.assist_char {
            ctx.member_count += 1;
            if assist.starts_with("char_") {
                ctx.assist_char = Some(assist.to_owned());
            } else {
                ctx.has_unresolved_member = true;
            }
        }
        let Some(slots) = input.squad.get("slots").and_then(Value::as_array) else {
            return ctx;
        };
        for slot in slots {
            let Some(inst) = slot.get("charInstId").and_then(Value::as_i64) else {
                continue;
            };
            if inst <= 0 {
                continue;
            }
            ctx.member_count += 1;
            let inst_text = inst.to_string();
            let char_id = state
                .get(&["troop", "chars", inst_text.as_str(), "charId"])
                .and_then(|value| value.as_str().map(str::to_string));
            let Some(char_id) = char_id else {
                ctx.has_unresolved_member = true;
                continue;
            };
            // 编队 currentTmpl 记录开战时的职业，不能从结算时角色页的选择反推。
            let selected = slot
                .get("currentTmpl")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .unwrap_or(&char_id);
            if selected != char_id {
                let allowed = package
                    .record(
                        CHAR_PATCH_TABLE,
                        PATCH_INFOS_CONTAINER,
                        &char_id,
                    )
                    .and_then(|patch| patch.list("TmplIds"))
                    .is_some_and(|ids| (0..ids.len()).any(|i| ids.str(i) == Some(selected)));
                if !allowed
                    || !state.contains(&["troop", "chars", inst_text.as_str(), "tmpl", selected])
                    || !dtnext_rules_core::character::template_unlocked(state, package, selected)
                {
                    ctx.has_unresolved_member = true;
                    continue;
                }
            }
            let char_id = selected.to_string();
            ctx.inst_by_char.insert(char_id, inst);
        }
        ctx
    }

    fn deployed(&self, stats: &StatView, char_id: &str) -> bool {
        stats
            .deploy_count(char_id)
            .map(|count| count > 0)
            .unwrap_or(false)
    }

    fn other_members(&self, char_id: &str) -> usize {
        self.member_count
            .saturating_sub(usize::from(self.inst_by_char.contains_key(char_id)))
    }

    fn other_char_ids(&self, char_id: &str) -> Option<Vec<&str>> {
        if self.has_unresolved_member {
            return None;
        }
        Some(
            self.inst_by_char
                .keys()
                .map(String::as_str)
                .filter(|id| *id != char_id)
                .chain(self.assist_char.as_deref())
                .collect(),
        )
    }
}

fn char_attr(package: &Package, char_id: &str, field: &str) -> Option<i64> {
    package
        .record(CHARACTER_TABLE, CHARACTERS_CONTAINER, char_id)
        .or_else(|| package.record(CHAR_PATCH_TABLE, "PatchChars", char_id))
        .and_then(|rec| rec.i64(field))
}

fn char_profession(package: &Package, char_id: &str) -> Option<String> {
    let value = char_attr(package, char_id, "Profession")?;
    package
        .enum_name(PROFESSION_ENUM, value)
        .map(str::to_string)
}

/// 星级（1..6）：内容包 `Rarity` 是 0 基枚举（TIER_1 = 0）。
fn char_star(package: &Package, char_id: &str) -> Option<i64> {
    Some(char_attr(package, char_id, "Rarity")? + 1)
}

fn char_position(package: &Package, char_id: &str) -> Option<i64> {
    char_attr(package, char_id, "Position")
}

enum Advance {
    Sum(i64),
    Hit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sum,
    Field,
    Once,
}

const SUM_TEMPLATES: &[&str] = &[
    "EquipmentDamageTotal",
    "EquipmentDamageTotalWithToken",
    "EquipmentDamageTypeTotal",
    "EquipmentElementBurst",
    "EquipmentSkillCast",
    "EquipmentDeployTotal",
    "EquipmentCharKilled",
    "EquipmentEventTotal",
];

const FIELD_TEMPLATES: &[&str] = &[
    "EquipmentBattleCharDamage",
    "EquipmentBattleCharKilled",
    "EquipmentSkillCastBattle",
    "EquipmentDeployStage",
    "EquipmentEventBattleMore",
    "EquipmentSquadProStage",
    "EquipmentSquadStarStage",
    "EquipmentDeployCharAndKillCnt",
    "EquipmentDeployCharOrder",
];

fn kind_of(template: &str) -> Kind {
    if SUM_TEMPLATES.contains(&template) {
        Kind::Sum
    } else if FIELD_TEMPLATES.contains(&template) {
        Kind::Field
    } else {
        Kind::Once
    }
}

fn target_of(template: &str, params: &[String]) -> i64 {
    match kind_of(template) {
        Kind::Sum => match template {
            "EquipmentDamageTotal" | "EquipmentDamageTotalWithToken" => param_num(params, 1, 1),
            "EquipmentDamageTypeTotal" | "EquipmentElementBurst" | "EquipmentSkillCast" => {
                param_num(
                    params,
                    if template == "EquipmentSkillCast" {
                        2
                    } else {
                        1
                    },
                    1,
                )
            }
            "EquipmentDeployTotal" => param_num(params, 0, 1),
            "EquipmentCharKilled" => param_num(params, 1, 1),
            "EquipmentEventTotal" => param_num(params, 2, 1),
            _ => param_num(params, 0, 1),
        }
        .max(1),
        Kind::Field => param_num(params, 0, 1).max(1),
        Kind::Once => 1,
    }
}

// ParamList 末项按分号分组。SquadNum 只给人数上限，SquadProEx 列出禁用职业，其他模板用「上限,约束」。
fn squad_rule_hit(
    package: &Package,
    template: &str,
    params: &[String],
    char_id: &str,
    ctx: &BattleCtx,
    spec_index: usize,
) -> Option<bool> {
    let spec = param_text(params, spec_index);
    if template == "EquipmentSquadProEx" {
        let banned: HashSet<String> = split_list(spec).into_iter().collect();
        if banned.is_empty() {
            return Some(true);
        }
        let others = ctx.other_char_ids(char_id)?;
        for id in others {
            let Some(profession) = char_profession(package, id) else {
                return None;
            };
            if banned.contains(&profession) {
                return Some(false);
            }
        }
        return Some(true);
    }
    if template == "EquipmentSquadNum" {
        let max = param_num(params, spec_index, i64::MAX);
        return Some(ctx.other_members(char_id) as i64 <= max);
    }
    // 多组「上限,约束」：上限取各组最大值，约束取并集逐人校验。
    let mut max_others: Option<i64> = None;
    let mut constraints: Vec<String> = Vec::new();
    for group in spec
        .split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let (max_raw, constraint) = match group.split_once(',') {
            Some((max, constraint)) => (max.trim(), constraint.trim()),
            None => (group, ""),
        };
        if let Ok(max) = max_raw.parse::<i64>() {
            max_others = Some(max_others.map_or(max, |current| current.max(max)));
        }
        if !constraint.is_empty() {
            constraints.push(constraint.to_string());
        }
    }
    if let Some(max) = max_others {
        if ctx.other_members(char_id) as i64 > max {
            return Some(false);
        }
    }
    if constraints.is_empty() {
        return Some(true);
    }
    let others = ctx.other_char_ids(char_id)?;
    for id in others {
        let mut allowed = false;
        for constraint in &constraints {
            let hit = if constraint == "MELEE" || constraint == "RANGED" {
                let position = char_position(package, id)?;
                let want = if constraint == "MELEE" {
                    POSITION_MELEE
                } else {
                    POSITION_RANGED
                };
                position == want
            } else if let Ok(star) = constraint.parse::<i64>() {
                char_star(package, id)? == star
            } else {
                char_profession(package, id)? == *constraint
            };
            if hit {
                allowed = true;
                break;
            }
        }
        if !allowed {
            return Some(false);
        }
    }
    Some(true)
}

fn advance_for(
    package: &Package,
    def: &MissionDef,
    ctx: &BattleCtx,
    stats: &StatView,
) -> Option<Advance> {
    let template = def.template.as_str();
    let params = def.params.as_slice();
    let char_id = def.char_id.as_str();
    let kind = kind_of(template);
    let required_stage = param_text(params, 1);
    match kind {
        Kind::Once => {
            if ctx.complete_state < 3 {
                return None;
            }
            if !required_stage.is_empty()
                && !required_stage.contains(';')
                && ctx.stage_id != required_stage
            {
                return None;
            }
            if !required_stage.is_empty() && required_stage.contains(';') {
                let stages = split_list(required_stage);
                if !stages.iter().any(|stage| stage == &ctx.stage_id) {
                    return None;
                }
            }
            let squad_membership_suffices =
                template == "EquipmentEventStageMore" && fall_down_event(param_text(params, 3));
            if !squad_membership_suffices && !ctx.deployed(stats, char_id) {
                return None;
            }
        }
        _ => {
            if ctx.complete_state < 2 {
                return None;
            }
        }
    }
    let hit = match template {
        "EquipmentDamageTotal" => {
            let element = param_num(params, 2, 0);
            let value = if element == 0 {
                stats.damage(char_id)?
            } else {
                stats.element_damage(char_id, element)?
            };
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentDamageTotalWithToken" => {
            let mut ids = split_ids(param_text(params, 0));
            if ids.is_empty() {
                ids.push(param_text(params, 2).to_string());
            }
            let value = stats.damage_sum(&ids)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentDamageTypeTotal" => {
            let damage_type = param_num(params, 2, 0);
            let value = stats.damage_by_type(char_id, damage_type)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentElementBurst" => {
            let element = param_num(params, 2, 0);
            let value = stats.element_burst(char_id, element)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentSkillCast" => {
            let skills = split_list(param_text(params, 1));
            let value = stats.skill_casts(char_id, &skills)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentDeployTotal" => {
            let tokens = split_list(param_text(params, 1));
            let value = stats.deploy_sum(&tokens)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentCharKilled" => {
            let ids = split_ids(param_text(params, 0));
            let value = stats.kill_sum(&ids)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentEventTotal" => {
            let key = param_text(params, 1);
            let value = stats.extra_sum(key)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentBattleCharDamage" => {
            let ids = split_ids(param_text(params, 1));
            let threshold = param_num(params, 2, 0);
            if !ctx.deployed(stats, char_id) {
                return None;
            }
            stats.damage_sum(&ids).map(|value| value >= threshold)?
        }
        "EquipmentBattleCharKilled" => {
            let ids = split_ids(param_text(params, 1));
            let threshold = param_num(params, 2, 0);
            if !ctx.deployed(stats, char_id) {
                return None;
            }
            stats.kill_sum(&ids).map(|value| value >= threshold)?
        }
        "EquipmentSkillCastBattle" => {
            let skills = split_list(param_text(params, 1));
            let threshold = param_num(params, 2, 0);
            let skill_char = param_text(params, 3);
            if !ctx.deployed(stats, char_id) {
                return None;
            }
            stats
                .skill_casts(skill_char, &skills)
                .map(|value| value >= threshold)?
        }
        "EquipmentDeployStage" => {
            let need = param_num(params, 1, 1);
            let tokens = split_list(param_text(params, 2));
            if !ctx.deployed(stats, char_id) {
                return None;
            }
            stats.deploy_sum(&tokens)? >= need
        }
        "EquipmentEventBattleMore" => {
            let key = param_text(params, 2);
            let threshold = param_num(params, 3, 1);
            if !fall_down_event(key) && !ctx.deployed(stats, char_id) {
                return None;
            }
            stats.extra_sum(key).map(|value| value >= threshold)?
        }
        "EquipmentSquadProStage" | "EquipmentSquadStarStage" => {
            if !ctx.deployed(stats, char_id) {
                return None;
            }
            squad_rule_hit(package, template, params, char_id, ctx, 2)?
        }
        "EquipmentDeployCharAndKillCnt" => {
            let deploy_need = param_num(params, 1, 1);
            let kill_need = param_num(params, 4, 0);
            let deploy = stats.deploy_count(char_id)?;
            let kills = stats.kill_count(char_id)?;
            deploy >= deploy_need && kills >= kill_need
        }
        "EquipmentDeployCharOrder" => {
            param_num(params, 1, 0) == 1 && stats.first_deployed.as_deref() == Some(char_id)
        }
        "EquipmentDeployOneNoEvac" => {
            param_num(params, 3, 0) == 1
                && stats.first_deployed.as_deref() == Some(char_id)
                && stats.dead_count(char_id)? == 0
                && stats.withdrawn.get(char_id).copied().unwrap_or(0) == 0
        }
        "EquipmentSquadPro"
        | "EquipmentSquadPos"
        | "EquipmentSquadStar"
        | "EquipmentSquadNum"
        | "EquipmentSquadProEx" => squad_rule_hit(package, template, params, char_id, ctx, 3)?,
        "EquipmentSquadNoAnyDead" => {
            stats.has_char_stats
                && !stats
                    .dead
                    .iter()
                    .any(|(id, count)| id.starts_with("char_") && *count > 0)
        }
        "EquipmentCharKilledStage" => {
            let threshold = param_num(params, 3, 1);
            let ids = split_ids(param_text(params, 2));
            stats.kill_sum(&ids).map(|value| value >= threshold)?
        }
        "EquipmentEventStageMore" => {
            let key = param_text(params, 3);
            let threshold = param_num(params, 4, 1);
            stats.extra_sum(key).map(|value| value >= threshold)?
        }
        "EquipmentEventStageKill" => {
            let kill_need = param_num(params, 3, 1);
            let key = param_text(params, 4);
            let stat_need = param_num(params, 5, 1);
            let kills = stats.kill_count(char_id)?;
            let stat = stats.extra_sum(key)?;
            kills >= kill_need && stat >= stat_need
        }
        "EquipmentSkillCastStage" => {
            let skills = split_list(param_text(params, 2));
            let threshold = param_num(params, 3, 1);
            stats
                .skill_casts(char_id, &skills)
                .map(|value| value >= threshold)?
        }
        "EquipmentDamageStage" => {
            let threshold = param_num(params, 3, 0);
            let element = param_num(params, 4, 0);
            let value = if element == 0 {
                stats.damage(char_id)?
            } else {
                stats.element_damage(char_id, element)?
            };
            value >= threshold
        }
        "EquipmentDamageTypeStage" => {
            let threshold = param_num(params, 3, 0);
            let damage_type = param_num(params, 4, 0);
            stats
                .damage_by_type(char_id, damage_type)
                .map(|value| value >= threshold)?
        }
        "EquipmentElementBurstStage" => {
            let threshold = param_num(params, 3, 1);
            let element = param_num(params, 4, 0);
            stats
                .element_burst(char_id, element)
                .map(|value| value >= threshold)?
        }
        "EquipmentStageDeployCntAndSpec" => {
            let max_others = param_num(params, 3, 0);
            if !stats.has_char_stats {
                return None;
            }
            let deployers = stats
                .deploy
                .iter()
                .filter(|(id, count)| {
                    **count > 0 && id.starts_with("char_") && id.as_str() != char_id
                })
                .count() as i64;
            deployers <= max_others
        }
        _ => false,
    };
    hit.then_some(Advance::Hit)
}

fn saved_mission(
    state: &mut PlayerState,
    mission_id: &str,
) -> Option<(i64, i64, Map<String, Value>)> {
    let value = state.get(&["equipment", "missions", mission_id])?;
    let object = value.as_object()?.clone();
    let current = object.get("value").and_then(Value::as_i64).unwrap_or(0);
    let target = object.get("target").and_then(Value::as_i64).unwrap_or(0);
    Some((current, target, object))
}

pub fn apply_advances(
    state: &mut PlayerState,
    advances: &[EquipMissionAdvance],
) -> Result<(), RuleError> {
    for advance in advances {
        let existing = saved_mission(state, &advance.mission_id);
        let (current, target, mut object) = match existing {
            Some((current, target, object)) => (current, target, object),
            None => (0, 0, Map::new()),
        };
        let next_value = current.max(advance.value.max(0));
        let next_target = if advance.target > 0 {
            target.max(advance.target)
        } else {
            target
        };
        if next_value == current && next_target == target && !object.is_empty() {
            continue;
        }
        object.insert("value".to_string(), json!(next_value));
        object.insert("target".to_string(), json!(next_target));
        state.set_value(
            &["equipment", "missions", advance.mission_id.as_str()],
            Value::Object(object),
        )?;
    }
    Ok(())
}

/// 为客户端可见的未解锁模组任务补齐初始进度，否则客户端找不到任务条目时不会设置本地描述文本。
pub fn seed_owned_missions(state: &mut PlayerState, package: &Package) -> Result<usize, RuleError> {
    let Some(rows) = state.object_rows(&["troop", "chars"]) else {
        return Ok(0);
    };
    let index = mission_index(package);
    let mut visible = vec![false; index.defs.len()];
    for (_, row) in rows {
        let Some(owner) = row.get_str("charId") else { continue };
        let Some(indices) = index.by_owner.get(owner.as_ref()) else { continue };
        let phase = row.get_i64("evolvePhase").unwrap_or(0);
        let templates = row.member("tmpl");
        for &i in indices {
            let def = &index.defs[i];
            if visible[i] || phase < def.show_phase {
                continue;
            }
            // 只有本体形态缺项时才读顶层装备，显式的非对象形态仍视为无效。
            let template = templates.as_ref().and_then(|map| map.member(&def.char_id));
            let profile = match template.as_ref() {
                Some(profile) if profile.is_object() => profile,
                None if def.char_id == owner => &row,
                _ => continue,
            };
            let unlocked = profile.member("equip").is_some_and(|equips| {
                equips.member(&def.equip_id).and_then(|entry| entry.get_i64("locked")) == Some(0)
            });
            visible[i] = !unlocked;
        }
    }

    let mut advances = Vec::new();
    for (def, visible) in index.defs.iter().zip(visible) {
        if !visible {
            continue;
        }
        let target = target_of(&def.template, &def.params);
        if target <= 0 {
            continue;
        }
        let current = state
            .get_i64(&["equipment", "missions", def.id.as_str(), "value"])
            .unwrap_or(0);
        let saved_target = state
            .get_i64(&["equipment", "missions", def.id.as_str(), "target"])
            .unwrap_or(0);
        if state.contains(&["equipment", "missions", def.id.as_str()]) && saved_target >= target {
            continue;
        }
        advances.push(EquipMissionAdvance {
            mission_id: def.id.clone(),
            value: current,
            target,
        });
    }
    advances.sort_by(|left, right| left.mission_id.cmp(&right.mission_id));
    let count = advances.len();
    apply_advances(state, &advances)?;
    Ok(count)
}

fn mission_finished(state: &mut PlayerState, mission_id: &str, target: i64) -> bool {
    match saved_mission(state, mission_id) {
        Some((value, saved_target, _)) => {
            let target = saved_target.max(target);
            target > 0 && value >= target
        }
        None => false,
    }
}

// 官服存档不保留已解锁模组的任务，不能在同步或战斗时重新补入。
fn equip_unlocked(state: &mut PlayerState, inst: i64, equip_id: &str) -> bool {
    let inst_text = inst.to_string();
    if state.get_i64(&[
        "troop",
        "chars",
        inst_text.as_str(),
        "equip",
        equip_id,
        "locked",
    ]) == Some(0)
    {
        return true;
    }
    let Some(templates) = state.object_keys(&["troop", "chars", inst_text.as_str(), "tmpl"]) else {
        return false;
    };
    for template in templates {
        if state.get_i64(&[
            "troop",
            "chars",
            inst_text.as_str(),
            "tmpl",
            template.as_str(),
            "equip",
            equip_id,
            "locked",
        ]) == Some(0)
        {
            return true;
        }
    }
    false
}

pub fn record_battle_progress(
    state: &mut PlayerState,
    package: &Package,
    input: &EquipBattleInput<'_>,
) -> Result<Vec<EquipMissionAdvance>, RuleError> {
    if input.complete_state < 2 {
        return Ok(Vec::new());
    }
    let index = mission_index(package);
    let ctx = BattleCtx::build(state, package, input);
    if ctx.inst_by_char.is_empty() {
        return Ok(Vec::new());
    }
    let stats = StatView::parse(input.stats, &ctx.inst_by_char);
    let mut advances: Vec<EquipMissionAdvance> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    // 按 charId 排序，避免依赖 HashSet 的迭代顺序。
    let mut own_members: Vec<_> = ctx.inst_by_char.iter().collect();
    own_members.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
    for (char_id, inst) in own_members {
        // 战报的逐干员计数不区分同形态自有和助战实例。
        if ctx.assist_char.as_ref() == Some(char_id) {
            continue;
        }
        let Some(indices) = index.by_char.get(char_id) else {
            continue;
        };
        for idx in indices {
            let def = &index.defs[*idx];
            if def.char_id != *char_id {
                continue;
            }
            if seen.contains(&def.id) {
                continue;
            }
            let kind = kind_of(def.template.as_str());
            let target = target_of(def.template.as_str(), &def.params);
            if target <= 0 {
                continue;
            }
            if mission_finished(state, &def.id, target) {
                continue;
            }
            if equip_unlocked(state, *inst, &def.equip_id) {
                continue;
            }
            let Some(advance) = advance_for(package, def, &ctx, &stats) else {
                continue;
            };
            let existing = saved_mission(state, &def.id);
            let current = existing.as_ref().map(|(value, _, _)| *value).unwrap_or(0);
            let saved_target = existing.as_ref().map(|(_, target, _)| *target).unwrap_or(0);
            let target = saved_target.max(target);
            let next = match (kind, advance) {
                (Kind::Sum, Advance::Sum(delta)) => {
                    if delta <= 0 {
                        continue;
                    }
                    current.saturating_add(delta).min(target)
                }
                (Kind::Sum, Advance::Hit) => continue,
                (_, Advance::Sum(_)) => continue,
                (Kind::Once, Advance::Hit) => target,
                (Kind::Field, Advance::Hit) => current.saturating_add(1),
            };
            if next <= current {
                continue;
            }
            seen.insert(def.id.clone());
            advances.push(EquipMissionAdvance {
                mission_id: def.id.clone(),
                value: next,
                target,
            });
        }
    }
    apply_advances(state, &advances)?;
    Ok(advances)
}
