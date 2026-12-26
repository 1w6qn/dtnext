use dtnext_rules_core::prelude::*;
pub use dtnext_rules_core::character::{
    CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, SKINS_CONTAINER,
    SKIN_TABLE,
};
use dtnext_rules_core::character::{
    built_in_skin_allowed, char_key, char_object, char_row, ProfileRow,
    initial_template_profile, template_unlocked, cost_items, costs_affordable, pay_costs,
    set_char_value, GAME_DATA_TABLE,
};
use dtnext_data::record::strings;
use dtnext_rules_core::tables::{FULL_POTENTIAL_CONTAINER, ITEM_TABLE};

pub use dtnext_rules_core::{character::CharCostItem, reward::ITEM_TYPE_ENUM};
pub use dtnext_rules_core::item::FULL_POTENTIAL_TYPE as FULL_POTENTIAL_VOUCHER;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CharOutcome {
    pub changed: bool,
    pub result: i64,
    /// 参与操作的干员实例（日志用，-1 = 列表型端点）。
    pub char_inst_id: i64,
}

impl CharOutcome {
    fn empty(char_inst_id: i64) -> Self {
        Self {
            changed: false,
            result: 0,
            char_inst_id,
        }
    }

    fn done(char_inst_id: i64) -> Self {
        Self {
            changed: true,
            result: 1,
            char_inst_id,
        }
    }
}

pub(crate) fn merge_costs(
    costs: &mut Vec<CharCostItem>,
    additions: impl IntoIterator<Item = CharCostItem>,
) {
    for item in additions {
        if let Some(existing) = costs
            .iter_mut()
            .find(|existing| existing.id == item.id && existing.ty == item.ty)
        {
            if let Some(total) = existing.count.checked_add(item.count) {
                existing.count = total;
                continue;
            }
        }
        // 过大时保留两项，交给合计余额检查拒绝，避免饱和后误判足额。
        costs.push(item);
    }
}

pub(crate) struct SkillUpgradePlan {
    pub(crate) costs: Vec<CharCostItem>,
    pub(crate) required_phase: i64,
}

pub(crate) struct UpgradeTarget {
    pub id: String,
    pub level: i64,
    pub costs: Vec<CharCostItem>,
    pub blockers: Vec<String>,
}

pub(crate) fn skill_upgrade_plan(
    package: &Package,
    char_id: &str,
    from_level: i64,
    target_level: i64,
) -> Option<SkillUpgradePlan> {
    let record = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
    let levels = record.list("AllSkillLvlup")?;
    if from_level < 1 || target_level <= from_level || (target_level - 2) as usize >= levels.len() {
        return None;
    }
    let mut costs = Vec::new();
    let mut required_phase = 0;
    for level in from_level..target_level {
        let entry = levels.table((level - 1) as usize)?;
        if let Some(phase) = entry.table("UnlockCond").and_then(|cond| cond.i64("Phase")) {
            required_phase = required_phase.max(phase);
        }
        if let Some(items) = entry.list("LvlUpCost") {
            merge_costs(&mut costs, cost_items(package, items));
        }
    }
    Some(SkillUpgradePlan { costs, required_phase })
}

pub fn set_default_skill(
    state: &mut PlayerState,
    char_inst_id: i64,
    default_skill_index: i64,
) -> RuleResult<CharOutcome> {
    let Some(profile) = char_row(state, char_inst_id).and_then(ProfileRow::active) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    if default_skill_index != -1
        && profile.skills().is_none_or(|skills| {
            skills.get(default_skill_index as usize).and_then(|s| s.field_i64("unlock")) != Some(1)
        })
    {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let slot = profile.slot.to_owned_slot();
    let changed = slot.set_default_skill(state, char_inst_id, default_skill_index)?;
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id,
    })
}

