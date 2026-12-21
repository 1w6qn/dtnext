use dtnext_data::Package;
use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::item::{buy_ap_daily_limit, current_ap, grant_ap, Resource};
use dtnext_rules_core::reset::game_day_key;
use dtnext_rules_core::tables::{DISPLAY_META_CLASS, DISPLAY_META_TABLE};
use dtnext_state::{PlayerState, WalletCurrency};
use serde_json::{json, Value};

use crate::RuleError;

pub const NICKNAME_ACCEPTED: i64 = 0;
const NICKNAME_INVALID_LENGTH: i64 = 1;
const NICKNAME_SPECIAL_CHARACTER: i64 = 2;
const NICKNAME_SENSITIVE_WORD: i64 = 3;

const NICKNAME_SPECIAL_CHARS: &str = "~!@#$%^&*()_+{}|:\"<>?[]\\;',./";
const NICKNAME_SENSITIVE_WORDS: &[&str] = &["admin", "ban", "banned", "forbidden", "root"];

const DEFAULT_AP_BUY_THRESHOLD: i64 = 999;
const DEFAULT_ONE_DIAMOND_AP: i64 = 135;
const DEFAULT_AP_BUY_COST: i64 = 1;
const DEFAULT_DIAMOND_TO_SHD: i64 = 180;
pub const DIAMOND_SHARD_INSUFFICIENT_MSG: &str = "至纯源石不足，是否前往商店购买至纯源石？";

pub fn evaluate_nick_name(nick_name: &str) -> i64 {
    if nick_name.is_empty() {
        return NICKNAME_INVALID_LENGTH;
    }
    let lower = nick_name.to_lowercase();
    if NICKNAME_SENSITIVE_WORDS.contains(&lower.as_str()) {
        return NICKNAME_SENSITIVE_WORD;
    }
    if nick_name.chars().any(|ch| NICKNAME_SPECIAL_CHARS.contains(ch)) {
        return NICKNAME_SPECIAL_CHARACTER;
    }
    if nick_name.chars().count() > 16 {
        return NICKNAME_INVALID_LENGTH;
    }
    NICKNAME_ACCEPTED
}

pub fn change_secretary(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    skin_id: &str,
) -> Result<bool, RuleError> {
    let key = char_inst_id.to_string();
    let Some(_) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
        return Ok(false);
    };
    let package = package.ok_or_else(|| RuleError::internal("内容包未加载，无法校验秘书皮肤"))?;
    let char_id = crate::char_rotation::secretary_profile(state, package, char_inst_id, skin_id)?;
    state.set_value(&["status", "secretary"], Value::String(char_id))?;
    state.set_value(
        &["status", "secretarySkinId"],
        Value::String(skin_id.to_string()),
    )?;
    Ok(true)
}

// 无起始时间的头像也可能属于活动，只有 DEFAULT 组在创建时发放。
pub(crate) fn initialize_default_avatars(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(data) = package
        .root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS)
        .and_then(|root| root.table("PlayerAvatarData"))
    else {
        return Ok(());
    };
    let (Some(default), Some(list)) = (data.str("DefaultAvatarId"), data.list("AvatarList")) else {
        return Ok(());
    };
    struct DefaultIcons(Vec<(String, i64)>);
    let icons = package.cached_projection(|| {
        DefaultIcons(list.records().filter_map(|row| {
            let group = package.enum_name("enum__Torappu_PlayerAvatarGroupType", row.i64("AvatarType")?)?;
            let id = row.str("AvatarId")?;
            (group == "DEFAULT" && !id.is_empty()
                && !row.bool("IsSecret").unwrap_or_default()
                && !row.bool("AvatarLimit").unwrap_or_default())
                .then(|| (id.to_owned(), row.i64("AvatarStartTs").unwrap_or_default()))
        }).collect())
    });
    if icons.0.iter().any(|(id, since)| id == default && *since <= now) {
        for (id, since) in &icons.0 {
            if *since <= now && !state.contains(&["avatar", "avatar_icon", id]) {
                dtnext_rules_core::item::grant(state, Some(package), now, id, "PLAYER_AVATAR", 1)?;
            }
        }
    }
    Ok(())
}

pub fn change_avatar(
    state: &mut PlayerState,
    package: Option<&Package>,
    avatar_type: &str,
    avatar_id: &str,
) -> Result<(), RuleError> {
    let package = package.ok_or_else(|| RuleError::internal("内容包未加载，无法校验头像"))?;
    if !matches!(avatar_type, "NONE" | "ASSISTANT" | "ICON" | "DEFAULT") {
        return Err(RuleError::bad_request("未知头像类型"));
    }
    let Some(assistant) = avatar_assistant(package, avatar_id) else {
        return Err(RuleError::bad_request(format!("未知头像: {avatar_id}")));
    };
    if (avatar_type == "ASSISTANT") != assistant {
        return Err(RuleError::bad_request("头像类型与头像不匹配"));
    }
    if !assistant && !state.contains(&["avatar", "avatar_icon", avatar_id]) {
        return Err(RuleError::bad_request("头像尚未解锁"));
    }
    state.set_value(
        &["status", "avatar"],
        json!({ "type": avatar_type, "id": avatar_id }),
    )?;
    Ok(())
}

pub fn avatar_known(package: &Package, avatar_id: &str) -> bool {
    avatar_assistant(package, avatar_id).is_some()
}

fn avatar_assistant(package: &Package, avatar_id: &str) -> Option<bool> {
    let avatar = package.root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS)?
        .table("PlayerAvatarData")?.list("AvatarList")?.find_by_str("AvatarId", avatar_id)?;
    Some(avatar.i64("AvatarType") == Some(1))
}

