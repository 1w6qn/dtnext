use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use dtnext_rules_core::medal::param_num;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{
    char_profession, CHARACTER_TABLE, CHARS_CONTAINER as CHARACTERS_CONTAINER, CHAR_PATCH_TABLE,
    PATCH_CHARS_CONTAINER, PATCH_INFOS_CONTAINER,
};
use dtnext_rules_core::tables::UNIEQUIP_TABLE;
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
    kind: Kind,
    target: i64,
}

#[derive(Default)]
struct MissionIndex {
    defs: Vec<MissionDef>,
    by_char: HashMap<String, Vec<usize>>,
    by_owner: HashMap<String, Vec<usize>>,
}

fn mission_index(package: &Package) -> Arc<MissionIndex> {
    package.cached_projection(|| {
        let mut index = MissionIndex::default();
        for id in package.keys(UNIEQUIP_TABLE, MISSION_CONTAINER).unwrap_or_default() {
            let Some(rec) = package.record(UNIEQUIP_TABLE, MISSION_CONTAINER, &id) else { continue };
            let Some(template) = rec.nonempty_str("Template") else { continue };
            let equip_id = rec.str("UniEquipId").unwrap_or_default();
            let Some(equip) = package.record(UNIEQUIP_TABLE, EQUIP_CONTAINER, equip_id) else { continue };
            let Some(owner) = equip.nonempty_str("CharId") else { continue };
            let char_id = equip.nonempty_str("TmplId").unwrap_or(owner);
            let params = str_list(&rec, "ParamList");
            let (kind, target) = mission_goal(template, &params);
            let slot = index.defs.len();
            index.by_owner.entry(owner.to_owned()).or_default().push(slot);
            index.by_char.entry(char_id.to_owned()).or_default().push(slot);
            index.defs.push(MissionDef {
                id,
                template: template.to_owned(),
                params,
                equip_id: equip_id.to_owned(),
                char_id: char_id.to_owned(),
                show_phase: equip.i64("ShowEvolvePhase").unwrap_or(2),
                kind,
                target,
            });
        }
        index
    })
}

fn param_text(params: &[String], index: usize) -> &str {
    params.get(index).map_or("", String::as_str)
}

fn split_list(text: &str) -> impl Iterator<Item = &str> {
    text.split(';').map(str::trim).filter(|s| !s.is_empty())
}

// EquipmentBattleCharKilled 的干员与召唤物清单还支持逗号。
fn split_ids(text: &str) -> impl Iterator<Item = &str> {
    text.split([';', ',']).map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Default)]
struct Damage {
    total: Option<i64>,
    by_type: Vec<i64>,
    elements: Vec<i64>,
    bursts: Vec<i64>,
}

impl Damage {
    fn amount(&self, element: i64) -> Option<i64> {
        match element {
            0 => self.total,
            _ => self.elements.get(usize::try_from(element).ok()? - 1).copied(),
        }
    }

    fn typed(&self, kind: i64) -> Option<i64> {
        self.by_type.get(usize::try_from(kind).ok()?).copied()
    }

    fn burst(&self, element: i64) -> Option<i64> {
        self.bursts.get(usize::try_from(element).ok()?.checked_sub(1)?).copied()
    }

    // BattleStats._GetCharCommonLogList 的编队元数据后依次为伤害、爆发和分类型伤害。
    fn fill_packed(&mut self, row: &[Value]) {
        if let Some((total, elements)) = row.get(4).and_then(Value::as_array).and_then(|v| v.split_first()) {
            self.total.get_or_insert_with(|| damage_i64(total));
            if self.elements.is_empty() {
                self.elements.extend(elements.iter().map(damage_i64));
            }
        }
        if self.bursts.is_empty() {
            self.bursts.extend(row.get(5).into_iter().flat_map(JsonValueExt::array_items).map(number_i64));
        }
        if self.by_type.is_empty() {
            self.by_type.extend(row.get(6).into_iter().flat_map(JsonValueExt::array_items).map(damage_i64));
        }
    }
}

