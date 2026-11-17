//! 模组（uniequip）解锁任务引擎：按战斗结算推进 `equipment.missions[missionId].{value,target}`。
//!
//! 数据（内容包第一权威）：
//! - `uniequip_table.MissionList` 978 条任务：`Template` + `ParamList` + `UniEquipId`；
//! - `uniequip_table.EquipDict.<equipId>` 的 `CharId` 绑定本体、`TmplId` 区分职业形态；
//! - 客户端 `Torappu.PlayerEquipment.missions: ListDict<string, PlayerEquipMission{value,target}>`
//!   （reference/client-src/Assembly-CSharp/Torappu/PlayerEquipment.cs、PlayerEquipMission.cs）
//!   与真实官服存档 `equipment: {}` 一致：只有发生进度事件才建条目，登录/同步不凭空播种。
//!
//! 语义：官方在战斗胜利结算里按战报统计推进（参考实现
//! D:/develop/DoctorateTs/app/game/modules/equipmentMission/equipmentMission.ts 是简化版：
//! 多个模板用「全队击杀代理 / 置满兜底 / 编队成员数」等近似，本模块按内容包 `Desc` 文案与
//! 客户端战报字段重写，冲突处以数据/客户端为准，差异见下方注释）。三类模板：
//! - SUM（累计型）：`value += 本场统计`，target 取模板参数阈值；超过目标不夹取；
//! - FIELD（场次型）：本场满足条件 `value += 1`，target = 要求的战斗场次（param[0]）；
//! - ONCE（一次性）：本场满足「指定关卡三星 + 干员上场 + 统计阈值」→ 直接完成（target = 1）。
//!
//! 覆盖率 30/32 模板、962/978 条任务；`EquipmentDeployCharOrder`（12 条，要求「第一位部署
//! 的干员是 X」）与 `EquipmentDeployOneNoEvac`（4 条，同样依赖部署顺序）需要逐干员部署顺序，
//! 客户端战报 `battleData.stats` 只有 `charStats` 计数（SPAWN/DEAD/WITHDRAW）与 `charList`
//! 私有嵌套结构（无公开字段语义证据），不伪造进度，保持不推进（见 `SKIPPED_TEMPLATES`）。
//!
//! 战斗统计来源（客户端 `battleData.stats`，见 DoctorateTs `data/battledata.json` 实测样本）：
//! - `totalDamage`：全队总伤害；
//! - `charAdvancedStats.<charId>.{outputDamageTotal, outputElementDamageTotal[], outputEpBreakCnt[]}`：
//!   逐干员伤害 / 按元素伤害 / 按元素爆发次数；
//! - `charStats[]`：`{Key:{charId,counterType},Value}`，counterType ∈ SPAWN/DEAD/WITHDRAW；
//! - `skillTrigStats[]`：`{Key:{charId,skillId},Value}` 技能施放次数；
//! - `extraBattleInfo{}`：复合键统计（如 `KILL_COUNT,char_4123_ela`、`DEATHDETAIL,<charId>,<id>`），
//!   本模块按「键名包含参数」求和（与 mission.rs 对同一字段的既有口径一致）；
//! - `enemyStats[]`：击杀类模板改读 `extraBattleInfo` 的 `KILL_COUNT,<charId>`（逐干员真实归因，
//!   比参考实现的「全队击杀代理」更贴近 `Desc` 文案「由非助战 X 累计歼灭 N」）。
//!
//! 缺字段降级：所需统计不存在（无 charStats / skillTrigStats / charAdvancedStats 对应字段）
//! 时本场**不推进**（fail-closed），不猜测、不置满。
//!
//! 写档只发生在「本场确实推进了某条未完成任务」时：不命中模板、干员不在场、模组任务已完成、
//! 干员未拥有（不在编队即不拥有）都不写条目。live 与 WAL 重放共用 `apply_advances`。
//!
//! 推送：参考实现推进后 push `equipmentMission`；本仓 battleFinish 响应契约没有 pushMessage
//! 字段（contracts/endpoints.json），故只落 delta，不新增推送（与 medalFinish 同口径）。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::RuleError;