pub fn upgrade_skill(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_id: i64,
    target_level: i64,
) -> RuleResult<CharOutcome> {
    let package = package.or_internal("内容包缺失，无法读取技能升级配置")?;
    let Some(operator) = crate::char_growth::trainable_char(state, package, char_inst_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let current = operator.row.get_i64("mainSkillLvl").unwrap_or(1);
    let Some(plan) = skill_upgrade_plan(package, &operator.id, current, target_level) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let evolve_phase = operator.row.get_i64("evolvePhase").unwrap_or(0).max(0);
    if evolve_phase < plan.required_phase || !costs_affordable(state, &plan.costs) {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    pay_costs(state, package, now, &plan.costs)?;
    set_char_value(
        state,
        char_inst_id,
        "mainSkillLvl",
        Value::from(target_level),
    )?;
    dtnext_rules_core::mission::on_upgrade_skill(state, package, target_level)?;
    dtnext_rules_core::mission::collection::record_operator(
        state,
        package,
        now,
        char_inst_id,
        dtnext_rules_core::mission::collection::OperatorEvent::Skill { previous: current },
    )?;
    Ok(CharOutcome::done(char_inst_id))
}

pub fn change_char_skin(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    skin_id: &str,
) -> RuleResult<CharOutcome> {
    let package = package.or_internal("内容包缺失，无法校验皮肤表")?;
    let Some(operator) = char_row(state, char_inst_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let Some(profile) = ProfileRow::active(operator) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let Some(skin) = package.record(SKIN_TABLE, SKINS_CONTAINER, skin_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let base = profile.base_id.as_ref();
    if skin.str("CharId") != Some(base) || skin.nonempty_str("TmplId").unwrap_or(base) != profile.id() {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let built_in = built_in_skin_allowed(
        package, base, profile.id(), operator.get_i64("evolvePhase").unwrap_or(0), skin_id,
    );
    let slot = profile.slot.to_owned_slot();
    if !built_in && state.get_i64_or_zero(&["skin", "characterSkins", skin_id]) <= 0 {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let changed = slot.set_skin(state, char_inst_id, skin_id)?;
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id,
    })
}

pub(crate) struct TemplateNotice<'a> {
    pub inst: i64,
    pub char_id: &'a str,
    pub template: &'a str,
    pub changed: bool,
}

pub(crate) fn eligible_template_notices<'a>(state: &mut PlayerState, package: &'a Package) -> Vec<TemplateNotice<'a>> {
    let mut result = Vec::new();
    for (char_id, patch) in package.records(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER) {
        // 同步时避免物化全队技能、装备与皮肤。保留原始键（如 "001"）及存档顺序。
        let Some((inst, key)) = state.find_map_str_field(&["troop", "chars"], "charId", |key, id| {
            if id != char_id { return None; }
            Some((key.parse::<i64>().ok()?, key.to_owned()))
        }).filter(|(inst, _)| *inst > 0) else { continue };
        let current = state.get_str(&["troop", "chars", &key, "currentTmpl"]);
        for id in strings(patch.list("TmplIds")).filter(|&id| id != char_id) {
            if template_unlocked(state, package, id) {
                result.push(TemplateNotice { inst, char_id, template: id, changed: current.as_deref() == Some(id) });
            }
        }
    }
    result
}

// 专精进行中或待领取时不能换职业，否则训练目标会随 currentTmpl 改变。
pub fn change_char_template(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    template_id: &str,
) -> RuleResult<CharOutcome> {
    let mut char = some_or!(char_object(state, char_inst_id), return Ok(CharOutcome::empty(char_inst_id)));
    let char_id = some_or!(char.field_str("charId").map(str::to_owned), return Ok(CharOutcome::empty(char_inst_id)));
    let target = if template_id.is_empty() { char_id.as_str() } else { template_id };
    let current = char.field_str("currentTmpl")
        .filter(|id| !id.is_empty()).unwrap_or(&char_id);
    if target != current {
        let pending = state.object_rows(&["building", "rooms", "TRAINING"]).into_iter().flatten()
            .filter_map(|(_, room)| room.member("trainee"))
            .any(|trainee| trainee.get_i64("charInstId") == Some(char_inst_id)
                && matches!(trainee.get_i64("state"), Some(1 | 2)));
        RuleError::reject_if(pending, "专精训练中或待领取时不能切换职业")?;
    }
    let package = package.or_internal("内容包缺失，无法校验异格模板表")?;
    let Some(patch) = package.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, &char_id) else {
        if target == char_id {
            let changed = set_char_value(state, char_inst_id, "currentTmpl", Value::Null)?;
            return Ok(CharOutcome { changed, result: 1, char_inst_id });
        }
        return Ok(CharOutcome::empty(char_inst_id));
    };
    if !strings(patch.list("TmplIds")).any(|id| id == target) || !template_unlocked(state, package, target) {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let mut tmpls = match char.remove("tmpl") {
        Some(Value::Object(map)) => map,
        None | Some(Value::Null) => Map::new(),
        _ => return Err(RuleError::internal("干员职业模板记录损坏")),
    };
    for id in [char_id.as_str(), target] {
        if let Some(existing) = tmpls.get(id) {
            RuleError::internal_if(!existing.is_object(), "干员职业模板节点损坏")?;
        } else {
            let Some(mut entry) = initial_template_profile(package, &char, &char_id, id) else {
                return Err(RuleError::internal(format!("缺少职业初始化数据: {id}")));
            };
            if char_id == crate::char_growth::AMIYA_CASTER && id == char_id.as_str() {
                // 初始化保留旧本体的装备进度，但不能沿用精二前的基础模组占位状态。
                let infos = crate::equip::catalog::char_equips(package, &char_id);
                let evolve = char.field_i64("evolvePhase").unwrap_or(0);
                let equips = entry.get_mut("equip").and_then(Value::as_object_mut)
                    .or_internal("初始职业缺少模组表")?;
                if let Some(selected) = crate::char_growth::reconcile_caster_equips(
                    equips, char.field_str("currentEquip"), evolve, &infos,
                ) {
                    entry.insert("currentEquip".into(), selected.into());
                }
            }
            tmpls.insert(id.to_string(), Value::Object(entry));
        }
    }
    let mut changed = set_char_value(state, char_inst_id, "tmpl", Value::Object(tmpls))?;
    changed |= set_char_value(
        state,
        char_inst_id,
        "currentTmpl",
        Value::from(target),
    )?;
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id,
    })
}