pub fn change_resume(state: &mut PlayerState, resume: &str) -> Result<(), RuleError> {
    state.set_value(&["status", "resume"], Value::from(resume))?;
    Ok(())
}

pub fn bind_nick_name(state: &mut PlayerState, nick_name: &str) -> Result<i64, RuleError> {
    let result = evaluate_nick_name(nick_name);
    if result != NICKNAME_ACCEPTED {
        return Ok(result);
    }
    if super::onboarding::started(state) {
        if nick_name.trim().is_empty() || nick_name.chars().any(char::is_control) {
            return Ok(NICKNAME_INVALID_LENGTH);
        }
        if let Some(existing) = state.get_str(&["status", "nickName"]).filter(|name| !name.is_empty()) {
            if existing == nick_name {
                return Ok(NICKNAME_ACCEPTED);
            }
            return Err(RuleError::bad_request("角色已命名，请使用改名卡"));
        }
    }
    state.set_value(&["status", "nickName"], Value::from(nick_name))?;
    Ok(NICKNAME_ACCEPTED)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenameOutcome {
    pub result: i64,
}

pub fn use_rename_card(
    package: &Package,
    state: &mut PlayerState,
    now: i64,
    item_id: &str,
    inst_id: Option<&str>,
    nick_name: &str,
) -> Result<RenameOutcome, RuleError> {
    let (item_type, _) = dtnext_rules_core::item::item_meta(package, item_id)?;
    if item_type != "RENAMING_CARD" && item_type != "RENAMING_CARD_2" {
        return Err(RuleError::bad_request(format!(
            "该物品不是改名卡：{item_id}"
        )));
    }
    let result = evaluate_nick_name(nick_name);
    if result != NICKNAME_ACCEPTED {
        return Ok(RenameOutcome { result });
    }
    dtnext_rules_core::item::consumable::check_expiry(state, item_id, inst_id, now)?;
    Resource::of(&item_type, item_id, inst_id)
        .debit(state, Some((package, now)), item_id, 1)?;
    state.set_value(&["status", "nickName"], Value::from(nick_name))?;
    Ok(RenameOutcome {
        result: NICKNAME_ACCEPTED,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuyApOutcome {
    pub allowed: bool,
    pub ap: i64,
}

/// 购买理智可以超过 maxAp，但整笔回复不得超过 ApBuyThreshold。
pub fn buy_ap(
    package: Option<&Package>,
    state: &mut PlayerState,
    now: i64,
) -> Result<BuyApOutcome, RuleError> {
    let one_diamond_ap = constant(package, "OneDiamondAp")
        .unwrap_or(DEFAULT_ONE_DIAMOND_AP)
        .max(1);
    let threshold = constant(package, "ApBuyThreshold")
        .unwrap_or(DEFAULT_AP_BUY_THRESHOLD)
        .max(1);
    let ap = current_ap(state, package, now);
    if ap.saturating_add(one_diamond_ap) > threshold {
        return Ok(BuyApOutcome { allowed: false, ap });
    }
    let mut next = state.fork();
    if let Some(limit) = package.and_then(buy_ap_daily_limit) {
        let reset = state.get_i64(&["status", "lastRefreshTs"])
            .is_some_and(|last| last > 0 && game_day_key(last) < game_day_key(now));
        let remain = if reset {
            next.set_i64(&["status", "lastRefreshTs"], now)?;
            limit
        } else {
            state.get_i64(&["status", "buyApRemainTimes"]).unwrap_or(limit)
        };
        if remain <= 0 {
            return Ok(BuyApOutcome { allowed: false, ap });
        }
        next.set_i64(&["status", "buyApRemainTimes"], remain - 1)?;
    }
    let cost = constant(package, "ApBuyCost")
        .unwrap_or(DEFAULT_AP_BUY_COST)
        .max(1);
    if state.wallet_balance(WalletCurrency::AndroidDiamond) < cost {
        return Err(RuleError::bad_request("至纯源石不足"));
    }
    Resource::Wallet(WalletCurrency::AndroidDiamond)
        .debit(&mut next, package.map(|pkg| (pkg, now)), "至纯源石", cost)?;
    let ap = grant_ap(&mut next, package, now, one_diamond_ap)?;
    *state = next;
    Ok(BuyApOutcome { allowed: true, ap })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiamondShardOutcome {
    Insufficient,
    Ok { shard: i64 },
}

pub fn exchange_diamond_shard(
    package: Option<&Package>,
    state: &mut PlayerState,
    count: i64,
) -> Result<DiamondShardOutcome, RuleError> {
    if count <= 0 {
        return Err(RuleError::bad_request("非法参数"));
    }
    if state.wallet_balance(WalletCurrency::AndroidDiamond) < count {
        return Ok(DiamondShardOutcome::Insufficient);
    }
    let rate = constant(package, "DiamondToShdRate")
        .unwrap_or(DEFAULT_DIAMOND_TO_SHD)
        .max(1);
    let amount = count.checked_mul(rate)
        .ok_or_else(|| RuleError::bad_request("兑换数量超出上限"))?;
    let mut next = state.fork();
    Resource::Wallet(WalletCurrency::AndroidDiamond).debit(&mut next, None, "至纯源石", count)?;
    let added = Resource::Wallet(WalletCurrency::DiamondShard).credit(&mut next, amount)?;
    *state = next;
    Ok(DiamondShardOutcome::Ok { shard: added })
}

fn constant(package: Option<&Package>, field: &str) -> Option<i64> {
    let package = package?;
    package
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?
        .i64(field)
}