const UNIEQUIP_TABLE: &str = "uniequip_table";
const MISSION_CONTAINER: &str = "MissionList";
const EQUIP_CONTAINER: &str = "EquipDict";
const CHARACTER_TABLE: &str = "character_table";
const CHARACTERS_CONTAINER: &str = "Characters";
/// 干员职业枚举（`character_table.Characters[].Profession` 原始值 → 枚举名）。
const PROFESSION_ENUM: &str = "enum__Torappu_ProfessionCategory";
/// 站位枚举：内容包 `Position` 是枚举原始值，客户端/数据实测 1 = MELEE、2 = RANGED。
const POSITION_MELEE: i64 = 1;
const POSITION_RANGED: i64 = 2;

/// 本场推进（live 直接写档；同一份数据进 WAL op 211，崩溃后重放）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquipMissionAdvance {
    pub mission_id: String,
    pub value: i64,
    pub target: i64,
}

/// 一场战斗的模组任务推进输入（battle.rs 从解密战报与 battleStart 凭证构造）。
pub struct EquipBattleInput<'a> {
    pub stage_id: &'a str,
    pub complete_state: i64,
    /// battleStart 凭证里的编队快照（`{slots:[{charInstId}]}`）。
    pub squad: &'a Value,
    /// 助战干员的 charInstId（若非助战）；助战干员不计入「非助战上场」。
    pub assist_inst: Option<&'a str>,
    /// 解密战报的 `battleData.stats`。
    pub stats: &'a Value,
}

// ---------------------------------------------------------------------------
// 静态表索引
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct MissionDef {
    id: String,
    template: String,
    params: Vec<String>,
    /// 所属模组（EquipDict 键）。
    equip_id: String,
    /// 战斗中的职业形态（EquipDict.TmplId，未设置时为 CharId）。
    char_id: String,
}

struct MissionIndex {
    /// 全部任务（内容包索引顺序，输出确定）。
    defs: Vec<MissionDef>,
    /// 干员 id → 该干员模组任务在 defs 里的下标。
    by_char: HashMap<String, Vec<usize>>,
}

static MISSION_INDEX: Mutex<Option<(usize, Arc<MissionIndex>)>> = Mutex::new(None);

fn str_list(rec: &dtnext_data::Record<'_>, name: &str) -> Vec<String> {
    let Some(list) = rec.list(name) else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|i| list.str(i))
        .map(str::to_string)
        .collect()
}

/// 取（或构建）模组任务索引：任务 id → 模板/参数/所属干员。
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
            let char_id = package
                .record(UNIEQUIP_TABLE, EQUIP_CONTAINER, &equip_id)
                .and_then(|equip| {
                    equip
                        .str("TmplId")
                        .filter(|id| !id.is_empty())
                        .or_else(|| equip.str("CharId"))
                        .map(str::to_string)
                })
                .unwrap_or_default();
            if char_id.is_empty() {
                continue;
            }
            let index = defs.len();
            by_char.entry(char_id.clone()).or_default().push(index);
            defs.push(MissionDef {
                id,
                template,
                params: str_list(&rec, "ParamList"),
                equip_id,
                char_id,
            });
        }
    }
    let index = Arc::new(MissionIndex { defs, by_char });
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

/// 分号分隔的 id/技能清单（去空白、丢空项）。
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

// ---------------------------------------------------------------------------
// 战报统计视图（防御式解析，缺字段 → 对应能力标记 false）
// ---------------------------------------------------------------------------

#[derive(Default)]
struct StatView {
    /// 逐干员总伤害（outputDamageTotal 向上取整，官方进度是整数）。
    char_damage: HashMap<String, i64>,
    /// 逐干员按元素伤害（outputElementDamageTotal 数组）。
    char_element_damage: HashMap<String, Vec<i64>>,
    /// 逐干员按元素爆发次数（outputEpBreakCnt 数组）。
    char_element_burst: HashMap<String, Vec<i64>>,
    /// (charId, skillId) → 技能施放次数。
    skill_casts: HashMap<(String, String), i64>,
    /// charId → SPAWN / DEAD 计数（WITHDRAW 不参与任何已实现模板）。
    deploy: HashMap<String, i64>,
    dead: HashMap<String, i64>,
    /// extraBattleInfo 的数值统计（复合键 → 计数）。
    extra: HashMap<String, i64>,
    /// 是否存在对应统计（区分「本场 0」与「无该字段」）。
    has_advanced: bool,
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

fn dims(value: Option<&Value>) -> Vec<i64> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().map(|item| number_i64(Some(item))).collect())
        .unwrap_or_default()
}