pub fn change_skin_sp_state(
    state: &mut PlayerState,
    package: Option<&Package>,
    skin_id: &str,
    is_special: bool,
) -> RuleResult<CharOutcome> {
    let package = package.or_internal("内容包缺失，无法校验皮肤表")?;
    let skin = some_or!(package.record(SKIN_TABLE, SKINS_CONTAINER, skin_id), return Ok(CharOutcome::empty(-1)));
    if !["DynIllustId", "SpDynIllustId"]
        .iter()
        .any(|field| skin.str(field).is_some_and(|asset| !asset.is_empty()))
    {
        return Ok(CharOutcome::empty(-1));
    }
    if state.get_i64_or_zero(&["skin", "characterSkins", skin_id]) <= 0 {
        let char_id = some_or!(skin.nonempty_str("CharId"), return Ok(CharOutcome::empty(-1)));
        let target = skin.nonempty_str("TmplId").unwrap_or(char_id);
        let owned_builtin = state.object_keys(&["troop", "chars"]).unwrap_or_default().iter().any(|inst| {
            let character = some_or!(inst.parse().ok().and_then(|inst| char_row(state, inst)), return false);
            let phase = character.get_i64("evolvePhase").unwrap_or(0);
            character.get_str("charId").as_deref() == Some(char_id)
                && built_in_skin_allowed(package, char_id, target, phase, skin_id)
                && (target == char_id || template_unlocked(state, package, target))
        });
        if !owned_builtin {
            return Ok(CharOutcome::empty(-1));
        }
    }
    let mut skin_sp = match state.get(&["skin", "skinSp"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    skin_sp.insert(skin_id.to_string(), Value::Bool(is_special));
    let changed = state.set_value(&["skin", "skinSp"], Value::Object(skin_sp))?;
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id: -1,
    })
}

pub(crate) use dtnext_rules_core::character::max_potential_rank;

pub(crate) fn potential_ranks(
    state: &mut PlayerState,
    package: &Package,
    inst_id: i64,
) -> Option<(i64, i64)> {
    let character = char_row(state, inst_id)?;
    let char_id = character.get_str("charId")?;
    let record = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id)?;
    Some((
        character.get_i64("potentialRank").unwrap_or(0),
        max_potential_rank(&record)?,
    ))
}