#[derive(Default)]
struct StatView {
    damage: HashMap<String, Damage>,
    skill_casts: HashMap<String, HashMap<String, i64>>,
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

fn number_i64(value: &Value) -> i64 {
    match value {
        Value::Number(number) => number.as_i64()
            .or_else(|| number.as_f64().map(|value| value.ceil() as i64)).unwrap_or(0),
        Value::String(text) => text.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

fn damage_i64(value: &Value) -> i64 {
    // 客户端累计 HP/EP 变动，输出总伤害可能以负值记录。
    value.as_f64().or_else(|| value.as_str()?.trim().parse().ok())
        .filter(|value| value.is_finite()).map_or(0, |value| value.abs().ceil() as i64)
}

fn add_count(counts: &mut HashMap<String, i64>, id: &str, value: i64) {
    let count = counts.entry(id.to_owned()).or_default();
    *count = count.saturating_add(value);
}

impl StatView {
    fn parse(stats: &Value, inst_by_char: &HashMap<String, i64>) -> Self {
        let mut view = StatView::default();
        for (id, entry) in stats["charAdvancedStats"].object_entries() {
            view.damage.insert(id.clone(), Damage {
                total: entry.get("outputDamageTotal").map(damage_i64),
                by_type: entry["outputDamageByTypeTotal"].array_items().map(damage_i64).collect(),
                elements: entry["outputElementDamageTotal"].array_items().map(damage_i64).collect(),
                bursts: entry["outputEpBreakCnt"].array_items().map(number_i64).collect(),
            });
        }
        for row in stats["charStats"].array_items() {
            view.has_char_stats = true;
            let key = &row["Key"];
            let Some(id) = key.field_str("charId") else { continue };
            let value = number_i64(&row["Value"]).max(0);
            let counts = match key["counterType"].str_or_empty() {
                "SPAWN" => {
                    if value > 0 && id.starts_with("char_") && view.first_deployed.is_none() {
                        view.first_deployed = Some(id.to_owned());
                    }
                    &mut view.deploy
                }
                "DEAD" => &mut view.dead,
                "WITHDRAW" => &mut view.withdrawn,
                _ => continue,
            };
            add_count(counts, id, value);
        }
        for row in stats["skillTrigStats"].array_items() {
            view.has_skill_stats = true;
            let key = &row["Key"];
            let Some(id) = key.field_str("charId") else { continue };
            let Some(skill) = key.field_str("skillId") else { continue };
            let counts = view.skill_casts.entry(id.to_owned()).or_default();
            add_count(counts, skill, number_i64(&row["Value"]).max(0));
        }
        for (name, value) in stats["extraBattleInfo"].object_entries() {
            view.has_extra = true;
            let value = number_i64(value);
            if let Some(id) = name.strip_prefix("OUTPUT_DAMAGE_TOTAL,") {
                view.damage.entry(id.to_owned()).or_default().total = Some(value.saturating_neg().max(0));
            } else if value > 0 {
                view.extra.insert(name.clone(), value);
            }
        }
        if let Some(rows) = stats.field_object("charList") {
            for (id, inst) in inst_by_char {
                if let Some(row) = rows.field_array(&inst.to_string()) {
                    view.damage.entry(id.clone()).or_default().fill_packed(row);
                }
            }
        }
        view
    }

    fn damage_sum(&self, ids: &str) -> Option<i64> {
        split_ids(ids).filter_map(|id| self.damage.get(id)?.total).reduce(i64::saturating_add)
    }

    fn skill_casts(&self, char_id: &str, skills: &str) -> Option<i64> {
        let counts = self.skill_casts.get(char_id);
        self.has_skill_stats.then(|| split_list(skills)
            .filter_map(|id| counts?.get(id).copied()).fold(0, i64::saturating_add))
    }

    fn deploy_sum(&self, ids: &str) -> Option<i64> {
        let mut ids = split_list(ids).peekable();
        if (!self.has_char_stats && !self.has_extra) || ids.peek().is_none() {
            return None;
        }
        Some(ids.fold(0i64, |total, id| {
            let manual = self.deploy.get(id).copied().unwrap_or(0);
            let automatic = self.extra.get(&format!("SPAWN,{id}")).copied().unwrap_or(0);
            total.saturating_add(manual).saturating_add(automatic)
        }))
    }

    fn extra_sum(&self, spec: &str) -> Option<i64> {
        let patterns: Vec<Vec<&str>> = split_list(spec)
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

    fn kill_sum(&self, ids: &str) -> Option<i64> {
        split_ids(ids).try_fold(0i64, |total, id| Some(total.saturating_add(self.kill_count(id)?)))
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
        for slot in input.squad["slots"].array_items() {
            let Some(inst) = slot.field_i64("charInstId").filter(|&id| id > 0) else { continue };
            ctx.member_count += 1;
            let inst_text = inst.to_string();
            let Some(char_id) = state.get_str(&["troop", "chars", &inst_text, "charId"]) else {
                ctx.has_unresolved_member = true;
                continue;
            };
            // 编队 currentTmpl 记录开战时的职业，不能从结算时角色页的选择反推。
            let selected = slot.field_str("currentTmpl")
                .filter(|id| !id.is_empty())
                .unwrap_or(&char_id);
            if selected != char_id {
                let templates = package.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, &char_id)
                    .and_then(|patch| patch.list("TmplIds"));
                let allowed = dtnext_data::record::strings(templates).any(|id| id == selected);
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
        .or_else(|| package.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, char_id))
        .and_then(|rec| rec.i64(field))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sum,
    Field,
    Once,
}

fn mission_goal(template: &str, params: &[String]) -> (Kind, i64) {
    let (kind, index) = match template {
        "EquipmentDeployTotal" => (Kind::Sum, 0),
        "EquipmentDamageTotal" | "EquipmentDamageTotalWithToken" | "EquipmentDamageTypeTotal"
        | "EquipmentElementBurst" | "EquipmentCharKilled" => (Kind::Sum, 1),
        "EquipmentSkillCast" | "EquipmentEventTotal" => (Kind::Sum, 2),
        "EquipmentBattleCharDamage" | "EquipmentBattleCharKilled" | "EquipmentSkillCastBattle"
        | "EquipmentDeployStage" | "EquipmentEventBattleMore" | "EquipmentSquadProStage"
        | "EquipmentSquadStarStage" | "EquipmentDeployCharAndKillCnt" | "EquipmentDeployCharOrder" => (Kind::Field, 0),
        _ => return (Kind::Once, 1),
    };
    (kind, param_num(params, index, 1).max(1))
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
        let banned: HashSet<_> = split_list(spec).collect();
        if banned.is_empty() {
            return Some(true);
        }
        for id in ctx.other_char_ids(char_id)? {
            if banned.contains(char_profession(package, id)?.as_str()) {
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
    let mut constraints = Vec::new();
    for group in split_list(spec) {
        let (max_raw, constraint) = match group.split_once(',') {
            Some((max, constraint)) => (max.trim(), constraint.trim()),
            None => (group, ""),
        };
        if let Ok(max) = max_raw.parse::<i64>() {
            max_others = Some(max_others.map_or(max, |current| current.max(max)));
        }
        if !constraint.is_empty() {
            constraints.push(constraint);
        }
    }
    if max_others.is_some_and(|max| ctx.other_members(char_id) as i64 > max) {
        return Some(false);
    }
    if constraints.is_empty() {
        return Some(true);
    }
    let others = ctx.other_char_ids(char_id)?;
    for id in others {
        let mut allowed = false;
        for &constraint in &constraints {
            let hit = match constraint {
                "MELEE" => char_attr(package, id, "Position")? == POSITION_MELEE,
                "RANGED" => char_attr(package, id, "Position")? == POSITION_RANGED,
                _ => match constraint.parse::<i64>() {
                    Ok(star) => char_attr(package, id, "Rarity")? + 1 == star,
                    Err(_) => char_profession(package, id)? == constraint,
                },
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

fn next_progress(
    package: &Package,
    def: &MissionDef,
    ctx: &BattleCtx,
    stats: &StatView,
    current: i64,
    target: i64,
) -> Option<i64> {
    let template = def.template.as_str();
    let id = def.char_id.as_str();
    let text = |index| param_text(&def.params, index);
    let num = |index, default| param_num(&def.params, index, default);
    let damage = stats.damage.get(id);
    if def.kind == Kind::Sum {
        let delta = match template {
            "EquipmentDamageTotal" => damage?.amount(num(2, 0))?,
            "EquipmentDamageTotalWithToken" if split_ids(text(0)).next().is_none() => stats.damage.get(text(2))?.total?,
            "EquipmentDamageTotalWithToken" => stats.damage_sum(text(0))?,
            "EquipmentDamageTypeTotal" => damage?.typed(num(2, 0))?,
            "EquipmentElementBurst" => damage?.burst(num(2, 0))?,
            "EquipmentSkillCast" => stats.skill_casts(id, text(1))?,
            "EquipmentDeployTotal" => stats.deploy_sum(text(1))?,
            "EquipmentCharKilled" => stats.kill_sum(text(0))?,
            "EquipmentEventTotal" => stats.extra_sum(text(1))?,
            _ => return None,
        };
        return (delta > 0).then(|| current.saturating_add(delta).min(target));
    }

    if def.kind == Kind::Once {
        let stage = text(1);
        let matches = if stage.contains(';') {
            split_list(stage).any(|id| id == ctx.stage_id)
        } else {
            stage.is_empty() || stage == ctx.stage_id
        };
        if ctx.complete_state < 3 || !matches {
            return None;
        }
    }
    let deploy = stats.deploy.get(id).copied().unwrap_or(0);
    let require_deploy = match template {
        "EquipmentEventStageMore" => !fall_down_event(text(3)),
        "EquipmentEventBattleMore" => !fall_down_event(text(2)),
        "EquipmentDeployCharAndKillCnt" | "EquipmentDeployCharOrder" => false,
        _ => true,
    };
    if require_deploy && deploy == 0 {
        return None;
    }
    let first = stats.first_deployed.as_deref() == Some(id);
    let hit = match template {
        "EquipmentBattleCharDamage" => stats.damage_sum(text(1))? >= num(2, 0),
        "EquipmentBattleCharKilled" => stats.kill_sum(text(1))? >= num(2, 0),
        "EquipmentSkillCastBattle" => stats.skill_casts(text(3), text(1))? >= num(2, 0),
        "EquipmentDeployStage" => stats.deploy_sum(text(2))? >= num(1, 1),
        "EquipmentEventBattleMore" => stats.extra_sum(text(2))? >= num(3, 1),
        "EquipmentSquadProStage" | "EquipmentSquadStarStage" => {
            squad_rule_hit(package, template, &def.params, id, ctx, 2)?
        }
        "EquipmentDeployCharAndKillCnt" => {
            stats.has_char_stats && deploy >= num(1, 1) && stats.kill_count(id)? >= num(4, 0)
        }
        "EquipmentDeployCharOrder" => num(1, 0) == 1 && first,
        "EquipmentDeployOneNoEvac" => {
            num(3, 0) == 1 && first && stats.dead.get(id).copied().unwrap_or(0) == 0
                && stats.withdrawn.get(id).copied().unwrap_or(0) == 0
        }
        "EquipmentSquadPro" | "EquipmentSquadPos" | "EquipmentSquadStar"
        | "EquipmentSquadNum" | "EquipmentSquadProEx" => {
            squad_rule_hit(package, template, &def.params, id, ctx, 3)?
        }
        "EquipmentSquadNoAnyDead" => !stats.dead.iter().any(|(id, count)| id.starts_with("char_") && *count > 0),
        "EquipmentCharKilledStage" => stats.kill_sum(text(2))? >= num(3, 1),
        "EquipmentEventStageMore" => stats.extra_sum(text(3))? >= num(4, 1),
        "EquipmentEventStageKill" => stats.kill_count(id)? >= num(3, 1) && stats.extra_sum(text(4))? >= num(5, 1),
        "EquipmentSkillCastStage" => stats.skill_casts(id, text(2))? >= num(3, 1),
        "EquipmentDamageStage" => damage?.amount(num(4, 0))? >= num(3, 0),
        "EquipmentDamageTypeStage" => damage?.typed(num(4, 0))? >= num(3, 0),
        "EquipmentElementBurstStage" => damage?.burst(num(4, 0))? >= num(3, 1),
        "EquipmentStageDeployCntAndSpec" => {
            let others = stats.deploy.iter()
                .filter(|(char_id, count)| **count > 0 && char_id.starts_with("char_") && char_id.as_str() != id)
                .count() as i64;
            others <= num(3, 0)
        }
        _ => false,
    };
    hit.then(|| if def.kind == Kind::Once { target } else { current.saturating_add(1) })
}

fn saved_mission(state: &mut PlayerState, id: &str) -> (i64, i64, Map<String, Value>) {
    let Some(Value::Object(object)) = state.get(&["equipment", "missions", id]) else {
        return Default::default();
    };
    let current = object.field_i64("value").unwrap_or(0);
    let target = object.field_i64("target").unwrap_or(0);
    (current, target, object)
}

pub fn apply_advances(state: &mut PlayerState, advances: &[EquipMissionAdvance]) -> RuleResult {
    for advance in advances {
        let (current, target, mut object) = saved_mission(state, &advance.mission_id);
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
pub fn seed_owned_missions(state: &mut PlayerState, package: &Package) -> RuleResult<usize> {
    let rows = some_or!(state.object_rows(&["troop", "chars"]), return Ok(0));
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
            visible[i] = !profile_unlocked(profile, &def.equip_id);
        }
    }

    let mut advances = Vec::new();
    for (def, visible) in index.defs.iter().zip(visible) {
        if !visible {
            continue;
        }
        let target = def.target;
        let current = state.get_i64_or_zero(&["equipment", "missions", def.id.as_str(), "value"]);
        let saved_target = state.get_i64_or_zero(&["equipment", "missions", def.id.as_str(), "target"]);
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

fn profile_unlocked(profile: &dtnext_state::ObjectRow<'_>, equip_id: &str) -> bool {
    profile.member("equip").and_then(|equips| equips.member(equip_id)?.get_i64("locked")) == Some(0)
}

// 官服存档不保留已解锁模组的任务，不能在同步或战斗时重新补入。
fn equip_unlocked(state: &mut PlayerState, inst: i64, equip_id: &str) -> bool {
    let inst = inst.to_string();
    state.object_row(&["troop", "chars", &inst]).is_some_and(|profile| profile_unlocked(&profile, equip_id))
        || state.object_rows(&["troop", "chars", &inst, "tmpl"])
            .is_some_and(|mut templates| templates.any(|(_, profile)| profile_unlocked(&profile, equip_id)))
}

pub fn record_battle_progress(
    state: &mut PlayerState,
    package: &Package,
    input: &EquipBattleInput<'_>,
) -> RuleResult<Vec<EquipMissionAdvance>> {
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
    let mut own_members: Vec<_> = ctx.inst_by_char.iter().collect();
    own_members.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
    for (char_id, inst) in own_members {
        // 战报的逐干员计数不区分同形态自有和助战实例。
        if ctx.assist_char.as_ref() == Some(char_id) {
            continue;
        }
        let indices = some_or!(index.by_char.get(char_id), continue);
        for idx in indices {
            let def = &index.defs[*idx];
            if seen.contains(&def.id) {
                continue;
            }
            let (current, saved_target, _) = saved_mission(state, &def.id);
            let target = saved_target.max(def.target);
            if current >= target || equip_unlocked(state, *inst, &def.equip_id) {
                continue;
            }
            let next = some_or!(next_progress(package, def, &ctx, &stats, current, target), continue);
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