impl StatView {
    fn parse(stats: &Value) -> Self {
        let mut view = StatView::default();
        if let Some(advanced) = stats.get("charAdvancedStats").and_then(Value::as_object) {
            for (char_id, entry) in advanced {
                if let Some(entry) = entry.as_object() {
                    view.has_advanced = true;
                    let damage = number_i64(entry.get("outputDamageTotal"));
                    if damage > 0 {
                        view.char_damage.insert(char_id.clone(), damage);
                    }
                    let element = dims(entry.get("outputElementDamageTotal"));
                    if !element.is_empty() {
                        view.char_element_damage.insert(char_id.clone(), element);
                    }
                    let burst = dims(entry.get("outputEpBreakCnt"));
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
                    "SPAWN" => &mut view.deploy,
                    "DEAD" => &mut view.dead,
                    _ => continue,
                };
                *slot.entry(char_id.to_string()).or_insert(0) += value;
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
                *view
                    .skill_casts
                    .entry((char_id.to_string(), skill_id.to_string()))
                    .or_insert(0) += value;
            }
        }
        if let Some(info) = stats.get("extraBattleInfo").and_then(Value::as_object) {
            view.has_extra = !info.is_empty();
            for (name, value) in info {
                let value = number_i64(Some(value)).max(0);
                if value > 0 {
                    *view.extra.entry(name.clone()).or_insert(0) += value;
                }
            }
        }
        view
    }

    fn damage(&self, char_id: &str) -> Option<i64> {
        self.char_damage.get(char_id).copied()
    }

    fn damage_sum(&self, ids: &[String]) -> Option<i64> {
        if !self.has_advanced {
            return None;
        }
        Some(ids.iter().filter_map(|id| self.damage(id)).sum())
    }

    fn element_damage(&self, char_id: &str, index: usize) -> Option<i64> {
        self.char_element_damage
            .get(char_id)
            .and_then(|dims| dims.get(index).copied())
    }

    fn element_burst(&self, char_id: &str, index: usize) -> Option<i64> {
        self.char_element_burst
            .get(char_id)
            .and_then(|dims| dims.get(index).copied())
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
                .sum(),
        )
    }

    fn deploy_count(&self, char_id: &str) -> Option<i64> {
        if !self.has_char_stats {
            return None;
        }
        Some(self.deploy.get(char_id).copied().unwrap_or(0))
    }

    fn dead_count(&self, char_id: &str) -> Option<i64> {
        if !self.has_char_stats {
            return None;
        }
        Some(self.dead.get(char_id).copied().unwrap_or(0))
    }

    /// 复合键统计求和：键名包含 needle。缺统计字段返回 None（fail-closed）。
    fn extra_sum(&self, needle: &str) -> Option<i64> {
        if !self.has_extra || needle.is_empty() {
            return None;
        }
        Some(
            self.extra
                .iter()
                .filter(|(name, _)| name.contains(needle))
                .map(|(_, value)| *value)
                .sum(),
        )
    }

    /// 逐干员击杀数：`extraBattleInfo` 的 `KILL_COUNT,<charId>` 复合键。
    fn kill_count(&self, char_id: &str) -> Option<i64> {
        if char_id.is_empty() {
            return None;
        }
        let needle = format!("KILL_COUNT,{char_id}");
        self.extra_sum(&needle)
    }
}

// ---------------------------------------------------------------------------
// 编队上下文（非助战在场 / 编成限制）
// ---------------------------------------------------------------------------

