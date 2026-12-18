//! 寻访、招募与兑换共用干员建档，重复获取的信物和凭证按来源结算。

use dtnext_data::Package;
use dtnext_rules_core::character::{
    char_i64, char_id_of, char_key, char_object, set_char_value, CHARACTER_TABLE, CHARS_CONTAINER,
};
use dtnext_state::{PlayerState, WalletCurrency};
use serde_json::{json, Value};

use crate::char_growth::{reconcile_equips, reconcile_skills};
use crate::equip::catalog::char_equips;
use crate::grant::{grant_rewards, RewardBundle};
use crate::item::item_type_name;
use crate::{GrantedItem, RuleError};

mod festival_certificates;

/// 潜力提升信息（响应 GachaResult.potent）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharPotent {
    pub delta: i64,
    pub now: i64,
}

/// 一次干员获取的结果（GachaResult 的字段子集 + 实际入账的 items）。
#[derive(Debug, Clone)]
pub struct CharGetOutcome {
    pub char_inst_id: i64,
    pub char_id: String,
    pub is_new: bool,
    pub potent: Option<CharPotent>,
    pub items: Vec<GrantedItem>,
}

/// 默认最大潜力等级（character_table 缺字段时的兜底）。
const DEFAULT_MAX_POTENTIAL: i64 = 5;
const HGG_VOUCHER_ID: &str = "4004";
const HGG_VOUCHER_TYPE: &str = "HGG_SHD";
const LGG_VOUCHER_ID: &str = "4005";
const LGG_VOUCHER_TYPE: &str = "LGG_SHD";
const CLASSIC_TICKET_ID: &str = "classic_normal_ticket";
const CLASSIC_TICKET_TYPE: &str = "CLASSIC_SHD";
const DEFAULT_VOICE_LAN: &str = "CN_MANDARIN";

/// 发一种道具并收集响应 items（数量 <= 0 时跳过）。
fn push_grant(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    items: &mut Vec<GrantedItem>,
    id: &str,
    count: i64,
    item_type: &str,
) -> Result<(), RuleError> {
    if count <= 0 {
        return Ok(());
    }
    let granted = grant_rewards(
        state,
        Some(package),
        now,
        &[RewardBundle::new(id, count, item_type)],
    )?;
    crate::grant::merge_items(items, granted);
    Ok(())
}

fn push_festival_certificates(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    items: &mut Vec<GrantedItem>,
    classic: bool,
    count: i64,
) -> Result<(), RuleError> {
    if count == 0 {
        return Ok(());
    }
    let (id, kind, currency) = if classic {
        (CLASSIC_TICKET_ID, CLASSIC_TICKET_TYPE, WalletCurrency::ClassicShard)
    } else {
        (HGG_VOUCHER_ID, HGG_VOUCHER_TYPE, WalletCurrency::HggShard)
    };
    check_festival_reward_total(state.wallet_balance(currency), count)?;
    push_grant(state, package, now, items, id, count, kind)
}

fn check_festival_reward_total(current: i64, addition: i64) -> Result<(), RuleError> {
    if current
        .checked_add(addition)
        .is_some_and(|sum| i32::try_from(sum).is_ok())
    {
        Ok(())
    } else {
        Err(RuleError::bad_request("中坚甄选招聘合同的奖励超过客户端数值范围"))
    }
}

/// 逐字段建档，避免整对象成为 Raw 叶子后无法按子路径更新。
fn create_char(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_inst_id: i64,
    char_id: &str,
) -> Result<bool, RuleError> {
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
    // 模组占位：E0 全部 hide=1 / locked=1 / level=1（与官服存档同形，精二后由 reconcile 打开）。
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
    crate::progression::favor::seed_acquired(state, package, char_id)?;
    Ok(changed)
}

