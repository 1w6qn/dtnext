//! 模组（uniequip）解锁任务引擎：按战斗结算推进 `equipment.missions[missionId].{value,target}`。
//!
//! 内容包 `MissionList` 定义累计型、场次型和指定关卡的一次性任务，`EquipDict.TmplId`
//! 区分同一干员的职业形态。同步时为可见的未解锁模组播种进度条目，战斗结算只推进实际命中的任务。
//!
//! 客户端战报 `battleData.stats`：
//! - `charAdvancedStats.<charId>` 中 `outputDamageTotal` 是总伤害，`outputDamageByTypeTotal`
//!   按 HP 伤害类型计数，`outputElementDamageTotal` 和 `outputEpBreakCnt` 按元素计损伤与爆发；
//! - `charList.<charInstId>` 是客户端发出的压缩行，依次在 [4] 记录总伤害和损伤，在 [5] 记录
//!   爆发次数，在 [6] 记录各类 HP 伤害。`OUTPUT_DAMAGE_TOTAL,<id>` 是任务专用有符号累计值；
//! - `charStats[]` 按计数键首次插入顺序存放 SPAWN/DEAD/WITHDRAW。首次部署只比较干员 SPAWN；
//! - `skillTrigStats[]`：`{Key:{charId,skillId},Value}` 技能施放次数；
//! - `extraBattleInfo{}`：复合键统计（如逐干员 `KILL_COUNT,<charId>`），任务参数的分号
//!   分隔备选键，逗号分隔键字段，`*` 匹配一个字段。
//!
//! WAL 保存本场推进后的绝对值，实时结算与重放共用写档逻辑。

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
    /// 助战干员的战斗形态 ID。助战独立于开战编队的自有槽位。
    pub assist_char: Option<&'a str>,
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
    /// 干员本体（EquipDict.CharId）。
    owner_char_id: String,
    /// 模组所属形态（EquipDict.TmplId，未设置时为本体）。
    equip_template_id: String,
    show_phase: i64,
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
            by_char
                .entry(equip_template_id.clone())
                .or_default()
                .push(index);
            defs.push(MissionDef {
                id,
                template,
                params: str_list(&rec, "ParamList"),
                equip_id,
                char_id: equip_template_id.clone(),
                owner_char_id,
                equip_template_id,
                show_phase: equip.i64("ShowEvolvePhase").unwrap_or(2),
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
    /// 逐干员按 HP 伤害类型统计的伤害（outputDamageByTypeTotal 数组）。
    char_damage_by_type: HashMap<String, Vec<i64>>,
    /// 逐干员按元素统计的损伤（outputElementDamageTotal 数组）。
    char_element_damage: HashMap<String, Vec<i64>>,
    /// 逐干员按元素爆发次数（outputEpBreakCnt 数组）。
    char_element_burst: HashMap<String, Vec<i64>>,
    /// (charId, skillId) → 技能施放次数。
    skill_casts: HashMap<(String, String), i64>,
    /// ListCounterPool 保留不同键首次出现的顺序，重复部署只增加原位计数。
    first_deployed: Option<String>,
    deploy: HashMap<String, i64>,
    dead: HashMap<String, i64>,
    withdrawn: HashMap<String, i64>,
    /// extraBattleInfo 的数值统计（复合键 → 计数）。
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

    /// 逐干员击杀数：`extraBattleInfo` 的 `KILL_COUNT,<charId>` 复合键。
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

// ---------------------------------------------------------------------------
// 编队上下文（非助战在场 / 编成限制）
// ---------------------------------------------------------------------------

struct BattleCtx {
    stage_id: String,
    complete_state: i64,
    assist_char: Option<String>,
    /// 编队槽位数，含助战。
    member_count: usize,
    /// 存在无法解析的助战成员（编成属性约束无法逐人校验时 fail-closed）。
    has_unresolved_member: bool,
    /// 自有干员形态 ID → 实例 ID。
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
            .saturating_sub(usize::from(self.inst_by_char.contains_key(char_id)))
    }

    /// 其他成员（不含任务干员）的 charId 清单；有无法解析成员时返回 None（无法校验）。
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

// ---------------------------------------------------------------------------
// 干员属性（编成限制用；内容包 character_table）
// ---------------------------------------------------------------------------

fn char_attr(package: &Package, char_id: &str, field: &str) -> Option<i64> {
    package
        .record(CHARACTER_TABLE, CHARACTERS_CONTAINER, char_id)
        .or_else(|| package.record(crate::char_ops::CHAR_PATCH_TABLE, "PatchChars", char_id))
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
    let params = def.params.as_slice();
    let char_id = def.char_id.as_str();
    let kind = kind_of(template);
    let required_stage = param_text(params, 1);
    match kind {
        Kind::Once => {
            // 指定关卡三星。落穴条件只要求编入任务干员。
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
            let needs_deploy =
                template != "EquipmentEventStageMore" || !fall_down_event(param_text(params, 3));
            if needs_deploy && !ctx.deployed(stats, char_id) {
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
        // ===== ONCE（一次性）=====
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

struct OwnedEquipProfile {
    owner_char_id: String,
    evolve_phase: i64,
    unlocked_equips: HashSet<String>,
}

/// 为客户端可见的未解锁模组任务补齐初始进度，否则客户端找不到任务条目时不会设置本地描述文本。
pub fn seed_owned_missions(state: &mut PlayerState, package: &Package) -> Result<usize, RuleError> {
    let Some(instances) = state.object_keys(&["troop", "chars"]) else {
        return Ok(0);
    };
    let mut profiles: HashMap<String, Vec<OwnedEquipProfile>> = HashMap::new();
    for inst in instances {
        let Some(char) = state.get(&["troop", "chars", inst.as_str()]) else {
            continue;
        };
        let Some(char) = char.as_object() else {
            continue;
        };
        let Some(owner_char_id) = char.get("charId").and_then(Value::as_str) else {
            continue;
        };
        let evolve_phase = char.get("evolvePhase").and_then(Value::as_i64).unwrap_or(0);
        let mut add_profile = |template_id: &str, profile: &Value| {
            let unlocked_equips = profile
                .get("equip")
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|equips| equips.iter())
                .filter_map(|(equip_id, entry)| {
                    (entry.get("locked").and_then(Value::as_i64) == Some(0))
                        .then(|| equip_id.clone())
                })
                .collect();
            profiles
                .entry(template_id.to_string())
                .or_default()
                .push(OwnedEquipProfile {
                    owner_char_id: owner_char_id.to_string(),
                    evolve_phase,
                    unlocked_equips,
                });
        };
        let templates = char.get("tmpl").and_then(Value::as_object);
        if let Some(templates) = templates {
            for (template_id, profile) in templates {
                if profile.is_object() {
                    add_profile(template_id, profile);
                }
            }
        }
        if !templates.is_some_and(|templates| templates.contains_key(owner_char_id)) {
            add_profile(owner_char_id, &Value::Object(char.clone()));
        }
    }

    let index = mission_index(package);
    let mut advances = Vec::new();
    for def in &index.defs {
        let is_locked_and_visible = profiles
            .get(&def.equip_template_id)
            .is_some_and(|profiles| {
                profiles.iter().any(|profile| {
                    profile.owner_char_id == def.owner_char_id
                        && profile.evolve_phase >= def.show_phase
                        && !profile.unlocked_equips.contains(&def.equip_id)
                })
            });
        if !is_locked_and_visible {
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
    if ctx.inst_by_char.is_empty() {
        return Ok(Vec::new());
    }
    let stats = StatView::parse(input.stats, &ctx.inst_by_char);
    let mut advances: Vec<EquipMissionAdvance> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    // 按 charId 排序遍历，保证 WAL payload 顺序确定（HashSet 迭代顺序不稳定）。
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
            // 已解锁模组不再推进任务（真实官服档：已解锁模组的任务条目为空）。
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

/// WAL 重放：按 payload 里记录的推进结果写回 `equipment.missions`（只前移、不重复累加）。
pub fn apply_equip_mission_progress(
    state: &mut PlayerState,
    advances: &[EquipMissionAdvance],
) -> Result<(), RuleError> {
    apply_advances(state, advances)
}