pub fn boost_potential(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_inst_id: i64,
    item_id: &str,
    target_rank: i64,
) -> RuleResult<CharOutcome> {
    let package = package.or_internal("内容包缺失，无法读取潜能配置")?;
    let char = some_or!(char_row(state, char_inst_id), return Ok(CharOutcome::empty(char_inst_id)));
    let char_id = some_or!(char.get_str("charId"), return Ok(CharOutcome::empty(char_inst_id)));
    let Some(record) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id) else {
        return Ok(CharOutcome::empty(char_inst_id));
    };
    let max = max_potential_rank(&record).or_internal("内容包缺少该干员的潜能配置")?;
    let current = char.get_i64("potentialRank").unwrap_or(0);
    if current >= max {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    let personal_tokens = [
        "PotentialItemId",
        "ClassicPotentialItemId",
        "ActivityPotentialItemId",
    ]
    .into_iter()
    .filter_map(|field| record.str(field).filter(|id| !id.is_empty()));
    let available_letter = package
        .record(ITEM_TABLE, FULL_POTENTIAL_CONTAINER, &char_id)
        .filter(|entry| entry.i64("Ts").is_some_and(|start| start <= now))
        .and_then(|entry| entry.str("ItemId"));
    let item_type = dtnext_rules_core::item::item_type_name(package, item_id);
    let full_voucher = item_type.as_deref() == Some(FULL_POTENTIAL_VOUCHER);
    let mut count = 1;
    let target = if full_voucher {
        if available_letter != Some(item_id) || target_rank != max {
            return Ok(CharOutcome::empty(char_inst_id));
        }
        max
    } else {
        if available_letter.is_some() || target_rank != current + 1 {
            return Ok(CharOutcome::empty(char_inst_id));
        }
        if !personal_tokens.clone().any(|allowed| allowed == item_id) {
            // 原生 bool 未编码即为 false；未声明此能力的未知记录也不开放通用信物。
            if record.bool("CanUseGeneralPotentialItem") != Some(true) {
                return Ok(CharOutcome::empty(char_inst_id));
            }
            let (Some(rarity), Some(profession)) = (
                record.i64("Rarity"),
                dtnext_rules_core::character::record_profession(package, &record),
            ) else {
                return Ok(CharOutcome::empty(char_inst_id));
            };
            let common = package
                .root(ITEM_TABLE)
                .is_some_and(|root| {
                    root.records("PotentialItems")
                        .filter(|row| row.i64("Key") == Some(rarity))
                        .flat_map(|row| row.records("Value"))
                        .any(|entry| {
                            entry.str("Key") == Some(profession) && entry.str("Value") == Some(item_id)
                        })
                });
            if !common {
                return Ok(CharOutcome::empty(char_inst_id));
            }
            let Some(required) = package
                .root(GAME_DATA_TABLE)
                .and_then(|root| root.i64("CommonPotentialLvlUpCount"))
                .filter(|value| *value > 0)
            else {
                return Ok(CharOutcome::empty(char_inst_id));
            };
            count = required;
        }
        current + 1
    };
    let mut prepared = state.fork();
    if record.str("ActivityPotentialItemId") == Some(item_id)
        && item_type.as_deref() == Some("ACTIVITY_POTENTIAL")
        && dtnext_rules_core::item::consumable::permanent_count(&mut prepared, item_id) >= count
    {
        dtnext_rules_core::item::consumable::debit_permanent(&mut prepared, item_id, count)?;
    } else if prepared.inventory_count(item_id) >= count {
        dtnext_rules_core::item::Resource::Inventory(item_id).debit(&mut prepared, Some((package, now)), item_id, count)?;
    } else {
        return Ok(CharOutcome::empty(char_inst_id));
    }
    if full_voucher {
        for token in personal_tokens {
            let count = prepared.inventory_count(token);
            if count > 0 {
                dtnext_rules_core::item::Resource::Inventory(token).debit(&mut prepared, Some((package, now)), token, count)?;
            }
            let count = dtnext_rules_core::item::consumable::permanent_count(&mut prepared, token);
            if count > 0 {
                dtnext_rules_core::item::consumable::debit_permanent(&mut prepared, token, count)?;
            }
        }
    }
    set_char_value(&mut prepared, char_inst_id, "potentialRank", Value::from(target))?;
    dtnext_rules_core::mission::on_boost_potential(&mut prepared, package, target)?;
    *state = prepared;
    Ok(CharOutcome::done(char_inst_id))
}