/// 读取干员实例 id：dex 指向悬空时按 charId 在 roster 找回并同步修正 dex。
fn resolve_inst_id(
    state: &mut PlayerState,
    char_id: &str,
    dex_inst: i64,
) -> Result<i64, RuleError> {
    let matched = char_object(state, dex_inst)
        .as_ref()
        .and_then(char_id_of)
        .as_deref()
        == Some(char_id);
    if matched {
        return Ok(dex_inst);
    }
    let Some(keys) = state.object_keys(&["troop", "chars"]) else {
        return Ok(dex_inst);
    };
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

/// 用当前内容包的初始数值复刻拥有名单，不继承养成也不执行干员获取奖励。
pub fn seed_history_roster<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    ids: impl Iterator<Item = &'a str>,
) -> Result<usize, RuleError> {
    let mut inst = 1;
    for id in ids {
        if package.record(CHARACTER_TABLE, CHARS_CONTAINER, id).is_none() {
            continue;
        }
        create_char(state, package, now, inst, id)?;
        state.set_i64(&["dexNav", "character", id, "charInstId"], inst)?;
        state.set_i64(&["dexNav", "character", id, "count"], 1)?;
        inst += 1;
    }
    state.set_i64(&["troop", "curCharInstId"], inst)?;
    Ok((inst - 1) as usize)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GrantSource {
    Ordinary,
    VerifiedVoucher,
    FestivalContract,
    PublicRecruit,
}

/// 公开招募按标准获取次数发凭证，重复时发信物，由玩家自行提升潜能。
pub(crate) fn grant_public_recruit(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
) -> Result<CharGetOutcome, RuleError> {
    grant_char_inner(state, package, now, char_id, false, GrantSource::PublicRecruit)
}

/// 获取干员（from = "NORMAL" / "CLASSIC"）。
pub fn grant_char(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
    from: &str,
) -> Result<CharGetOutcome, RuleError> {
    grant_char_inner(state, package, now, char_id, from == "CLASSIC", GrantSource::Ordinary)
}

/// 已确认的自选券保留标准渠道统计与信物，但不在重复获得时直接升潜能。
pub(crate) fn grant_verified_voucher_char(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
) -> Result<CharGetOutcome, RuleError> {
    grant_char_inner(state, package, now, char_id, false, GrantSource::VerifiedVoucher)
}

/// 中坚甄选商店的招聘合同按兑换渠道归属；重复发信物，不消耗信物或直接加潜能。
pub(crate) fn grant_festival_shop_char(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
    classic: bool,
) -> Result<CharGetOutcome, RuleError> {
    grant_char_inner(state, package, now, char_id, classic, GrantSource::FestivalContract)
}

fn grant_char_inner(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
    classic: bool,
    source: GrantSource,
) -> Result<CharGetOutcome, RuleError> {
    let festival_contract = source == GrantSource::FestivalContract;
    let Some(record) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
        return Err(RuleError::bad_request(format!("未知干员: {char_id}")));
    };
    let rarity = record.i64("Rarity").unwrap_or(0).max(0);
    let festival = festival_contract
        .then(|| festival_certificates::receipt(package, classic, rarity))
        .transpose()?;
    let max_potential = record
        .i64("MaxPotentialLevel")
        .unwrap_or(DEFAULT_MAX_POTENTIAL);

    let dex_inst = state
        .get_i64(&["dexNav", "character", char_id, "charInstId"])
        .unwrap_or(0);
    let is_new = !state.contains(&["dexNav", "character", char_id]);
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
        if crate::special_operator::is_special_operator(package, char_id) {
            crate::mission::sync_special_training(state, package)?;
            crate::mission::sync_special_weekly(state, package, now)?;
        }
        state.set_i64(&["troop", "curCharInstId"], inst_id + 1)?;
        if let Some(receipt) = &festival {
            push_festival_certificates(
                state,
                package,
                now,
                &mut items,
                classic,
                receipt.certificate_count(1),
            )?;
        } else if classic {
            push_grant(
                state,
                package,
                now,
                &mut items,
                CLASSIC_TICKET_ID,
                10,
                CLASSIC_TICKET_TYPE,
            )?;
        } else {
            push_grant(
                state,
                package,
                now,
                &mut items,
                HGG_VOUCHER_ID,
                1,
                HGG_VOUCHER_TYPE,
            )?;
        }
        inst_id
    } else {
        let inst_id = resolve_inst_id(state, char_id, dex_inst)?;
        let count = state
            .get_i64(&["dexNav", "character", char_id, "count"])
            .unwrap_or(0)
            + 1;
        state.set_i64(&["dexNav", "character", char_id, "count"], count)?;
        let mut classic_count = if classic || festival_contract || source == GrantSource::PublicRecruit {
            state
                .get_i64(&["dexNav", "character", char_id, "classicCount"])
                .unwrap_or(0)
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
        let potential_field = if festival_contract && classic {
            "ClassicPotentialItemId"
        } else {
            "PotentialItemId"
        };
        // 在不同渠道首次取得已拥有干员仍发该渠道的信物；不创建第二个实例。
        if let Some(potent_item) = record.str(potential_field).filter(|id| !id.is_empty()) {
            let ty = item_type_name(package, potent_item).unwrap_or_else(|| "MATERIAL".to_string());
            let token_count = festival
                .as_ref()
                .map_or(1, festival_certificates::Receipt::token_count);
            if festival_contract && token_count != 0 {
                check_festival_reward_total(state.inventory_count(potent_item), token_count)?;
            }
            push_grant(state, package, now, &mut items, potent_item, token_count, &ty)?;
        } else if festival_contract {
            return Err(RuleError::internal("中坚甄选干员缺少对应的信物定义"));
        }
        if source == GrantSource::Ordinary {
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
        if let Some(receipt) = &festival {
            let channel_copies = if classic {
                classic_count
            } else {
                count.saturating_sub(classic_count)
            };
            push_festival_certificates(
                state,
                package,
                now,
                &mut items,
                classic,
                receipt.certificate_count(channel_copies),
            )?;
        } else if classic {
            let tickets = match rarity {
                5 => 100,
                4 => 50,
                3 => 5,
                2 => 1,
                _ => 0,
            };
            push_grant(
                state,
                package,
                now,
                &mut items,
                CLASSIC_TICKET_ID,
                tickets,
                CLASSIC_TICKET_TYPE,
            )?;
        } else {
            // 标准与中坚获取次数不互通。仅中坚入职过的干员首次经公招获得时，
            // 仍发上面的普通信物，但凭证按标准首获计算。
            let copies = count.saturating_sub(classic_count);
            let mul = if copies > 6 { 1.5_f64 } else { 1.0_f64 };
            match rarity {
                _ if copies == 1 && source == GrantSource::PublicRecruit => push_grant(
                    state, package, now, &mut items, HGG_VOUCHER_ID, 1, HGG_VOUCHER_TYPE,
                )?,
                5 => push_grant(
                    state,
                    package,
                    now,
                    &mut items,
                    HGG_VOUCHER_ID,
                    (10.0 * mul).ceil() as i64,
                    HGG_VOUCHER_TYPE,
                )?,
                4 => push_grant(
                    state,
                    package,
                    now,
                    &mut items,
                    HGG_VOUCHER_ID,
                    (5.0 * mul).ceil() as i64,
                    HGG_VOUCHER_TYPE,
                )?,
                3 => push_grant(
                    state,
                    package,
                    now,
                    &mut items,
                    LGG_VOUCHER_ID,
                    30,
                    LGG_VOUCHER_TYPE,
                )?,
                2 => push_grant(
                    state,
                    package,
                    now,
                    &mut items,
                    LGG_VOUCHER_ID,
                    5,
                    LGG_VOUCHER_TYPE,
                )?,
                _ => push_grant(
                    state,
                    package,
                    now,
                    &mut items,
                    LGG_VOUCHER_ID,
                    1,
                    LGG_VOUCHER_TYPE,
                )?,
            }
        }
        inst_id
    };

    // 任务事件：新获得干员可能补齐某个势力（GainTeamChar，guide_43/guide_48）。
    if is_new {
        crate::mission::on_gain_team_char(state, package, char_id)?;
    }

    Ok(CharGetOutcome {
        char_inst_id,
        char_id: char_id.to_string(),
        is_new,
        potent,
        items,
    })
}