struct BattleCtx {
    stage_id: String,
    complete_state: i64,
    /// 非助战在场干员 charId（编队槽位 → troop.chars → charId，排除助战实例）。
    on_field: HashSet<String>,
    /// 编队全部成员 charId（能解析的；含助战方干员若可解析）。
    squad_char_ids: Vec<String>,
    /// 编队槽位数（含无法解析的助战成员，用于「至多 N 人」计数）。
    member_count: usize,
    /// 存在无法解析的助战成员（编成属性约束无法逐人校验时 fail-closed）。
    has_unresolved_member: bool,
    /// 在场干员 charId → 干员实例 id（读模组锁定状态用）。
    inst_by_char: HashMap<String, i64>,
}

impl BattleCtx {
    fn build(state: &mut PlayerState, package: &Package, input: &EquipBattleInput<'_>) -> Self {
        let assist = input.assist_inst.unwrap_or("");
        let mut ctx = BattleCtx {
            stage_id: input.stage_id.to_string(),
            complete_state: input.complete_state,
            on_field: HashSet::new(),
            squad_char_ids: Vec::new(),
            member_count: 0,
            has_unresolved_member: false,
            inst_by_char: HashMap::new(),
        };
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
            let is_assist = !assist.is_empty() && assist == inst_text;
            let char_id = state
                .get(&["troop", "chars", inst_text.as_str(), "charId"])
                .and_then(|value| value.as_str().map(str::to_string));
            let Some(char_id) = char_id else {
                // 助战干员不在本方 troop.chars；计入成员数但无法校验属性。
                if is_assist {
                    ctx.has_unresolved_member = true;
                }
                continue;
            };
            if is_assist {
                continue;
            }
            // PlayerSquadMemberProto.currentTmpl 是开战编队选择，不受结算时角色页切换影响。
            // 空值表示基础形态；非空形态必须属于本体，不能借请求模板伪装成另一名干员。
            let selected = slot
                .get("currentTmpl")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .unwrap_or(&char_id);
            if selected != char_id {
                let allowed = package
                    .record(
                        crate::char_ops::CHAR_PATCH_TABLE,
                        crate::char_ops::PATCH_INFOS_CONTAINER,
                        &char_id,
                    )
                    .and_then(|patch| patch.list("TmplIds"))
                    .is_some_and(|ids| (0..ids.len()).any(|i| ids.str(i) == Some(selected)));
                if !allowed
                    || !state.contains(&["troop", "chars", inst_text.as_str(), "tmpl", selected])
                    || !crate::char_ops::template_unlocked(state, package, selected)
                {
                    ctx.has_unresolved_member = true;
                    continue;
                }
            }
            let char_id = selected.to_string();
            ctx.squad_char_ids.push(char_id.clone());
            ctx.on_field.insert(char_id.clone());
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

    /// 「其他成员」数（编队成员 - 本任务干员本人）。
    fn other_members(&self, char_id: &str) -> usize {
        self.member_count
            .saturating_sub(usize::from(self.on_field.contains(char_id)))
    }

    /// 其他成员（不含任务干员）的 charId 清单；有无法解析成员时返回 None（无法校验）。
    fn other_char_ids(&self, char_id: &str) -> Option<Vec<&str>> {
        if self.has_unresolved_member {
            return None;
        }
        Some(
            self.squad_char_ids
                .iter()
                .filter(|id| id.as_str() != char_id)
                .map(String::as_str)
                .collect(),
        )
    }
}

// ---------------------------------------------------------------------------
// 干员属性（编成限制用；内容包 character_table）
// ---------------------------------------------------------------------------

fn char_attr(package: &Package, char_id: &str, field: &str) -> Option<i64> {
    package
        .record(CHARACTER_TABLE, CHARACTERS_CONTAINER, char_id)
        .and_then(|rec| rec.i64(field))
}

/// 职业枚举名（`enum__Torappu_ProfessionCategory`：PIONEER/SNIPER/...）。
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

// ---------------------------------------------------------------------------
// 模板推进
// ---------------------------------------------------------------------------

/// 本场推进结果：SUM 带增量，FIELD/ONCE 只表示命中。
enum Advance {
    Sum(i64),
    Hit,
}

/// 模板形态（决定基础门控与 target）。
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
];