fn validate_voice_language(package: &Package, voice_lan: &str) -> RuleResult {
    if voice_lan == "NONE" || package.enum_value(dtnext_data::enums::VOICE_LANG, voice_lan).is_none() {
        return Err(RuleError::bad_request(format!("非法语种：{voice_lan}")));
    }
    Ok(())
}

pub fn set_char_voice_lan(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_list: &[i64],
    voice_lan: &str,
) -> RuleResult<CharOutcome> {
    let package = package.or_internal("内容包缺失，无法校验干员语音")?;
    validate_voice_language(package, voice_lan)?;
    for char_inst_id in char_list {
        let character = char_row(state, *char_inst_id)
            .ok_or_else(|| RuleError::bad_request(format!("干员实例不存在：{char_inst_id}")))?;
        let char_id = character.get_str("charId").or_internal("干员实例缺少 charId")?;
        if !crate::home::npc_voice_available(package, &char_id, voice_lan) {
            return Err(RuleError::bad_request(format!("干员 {char_id} 不提供语种 {voice_lan}")));
        }
    }
    let mut changed = false;
    for char_inst_id in char_list {
        changed |= set_char_value(state, *char_inst_id, "voiceLan", Value::from(voice_lan))?;
    }
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id: -1,
    })
}

pub fn batch_set_char_voice_lan(
    state: &mut PlayerState,
    package: Option<&Package>,
    voice_lan: &str,
) -> RuleResult<CharOutcome> {
    let package = package.or_internal("内容包缺失，无法校验干员语音")?;
    validate_voice_language(package, voice_lan)?;
    let mut changed = false;
    let mut keys = state.object_keys(&["troop", "chars"]).unwrap_or_default();
    keys.sort();
    for key in keys {
        let char_id = some_or!(state.get_str(&["troop", "chars", key.as_str(), "charId"]), continue);
        if !crate::home::npc_voice_available(package, &char_id, voice_lan) {
            continue;
        }
        changed |= state.set_value(
            &["troop", "chars", key.as_str(), "voiceLan"],
            Value::from(voice_lan),
        )?;
    }
    changed |= state.set_value(&["status", "globalVoiceLan"], Value::from(voice_lan))?;
    let mut npcs = state.object_keys(&["npcAudio"]).unwrap_or_default();
    npcs.sort();
    for key in npcs {
        if !crate::home::npc_audio_known(package, &key)
            || !crate::home::npc_voice_available(package, &key, voice_lan) {
            continue;
        }
        changed |= state.set_value(
            &["npcAudio", key.as_str(), "npcShowAudioInfoFlag"],
            Value::from(voice_lan),
        )?;
    }
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id: -1,
    })
}

pub fn change_mark_star(
    state: &mut PlayerState,
    marks: &Map<String, Value>,
) -> RuleResult<CharOutcome> {
    RuleError::reject_if(marks.values().any(|value| !matches!(value.as_i64(), Some(0 | 1))), "星标值必须为整数 0 或 1")?;
    let mut changed = false;
    let keys = state.object_keys(&["troop", "chars"]).unwrap_or_default();
    for key in keys {
        let char_id = some_or!(state.get_str(&["troop", "chars", key.as_str(), "charId"]), continue);
        let mark = some_or!(marks.get(&char_id).and_then(Value::as_i64), continue);
        changed |= state.set_value(
            &["troop", "chars", key.as_str(), "starMark"],
            Value::from(mark),
        )?;
    }
    Ok(CharOutcome {
        changed,
        result: 1,
        char_inst_id: -1,
    })
}

/// /charBuild/lockChar / sellChar：2.7 客户端已无锁定字段、官方已下架出售，校验后空操作。
pub fn validate_char_instances(
    state: &mut PlayerState,
    char_inst_ids: &[i64],
) -> RuleResult<CharOutcome> {
    for char_inst_id in char_inst_ids {
        if !state.contains(&["troop", "chars", char_key(*char_inst_id).as_str()]) {
            tracing::warn!(
                char_inst_id,
                "干员实例不存在（lockChar/sellChar 空操作跳过）"
            );
        }
    }
    Ok(CharOutcome::empty(-1))
}
