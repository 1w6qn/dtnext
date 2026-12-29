use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::battle_stats::{char_counter, enemy_fell, nonnegative_stat};
use dtnext_rules_core::character::{char_row, character_rarity, record_profession, ProfileRow};
use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use dtnext_state::ObjectRow;
use super::mission::progress::operator_profiles;

const MISSION_CONTAINER: &str = "MissionList";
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
    pub runs: i64,
    pub squad: &'a Value,
    /// 助战干员的战斗形态 ID。助战独立于开战编队的自有槽位。
    pub assist_char: Option<&'a str>,
    pub stats: &'a Value,
}

struct MissionDef {
    id: String,
    equip_id: String,
    owner: String,
    show_grade: (i64, i64),
    goal: MissionGoal,
}

impl MissionDef {
    fn active(&self, row: ObjectRow<'_>, profile: &ProfileRow<'_>) -> bool {
        let grade = (row.get_i64_or_zero("evolvePhase"), row.get_i64_or_zero("level"));
        grade >= self.show_grade
            && self.owner == profile.base_id.as_ref()
            && profile.data.member("equip")
                .and_then(|equips| equips.member(&self.equip_id))
                .is_none_or(|equip| {
                    equip.get_i64("locked") != Some(0) && equip.get_bool("locked") != Some(false)
                })
    }
}

#[derive(Default)]
struct MissionIndex {
    defs: Vec<MissionDef>,
    by_char: HashMap<String, Vec<usize>>,
}

