use crate::char_growth::{reconcile_equips, reconcile_skills};
use crate::equip::catalog::char_equips;
use dtnext_rules_core::character::{
    char_i64, char_id_of, char_key, char_object, set_char_value, CHARACTER_TABLE, CHARS_CONTAINER,
};
use dtnext_rules_core::item::{item_type_name, Resource};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::merge_item;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct CharPotent {
    pub delta: i64,
    pub now: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CharGetOutcome {
    pub char_inst_id: i64,
    pub char_id: String,
    pub is_new: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub potent: Option<CharPotent>,
    #[serde(rename = "itemGet")]
    pub items: Vec<GrantedItem>,
}

const HGG_VOUCHER_ID: &str = "4004";
const HGG_VOUCHER_TYPE: &str = "HGG_SHD";
const LGG_VOUCHER_ID: &str = "4005";
const LGG_VOUCHER_TYPE: &str = "LGG_SHD";
const CLASSIC_TICKET_ID: &str = "classic_normal_ticket";
const CLASSIC_TICKET_TYPE: &str = "CLASSIC_SHD";
const DEFAULT_VOICE_LAN: &str = "CN_MANDARIN";

/// 入职补偿只包含信物和凭证，直接写入背包或钱包，避免再次分派干员奖励。
fn credit_compensation(
    state: &mut PlayerState,
    items: &mut Vec<GrantedItem>,
    id: &str,
    count: i64,
    item_type: &str,
) -> RuleResult {
    if count <= 0 || id.is_empty() {
        return Ok(());
    }
    Resource::of(item_type, id, None).credit(state, count)?;
    merge_item(
        items,
        GrantedItem {
            id: id.to_owned(),
            count,
            ty: item_type.to_owned(),
        },
    );
    Ok(())
}

/// 逐字段建档，避免整对象成为 Raw 叶子后无法按子路径更新。
fn create_char(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_inst_id: i64,
    char_id: &str,
) -> RuleResult<bool> {
    let key = char_key(char_inst_id);
    let mut changed = false;
    changed |= state.set_i64(&["troop", "chars", key.as_str(), "instId"], char_inst_id)?;
    changed |= set_char_value(
        state,
        char_inst_id,
        "charId",
        Value::String(char_id.to_string()),
    )?;
    for (name, value) in [
        ("favorPoint", 0),
        ("potentialRank", 0),
        ("mainSkillLvl", 1),
        ("level", 1),
        ("exp", 0),
        ("evolvePhase", 0),
        ("defaultSkillIndex", -1),
        ("gainTime", now),
    ] {
        changed |= set_char_value(state, char_inst_id, name, json!(value))?;
    }
    changed |= set_char_value(
        state,
        char_inst_id,
        "skin",
        Value::String(format!("{char_id}#1")),
    )?;
    changed |= set_char_value(
        state,
        char_inst_id,
        "voiceLan",
        Value::String(DEFAULT_VOICE_LAN.to_string()),
    )?;
    changed |= set_char_value(state, char_inst_id, "skills", Value::Array(Vec::new()))?;
    let infos = char_equips(package, char_id);
    let mut equip = serde_json::Map::new();
    for info in &infos {
        equip.insert(
            info.id.clone(),
            json!({ "hide": 1, "locked": 1, "level": 1 }),
        );
    }
    changed |= set_char_value(state, char_inst_id, "equip", Value::Object(equip))?;
    changed |= set_char_value(state, char_inst_id, "currentEquip", Value::Null)?;
    changed |= reconcile_skills(state, package, char_inst_id, char_id)?;
    changed |= reconcile_equips(state, char_inst_id, char_id, &infos)?;
    dtnext_rules_core::favor::seed_acquired(state, package, char_id)?;
    Ok(changed)
}

fn resolve_inst_id(state: &mut PlayerState, char_id: &str, dex_inst: i64) -> RuleResult<i64> {
    let matched = char_object(state, dex_inst)
        .as_ref()
        .and_then(char_id_of)
        .as_deref()
        == Some(char_id);
    if matched {
        return Ok(dex_inst);
    }
    let keys = some_or!(state.object_keys(&["troop", "chars"]), return Ok(dex_inst));
    for raw_key in keys {
        let Ok(inst) = raw_key.parse::<i64>() else {
            continue;
        };
        let matched = char_object(state, inst)
            .as_ref()
            .and_then(char_id_of)
            .as_deref()
            == Some(char_id);
        if matched {
            state.set_i64(&["dexNav", "character", char_id, "charInstId"], inst)?;
            return Ok(inst);
        }
    }
    Ok(dex_inst)
}

pub fn seed_history_roster<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    ids: impl Iterator<Item = &'a str>,
) -> RuleResult<usize> {
    let mut inst = 1;
    for id in ids {
        if package
            .record(CHARACTER_TABLE, CHARS_CONTAINER, id)
            .is_none()
        {
            continue;
        }
        seed_owned_char(state, package, now, inst, id)?;
        inst += 1;
    }
    state.set_i64(&["troop", "curCharInstId"], inst)?;
    Ok((inst - 1) as usize)
}