/// 需要「第一位部署干员」的模板：客户端战报 `charStats` 只有计数没有部署顺序，
/// 无可靠 wire 字段证据 → 不推进（不伪造进度）。共 16 条任务。
const SKIPPED_TEMPLATES: &[&str] = &["EquipmentDeployCharOrder", "EquipmentDeployOneNoEvac"];

fn kind_of(template: &str) -> Kind {
    if SUM_TEMPLATES.contains(&template) {
        Kind::Sum
    } else if FIELD_TEMPLATES.contains(&template) {
        Kind::Field
    } else {
        Kind::Once
    }
}

/// 目标值推导（内容包 Desc 文案 + ParamList 实测）：
/// - SUM：阈值在模板参数里（各模板下标不同，见 `advance` 的同名分支）；
/// - FIELD：param[0] = 要求战斗场次；
/// - ONCE：target = 1（一次性达成，值即 1/1）。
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

/// 编成限制判定（`EquipmentSquadPro / SquadPos / SquadStar / SquadNum / SquadProEx` 共用）。
///
/// spec 实测格式（内容包 `ParamList` 末位；`;` 分隔多组「允许的成员类型」）：
/// - `SquadPro / SquadPos / SquadStar / SquadProStage / SquadStarStage`:
///   每组 `"<其他成员上限>,<约束>"`（约束 = 职业 PIONEER… / 站位 MELEE/RANGED / 星级数字），
///   多组时约束取并集（如 `13,PIONEER;13,TANK` = 其他成员仅可编入先锋和重装）；
/// - `SquadNum`: `"<其他成员上限>"`；
/// - `SquadProEx`: `"A;B"` = 其他成员不得属于这些职业。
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