fn mission_index(package: &Package) -> RuleResult<Arc<MissionIndex>> {
    package.cached_projection(|| -> RuleResult<Arc<MissionIndex>> {
        let mut index = MissionIndex::default();
        let ids = package.keys(UNIEQUIP_TABLE, MISSION_CONTAINER).or_internal("缺少模组任务清单")?;
        for id in ids {
            let rec = package.record(UNIEQUIP_TABLE, MISSION_CONTAINER, &id).or_internal("模组任务记录无效")?;
            let template = rec.nonempty_str("Template").or_internal("模组任务缺少模板")?;
            let equip_id = rec.require_str("UniEquipId")?;
            let equip = package.equipment(equip_id).or_internal("模组任务缺少对应模组")?;
            let owner = equip.nonempty_str("CharId").or_internal("模组缺少所属干员")?;
            let char_id = equip.nonempty_str("TmplId").unwrap_or(owner);
            let list = rec.list("ParamList").or_internal("模组任务缺少参数")?;
            let params = (0..list.len())
                .map(|i| list.str(i))
                .collect::<Option<Vec<_>>>().or_internal("模组任务参数无效")?;
            let goal = MissionGoal::parse(template, &params)
                .ok_or_else(|| RuleError::internal(format!("模组任务 {id} 的 {template} 参数无效")))?;
            let slot = index.defs.len();
            index.by_char.entry(char_id.to_owned()).or_default().push(slot);
            index.defs.push(MissionDef {
                id,
                equip_id: equip_id.to_owned(),
                owner: owner.to_owned(),
                show_grade: (equip.require_enum_value("ShowEvolvePhase")?, equip.require_i64("ShowLevel")?),
                goal,
            });
        }
        Ok(Arc::new(index))
    }).as_ref().clone()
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
    fn parse(stats: &Value, inst_by_char: &BTreeMap<String, i64>) -> Self {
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
            let counts = match char_counter(key).unwrap_or_default() {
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
        // 客户端可同时上报两种计数。逐敌人补齐缺项，保留显式的零值。
        for row in stats["enemyStats"].array_items() {
            let key = &row["Key"];
            if !enemy_fell(key) {
                continue;
            }
            let Some(id) = key.field_str("enemyId") else { continue };
            let name = format!("SIMPLE,{id},fall_down");
            if stats["extraBattleInfo"].get(&name).is_none() {
                let Some(count) = nonnegative_stat(&row["Value"]) else { continue };
                view.has_extra = true;
                add_count(&mut view.extra, &name, count);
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

struct BattleCtx {
    stage_id: String,
    complete_state: i64,
    runs: i64,
    assist_char: Option<String>,
    /// 编队槽位数，含助战。
    member_count: usize,
    has_unresolved_member: bool,
    inst_by_char: BTreeMap<String, i64>,
}

impl BattleCtx {
    fn build(state: &mut PlayerState, package: &Package, input: &EquipBattleInput<'_>) -> Self {
        let mut ctx = BattleCtx {
            stage_id: input.stage_id.to_string(),
            complete_state: input.complete_state,
            runs: input.runs,
            assist_char: None,
            member_count: 0,
            has_unresolved_member: false,
            inst_by_char: BTreeMap::new(),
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
                let templates = package.patch_info(&char_id)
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

    fn other_char_ids<'a>(&'a self, char_id: &'a str) -> Option<impl Iterator<Item = &'a str>> {
        if self.has_unresolved_member {
            return None;
        }
        Some(
            self.inst_by_char
                .keys()
                .map(String::as_str)
                .filter(move |id| *id != char_id)
                .chain(self.assist_char.as_deref()),
        )
    }
}

enum Counter {
    Damage(i64),
    DamageSum(String),
    DamageType(i64),
    Bursts(i64),
    SkillCasts { caster: Option<String>, skills: String },
    Deployments(String),
    Kills(String),
    Events(String),
}

impl Counter {
    fn value(&self, stats: &StatView, id: &str) -> Option<i64> {
        match self {
            Self::Damage(element) => stats.damage.get(id)?.amount(*element),
            Self::DamageSum(ids) => stats.damage_sum(ids),
            Self::DamageType(kind) => stats.damage.get(id)?.typed(*kind),
            Self::Bursts(element) => stats.damage.get(id)?.burst(*element),
            Self::SkillCasts { caster, skills } => stats.skill_casts(caster.as_deref().unwrap_or(id), skills),
            Self::Deployments(ids) => stats.deploy_sum(ids),
            Self::Kills(ids) => stats.kill_sum(ids),
            Self::Events(spec) => stats.extra_sum(spec),
        }
    }
}

enum Condition {
    AtLeast(Counter, i64),
    DeployAndKill { deployments: i64, kills: i64 },
    FirstDeployed { order: i64, stay: bool },
    KillAndEvent { kills: i64, spec: String, events: i64 },
    MaxOthersDeployed(i64),
    NoDeaths,
    MaxOthers(i64),
    ExcludeProfessions(Vec<String>),
    AllowOthers { max: i64, constraints: Vec<String> },
}

impl Condition {
    // 多组「上限,约束」取最大人数上限，逐人匹配约束并集。
    fn allowed_squad(spec: &str) -> Option<Self> {
        let mut limit = None;
        let mut constraints = Vec::new();
        for group in split_list(spec) {
            let (max, constraint) = group.split_once(',')?;
            limit = limit.max(Some(max.trim().parse::<i64>().ok()?));
            let constraint = constraint.trim();
            if constraint.is_empty() {
                return None;
            }
            constraints.push(constraint.to_owned());
        }
        Some(Self::AllowOthers { max: limit?, constraints })
    }

    fn matches(&self, package: &Package, ctx: &BattleCtx, stats: &StatView, id: &str) -> Option<bool> {
        let deployed = stats.deploy.get(id).copied().unwrap_or(0);
        // 坠落任务仅要求编入干员，部署次数与顺序由各自的条件判定。
        let needs_deploy = match self {
            Self::AtLeast(Counter::Events(spec), _) => {
                !(spec.starts_with("SIMPLE,") && spec.ends_with(",fall_down"))
            }
            Self::DeployAndKill { .. } | Self::FirstDeployed { .. } => false,
            _ => true,
        };
        if needs_deploy && deployed == 0 {
            return Some(false);
        }
        Some(match self {
            Self::AtLeast(counter, need) => counter.value(stats, id)? >= *need,
            Self::DeployAndKill { deployments, kills } => {
                stats.has_char_stats && deployed >= *deployments && stats.kill_count(id)? >= *kills
            }
            Self::FirstDeployed { order, stay } => {
                *order == 1 && stats.first_deployed.as_deref() == Some(id)
                    && (!*stay || stats.dead.get(id).copied().unwrap_or(0) == 0
                        && stats.withdrawn.get(id).copied().unwrap_or(0) == 0)
            }
            Self::KillAndEvent { kills, spec, events } => {
                stats.kill_count(id)? >= *kills && stats.extra_sum(spec)? >= *events
            }
            Self::MaxOthersDeployed(max) => {
                let others = stats.deploy.iter()
                    .filter(|(other, count)| **count > 0 && other.starts_with("char_") && other.as_str() != id)
                    .count() as i64;
                others <= *max
            }
            Self::NoDeaths => !stats.dead.iter().any(|(id, count)| id.starts_with("char_") && *count > 0),
            Self::MaxOthers(max) => ctx.other_members(id) as i64 <= *max,
            Self::ExcludeProfessions(banned) => {
                for other in ctx.other_char_ids(id)? {
                    let profession = record_profession(package, &package.character_or_patch(other)?)?;
                    if banned.iter().any(|name| name == profession) {
                        return Some(false);
                    }
                }
                true
            }
            Self::AllowOthers { max, constraints } => {
                if ctx.other_members(id) as i64 > *max {
                    return Some(false);
                }
                for other in ctx.other_char_ids(id)? {
                    let row = package.character_or_patch(other)?;
                    let mut allowed = false;
                    for constraint in constraints {
                        allowed = match constraint.as_str() {
                            "MELEE" => row.i64("Position")? == POSITION_MELEE,
                            "RANGED" => row.i64("Position")? == POSITION_RANGED,
                            _ => match constraint.parse::<i64>() {
                                Ok(star) => character_rarity(&row)? + 1 == star,
                                Err(_) => record_profession(package, &row)? == constraint,
                            },
                        };
                        if allowed {
                            break;
                        }
                    }
                    if !allowed {
                        return Some(false);
                    }
                }
                true
            }
        })
    }
}

enum MissionGoal {
    Total(i64, Counter),
    Battles(i64, Condition),
    Stage { rank: i64, stages: String, condition: Condition },
    Unsupported,
}

impl MissionGoal {
    fn parse(template: &str, params: &[&str]) -> Option<Self> {
        use Condition::*;
        use Counter::*;
        let text = |index: usize| params.get(index).map(|s| (*s).to_owned());
        let num = |index: usize| params.get(index)?.parse::<i64>().ok();
        let positive = |index| num(index).filter(|n| *n > 0);
        let total = |index, counter| Some(Self::Total(positive(index)?, counter));
        let battles = |condition| Some(Self::Battles(positive(0)?, condition));
        let stage = |condition| Some(Self::Stage {
            rank: positive(0)?, stages: text(1)?, condition,
        });
        match template {
            "EquipmentDeployTotal" => total(0, Deployments(text(1)?)),
            "EquipmentDamageTotal" => total(1, Damage(num(2)?)),
            "EquipmentDamageTotalWithToken" => {
                let ids = if split_ids(params.first()?).next().is_some() { 0 } else { 2 };
                total(1, DamageSum(text(ids)?))
            }
            "EquipmentDamageTypeTotal" => total(1, DamageType(num(2)?)),
            "EquipmentElementBurst" => total(1, Bursts(num(2)?)),
            "EquipmentCharKilled" => total(1, Kills(text(0)?)),
            "EquipmentSkillCast" => total(2, SkillCasts { caster: None, skills: text(1)? }),
            "EquipmentEventTotal" => total(2, Events(text(1)?)),

            "EquipmentBattleCharDamage" => battles(AtLeast(DamageSum(text(1)?), num(2)?)),
            "EquipmentBattleCharKilled" => battles(AtLeast(Kills(text(1)?), num(2)?)),
            "EquipmentSkillCastBattle" => battles(AtLeast(
                SkillCasts { caster: Some(text(3)?), skills: text(1)? }, num(2)?,
            )),
            "EquipmentDeployStage" => battles(AtLeast(Deployments(text(2)?), num(1)?)),
            "EquipmentEventBattleMore" => battles(AtLeast(Events(text(2)?), num(3)?)),
            "EquipmentSquadProStage" | "EquipmentSquadStarStage" => {
                battles(Condition::allowed_squad(params.get(2)?)?)
            }
            "EquipmentDeployCharAndKillCnt" => battles(DeployAndKill { deployments: num(1)?, kills: num(4)? }),
            "EquipmentDeployCharOrder" => battles(FirstDeployed { order: num(1)?, stay: false }),

            "EquipmentDeployOneNoEvac" => stage(FirstDeployed { order: num(3)?, stay: true }),
            "EquipmentSquadPro" | "EquipmentSquadPos" | "EquipmentSquadStar" => {
                stage(Condition::allowed_squad(params.get(3)?)?)
            }
            "EquipmentSquadNum" => stage(MaxOthers(params.get(3)?.trim().parse().ok()?)),
            "EquipmentSquadProEx" => {
                let banned: Vec<_> = split_list(params.get(3)?).map(str::to_owned).collect();
                if banned.is_empty() { return None; }
                stage(ExcludeProfessions(banned))
            }
            "EquipmentSquadNoAnyDead" => stage(NoDeaths),
            "EquipmentCharKilledStage" => stage(AtLeast(Kills(text(2)?), num(3)?)),
            "EquipmentEventStageMore" => stage(AtLeast(Events(text(3)?), num(4)?)),
            "EquipmentEventStageKill" => stage(KillAndEvent { kills: num(3)?, spec: text(4)?, events: num(5)? }),
            "EquipmentSkillCastStage" => stage(AtLeast(SkillCasts { caster: None, skills: text(2)? }, num(3)?)),
            "EquipmentDamageStage" => stage(AtLeast(Damage(num(4)?), num(3)?)),
            "EquipmentDamageTypeStage" => stage(AtLeast(DamageType(num(4)?), num(3)?)),
            "EquipmentElementBurstStage" => stage(AtLeast(Bursts(num(4)?), num(3)?)),
            "EquipmentStageDeployCntAndSpec" => stage(MaxOthersDeployed(num(3)?)),
            _ => Some(Self::Unsupported),
        }
    }

    fn target(&self) -> i64 {
        match self {
            Self::Total(target, _) | Self::Battles(target, _) => *target,
            Self::Stage { .. } | Self::Unsupported => 1,
        }
    }

    fn next_progress(
        &self, package: &Package, ctx: &BattleCtx, stats: &StatView, id: &str, current: i64, target: i64,
    ) -> Option<i64> {
        // 倍战折算通关场次。累计伤害、击杀等数值尚无按倍率结算的实测依据。
        let advance = |delta| current.saturating_add(delta).min(target);
        match self {
            Self::Total(_, counter) => {
                let delta = counter.value(stats, id)?;
                (delta > 0).then(|| advance(delta))
            }
            Self::Battles(_, condition) => {
                condition.matches(package, ctx, stats, id)?.then(|| advance(ctx.runs))
            }
            Self::Stage { rank, stages, condition } => {
                if ctx.complete_state < *rank
                    || !stages.is_empty() && !split_list(stages).any(|stage| stage == ctx.stage_id)
                {
                    return None;
                }
                condition.matches(package, ctx, stats, id)?.then_some(target)
            }
            Self::Unsupported => None,
        }
    }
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
    let index = mission_index(package)?;
    let mut visible = vec![false; index.defs.len()];
    for (_, row) in rows {
        for profile in operator_profiles(row) {
            let Some(indices) = index.by_char.get(profile.id()) else { continue };
            for &i in indices {
                let def = &index.defs[i];
                visible[i] |= def.active(row, &profile);
            }
        }
    }

    let mut advances = Vec::new();
    for (def, visible) in index.defs.iter().zip(visible) {
        if !visible {
            continue;
        }
        let target = def.goal.target();
        let saved_target = state.get_i64_or_zero(&["equipment", "missions", def.id.as_str(), "target"]);
        if saved_target >= target {
            continue;
        }
        advances.push(EquipMissionAdvance {
            mission_id: def.id.clone(),
            value: state.get_i64_or_zero(&["equipment", "missions", &def.id, "value"]),
            target,
        });
    }
    advances.sort_by(|left, right| left.mission_id.cmp(&right.mission_id));
    let count = advances.len();
    apply_advances(state, &advances)?;
    Ok(count)
}

pub fn record_battle_progress(
    state: &mut PlayerState,
    package: &Package,
    input: &EquipBattleInput<'_>,
) -> RuleResult<Vec<EquipMissionAdvance>> {
    if !rank_passed(input.complete_state) {
        return Ok(Vec::new());
    }
    let index = mission_index(package)?;
    let ctx = BattleCtx::build(state, package, input);
    if ctx.inst_by_char.is_empty() {
        return Ok(Vec::new());
    }
    let stats = StatView::parse(input.stats, &ctx.inst_by_char);
    let mut advances: Vec<EquipMissionAdvance> = Vec::new();
    for (char_id, inst) in &ctx.inst_by_char {
        // 战报的逐干员计数不区分同形态自有和助战实例。
        if ctx.assist_char.as_ref() == Some(char_id) {
            continue;
        }
        let indices = some_or!(index.by_char.get(char_id), continue);
        for idx in indices {
            let def = &index.defs[*idx];
            let (current, saved_target, _) = saved_mission(state, &def.id);
            let target = saved_target.max(def.goal.target());
            if current >= target || !char_row(state, *inst).is_some_and(|row| {
                ProfileRow::for_selection(row, char_id).is_some_and(|profile| def.active(row, &profile))
            }) {
                continue;
            }
            let Some(next) = def.goal.next_progress(package, &ctx, &stats, char_id, current, target) else {
                continue;
            };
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