fn seed_owned_char(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    inst: i64,
    id: &str,
) -> RuleResult {
    create_char(state, package, now, inst, id)?;
    state.set_i64(&["dexNav", "character", id, "charInstId"], inst)?;
    state.set_i64(&["dexNav", "character", id, "count"], 1)?;
    Ok(())
}

pub(crate) fn seed_starting_roster(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    ids: &[&str],
) -> RuleResult {
    let mut next = state
        .get_i64(&["troop", "curCharInstId"])
        .unwrap_or(1)
        .max(1);
    for &id in ids {
        if let Some(inst) = state.get_i64(&["dexNav", "character", id, "charInstId"]) {
            RuleError::internal_if(
                inst <= 0
                    || state
                        .get_str(&["troop", "chars", &inst.to_string(), "charId"])
                        .as_deref()
                        != Some(id),
                "开局干员与图鉴实例不一致",
            )?;
            next = next.max(inst.checked_add(1).or_internal("开局干员实例编号已耗尽")?);
            continue;
        }
        RuleError::internal_if(
            state.contains(&["troop", "chars", &next.to_string()]),
            "开局干员实例已占用",
        )?;
        seed_owned_char(state, package, now, next, id)?;
        next = next.checked_add(1).or_internal("开局干员实例编号已耗尽")?;
    }
    state.set_i64(&["troop", "curCharInstId"], next)?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GrantSource {
    Ordinary,
    PublicRecruit,
    Shop,
}

pub(crate) fn grant_shop(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
    classic: bool,
) -> RuleResult<CharGetOutcome> {
    grant_char_inner(state, pkg, now, id, classic, GrantSource::Shop)
}

pub(crate) fn grant_public_recruit(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
) -> RuleResult<CharGetOutcome> {
    grant_char_inner(
        state,
        package,
        now,
        char_id,
        false,
        GrantSource::PublicRecruit,
    )
}

pub fn grant_char(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
    from: &str,
) -> RuleResult<CharGetOutcome> {
    grant_char_inner(
        state,
        package,
        now,
        char_id,
        from == "CLASSIC",
        GrantSource::Ordinary,
    )
}

fn grant_char_inner(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
    classic: bool,
    source: GrantSource,
) -> RuleResult<CharGetOutcome> {
    let Some(record) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
        return Err(RuleError::bad_request(format!("未知干员: {char_id}")));
    };
    let rarity = record.i64_or_zero("Rarity").max(0);
    let dex_inst = state.get_i64_or_zero(&["dexNav", "character", char_id, "charInstId"]);
    let is_new = !state.contains(&["dexNav", "character", char_id]);
    let max_potential = (source == GrantSource::Ordinary && !is_new)
        .then(|| {
            crate::char_ops::max_potential_rank(&record).or_internal("内容包缺少该干员的潜能配置")
        })
        .transpose()?;
    let mut items: Vec<GrantedItem> = Vec::new();
    let mut potent: Option<CharPotent> = None;

    let char_inst_id = if is_new {
        let inst_id = state
            .get_i64(&["troop", "curCharInstId"])
            .unwrap_or(1)
            .max(1);
        state.set_i64(&["dexNav", "character", char_id, "charInstId"], inst_id)?;
        state.set_i64(&["dexNav", "character", char_id, "count"], 1)?;
        if classic {
            state.set_i64(&["dexNav", "character", char_id, "classicCount"], 1)?;
        }
        create_char(state, package, now, inst_id, char_id)?;
        crate::progression::account::char_created(state, package, now, char_id)?;
        state.set_i64(&["troop", "curCharInstId"], inst_id + 1)?;
        if classic {
            credit_compensation(
                state,
                &mut items,
                CLASSIC_TICKET_ID,
                10,
                CLASSIC_TICKET_TYPE,
            )?;
        } else {
            credit_compensation(state, &mut items, HGG_VOUCHER_ID, 1, HGG_VOUCHER_TYPE)?;
        }
        inst_id
    } else {
        let inst_id = resolve_inst_id(state, char_id, dex_inst)?;
        let count = state.get_i64_or_zero(&["dexNav", "character", char_id, "count"]) + 1;
        state.set_i64(&["dexNav", "character", char_id, "count"], count)?;
        let mut classic_count = if classic || source != GrantSource::Ordinary {
            state.get_i64_or_zero(&["dexNav", "character", char_id, "classicCount"])
        } else {
            0
        };
        if classic {
            classic_count += 1;
            state.set_i64(
                &["dexNav", "character", char_id, "classicCount"],
                classic_count,
            )?;
        }
        let token_field = if classic && source == GrantSource::Shop {
            "ClassicPotentialItemId"
        } else {
            "PotentialItemId"
        };
        if let Some(potent_item) = record.nonempty_str(token_field) {
            let ty = item_type_name(package, potent_item).unwrap_or_else(|| "MATERIAL".to_owned());
            credit_compensation(state, &mut items, potent_item, 1, &ty)?;
        }
        if let Some(max_potential) = max_potential {
            let current_rank = char_object(state, inst_id)
                .as_ref()
                .and_then(|char| char_i64(char, "potentialRank"))
                .unwrap_or(0);
            if current_rank < max_potential {
                let next = current_rank + 1;
                potent = Some(CharPotent {
                    delta: 1,
                    now: next,
                });
                set_char_value(state, inst_id, "potentialRank", json!(next))?;
            }
        }
        if classic {
            let tickets = match rarity {
                _ if source == GrantSource::Shop && classic_count == 1 => 10,
                5 => 100,
                4 => 50,
                3 => 5,
                2 => 1,
                _ => 0,
            };
            credit_compensation(
                state,
                &mut items,
                CLASSIC_TICKET_ID,
                tickets,
                CLASSIC_TICKET_TYPE,
            )?;
        } else {
            // 公招只按标准渠道次数发凭证。此前仅在中坚获得的干员仍按标准首获发凭证，同时发普通信物。
            let copies = count.saturating_sub(classic_count);
            let mul = if copies > 6 { 1.5_f64 } else { 1.0_f64 };
            match rarity {
                _ if copies == 1 && source != GrantSource::Ordinary => {
                    credit_compensation(state, &mut items, HGG_VOUCHER_ID, 1, HGG_VOUCHER_TYPE)?
                }
                5 => credit_compensation(
                    state,
                    &mut items,
                    HGG_VOUCHER_ID,
                    (10.0 * mul).ceil() as i64,
                    HGG_VOUCHER_TYPE,
                )?,
                4 => credit_compensation(
                    state,
                    &mut items,
                    HGG_VOUCHER_ID,
                    (5.0 * mul).ceil() as i64,
                    HGG_VOUCHER_TYPE,
                )?,
                3 => credit_compensation(state, &mut items, LGG_VOUCHER_ID, 30, LGG_VOUCHER_TYPE)?,
                2 => credit_compensation(state, &mut items, LGG_VOUCHER_ID, 5, LGG_VOUCHER_TYPE)?,
                _ => credit_compensation(state, &mut items, LGG_VOUCHER_ID, 1, LGG_VOUCHER_TYPE)?,
            }
        }
        inst_id
    };

    if is_new {
        crate::mission_progress::on_gain_team_char(state, package, char_id)?;
    }

    Ok(CharGetOutcome {
        char_inst_id,
        char_id: char_id.to_string(),
        is_new,
        potent,
        items,
    })
}