/// 单条任务本场是否推进（None = 不推进；Sum(0) 也不推进）。
fn advance_for(
    package: &Package,
    def: &MissionDef,
    ctx: &BattleCtx,
    stats: &StatView,
) -> Option<Advance> {
    let template = def.template.as_str();
    if SKIPPED_TEMPLATES.contains(&template) {
        return None;
    }
    let params = def.params.as_slice();
    let char_id = def.char_id.as_str();
    let kind = kind_of(template);
    let required_stage = param_text(params, 1);
    match kind {
        Kind::Once => {
            // 一次性：指定关卡三星 + 必须本人在场（非助战上场）。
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
            if !ctx.deployed(stats, char_id) {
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
        // ===== SUM（累计型）=====
        "EquipmentDamageTotal" => {
            let value = stats.damage(char_id)?;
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
            let index = param_num(params, 2, 0).max(0) as usize;
            let value = stats.element_damage(char_id, index)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentElementBurst" => {
            let index = param_num(params, 2, 0).max(0) as usize;
            let value = stats.element_burst(char_id, index)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentSkillCast" => {
            let skills = split_list(param_text(params, 1));
            let value = stats.skill_casts(char_id, &skills)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentDeployTotal" => {
            let tokens = split_list(param_text(params, 1));
            if !stats.has_char_stats || tokens.is_empty() {
                return None;
            }
            let value: i64 = tokens
                .iter()
                .map(|token| stats.deploy.get(token).copied().unwrap_or(0))
                .sum();
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentCharKilled" => {
            let value = stats.kill_count(char_id)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        "EquipmentEventTotal" => {
            let key = param_text(params, 1);
            let value = stats.extra_sum(key)?;
            return (value > 0).then_some(Advance::Sum(value));
        }
        // ===== FIELD（场次型）=====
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
            let value: Option<i64> = ids
                .iter()
                .map(|id| stats.kill_count(id))
                .collect::<Option<Vec<i64>>>()
                .map(|values| values.into_iter().sum());
            value.map(|value| value >= threshold)?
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
            if !stats.has_char_stats || tokens.is_empty() {
                return None;
            }
            let value: i64 = tokens
                .iter()
                .map(|token| stats.deploy.get(token).copied().unwrap_or(0))
                .sum();
            value >= need
        }
        "EquipmentEventBattleMore" => {
            let key = param_text(params, 2);
            let threshold = param_num(params, 3, 1);
            if !ctx.deployed(stats, char_id) {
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
        // ===== ONCE（一次性）=====
        "EquipmentSquadPro"
        | "EquipmentSquadPos"
        | "EquipmentSquadStar"
        | "EquipmentSquadNum"
        | "EquipmentSquadProEx" => squad_rule_hit(package, template, params, char_id, ctx, 3)?,
        "EquipmentSquadNoAnyDead" => {
            let members = ctx.other_char_ids(char_id)?;
            let mut any = vec![char_id];
            any.extend(members);
            let mut dead_total = 0i64;
            for id in any {
                dead_total += stats.dead_count(id)?;
            }
            dead_total == 0
        }
        "EquipmentCharKilledStage" => {
            let threshold = param_num(params, 3, 1);
            stats.kill_count(char_id).map(|value| value >= threshold)?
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
            let type_index = param_num(params, 4, 0);
            let value = if type_index > 0 {
                stats.element_damage(char_id, type_index as usize)?
            } else {
                stats.damage(char_id)?
            };
            value >= threshold
        }
        "EquipmentDamageTypeStage" => {
            let threshold = param_num(params, 3, 0);
            let index = param_num(params, 4, 0).max(0) as usize;
            stats
                .element_damage(char_id, index)
                .map(|value| value >= threshold)?
        }
        "EquipmentElementBurstStage" => {
            let threshold = param_num(params, 3, 1);
            let index = param_num(params, 4, 0).max(0) as usize;
            stats
                .element_burst(char_id, index)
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
                    **count > 0 && !id.starts_with("token_") && id.as_str() != char_id
                })
                .count() as i64;
            deployers <= max_others
        }
        _ => false,
    };
    hit.then_some(Advance::Hit)
}

// ---------------------------------------------------------------------------
// 写档与入口
// ---------------------------------------------------------------------------

/// 读已有任务的 (value, target)；缺失返回 None。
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

/// 把一批推进结果写进 `equipment.missions`（live 与 WAL 重放共用；只前移不后退）。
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

/// 一个未完成任务的当前进度：达到 target 视为已完成，跳过（不重复写）。
fn mission_finished(state: &mut PlayerState, mission_id: &str, target: i64) -> bool {
    match saved_mission(state, mission_id) {
        Some((value, saved_target, _)) => {
            let target = saved_target.max(target);
            target > 0 && value >= target
        }
        None => false,
    }
}

/// 模组是否已解锁（`equip.<id>.locked == 0`）。
///
/// 官服真实档证据：264 个干员共持 329 个已解锁模组（其中 61 个带解锁任务），而
/// `equipment.missions` 恒为 `{}` ⇒ 已解锁模组的任务条目不再保留/推进。本引擎对
/// 已解锁模组直接跳过，避免给「已完成/已解锁」模组写任务进度（不写未拥有/已完成条目）。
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
    // 异格形态：`troop.chars.<inst>.tmpl.<tmplId>.equip.<equipId>.locked`。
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

/// 战斗胜利结算：按本场战报推进在场（非助战）干员所属模组任务。
///
/// 返回本场实际写入的 `(missionId, value, target)`，供 shard 记 WAL op 211（崩溃重放）。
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
    if ctx.on_field.is_empty() {
        return Ok(Vec::new());
    }
    let stats = StatView::parse(input.stats);
    let mut advances: Vec<EquipMissionAdvance> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    // 按 charId 排序遍历，保证 WAL payload 顺序确定（HashSet 迭代顺序不稳定）。
    let mut on_field: Vec<&String> = ctx.on_field.iter().collect();
    on_field.sort();
    for char_id in on_field {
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
            // 已解锁模组不再推进任务（真实官服档：已解锁模组的任务条目为空）。
            if ctx
                .inst_by_char
                .get(char_id)
                .copied()
                .is_some_and(|inst| equip_unlocked(state, inst, &def.equip_id))
            {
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
                    current.saturating_add(delta)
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

/// WAL 重放：按 payload 里记录的推进结果写回 `equipment.missions`（只前移、不重复累加）。
pub fn apply_equip_mission_progress(
    state: &mut PlayerState,
    advances: &[EquipMissionAdvance],
) -> Result<(), RuleError> {
    apply_advances(state, advances)
}
