//! 个人资料、昵称、理智购买和源石兑换。

use dtnext_data::Package;
use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::tables::{DISPLAY_META_CLASS, DISPLAY_META_TABLE};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::item::{grant_ap, UseItemRequest};
use crate::RuleError;


/// 昵称可用（evaluateNickName 的结果码 0）。
pub const NICKNAME_ACCEPTED: i64 = 0;

/// 昵称非法字符集（与参考实现逐字一致）。
const NICKNAME_SPECIAL_CHARS: &str = "~!@#$%^&*()_+{}|:\"<>?[]\\;',./";

/// 昵称敏感词（小写比较）。
const NICKNAME_SENSITIVE_WORDS: &[&str] = &["admin", "ban", "banned", "forbidden", "root"];

/// 每日购买理智次数（仅在旧版内容包 BuyApTimeNoLimitFlag=false 时生效；参考实现 dailyRefresh 常量）。
const BUY_AP_DAILY_LIMIT: i64 = 10;
const DEFAULT_AP_BUY_THRESHOLD: i64 = 999;
const DEFAULT_ONE_DIAMOND_AP: i64 = 135;
const DEFAULT_AP_BUY_COST: i64 = 1;
const DEFAULT_DIAMOND_TO_SHD: i64 = 180;
/// 源石碎片兑换不足时的业务文案（与参考实现逐字一致）。
pub const DIAMOND_SHARD_INSUFFICIENT_MSG: &str = "至纯源石不足，是否前往商店购买至纯源石？";

/// 昵称结果码按优先级从低到高依次为通过 (0)、空或超长 (1)、特殊字符 (2)、敏感词 (3)。
pub fn evaluate_nick_name(nick_name: &str) -> i64 {
    if nick_name.is_empty() {
        return 1;
    }
    let mut result = NICKNAME_ACCEPTED;
    if nick_name.chars().count() > 16 {
        result = 1;
    }
    if nick_name
        .chars()
        .any(|ch| NICKNAME_SPECIAL_CHARS.contains(ch))
    {
        result = 2;
    }
    let lower = nick_name.to_lowercase();
    if NICKNAME_SENSITIVE_WORDS.iter().any(|word| *word == lower) {
        result = 3;
    }
    result
}

/// 更换秘书干员：实例不存在时静默 no-op（返回 false）。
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

/// Only the authored DEFAULT group is granted at creation. Non-limited event
/// icons can also have no start time; timing alone is not an ownership rule.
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
        let rows = (0..list.len()).filter_map(|i| list.table(i));
        DefaultIcons(rows.filter_map(|row| {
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
                crate::item::grant(state, now, id, "PLAYER_AVATAR", 1)?;
            }
        }
    }
    Ok(())
}

/// 更换头像：id 必须命中内容包头像表；通过后整体写 status.avatar。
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
    if !assistant && state.get(&["avatar", "avatar_icon", avatar_id]).is_none() {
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
    let Some(root) = package.root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS)
    else {
        return None;
    };
    let Some(data) = root.table("PlayerAvatarData") else {
        return None;
    };
    let Some(list) = data.list("AvatarList") else {
        return None;
    };
    (0..list.len()).find_map(|index| {
        let record = list.table(index)?;
        (record.str("AvatarId") == Some(avatar_id)).then(|| record.i64("AvatarType") == Some(1))
    })
}

/// 更换简介（请求层已校验字符串；本地不声称执行官方内容审核）。
pub fn change_resume(state: &mut PlayerState, resume: &str) -> Result<(), RuleError> {
    state.set_value(&["status", "resume"], Value::String(resume.to_string()))?;
    Ok(())
}

/// 绑定昵称：返回 evaluateNickName 结果码，只有 0 才写 status.nickName。
pub fn bind_nick_name(state: &mut PlayerState, nick_name: &str) -> Result<i64, RuleError> {
    let result = evaluate_nick_name(nick_name);
    if result == NICKNAME_ACCEPTED {
        if super::onboarding::started(state) {
            if nick_name.trim().is_empty() || nick_name.chars().any(char::is_control) {
                return Ok(1);
            }
            if let Some(existing) = state.get_str(&["status", "nickName"]).filter(|name| !name.is_empty()) {
                if existing == nick_name {
                    return Ok(NICKNAME_ACCEPTED);
                }
                return Err(RuleError::bad_request("角色已命名，请使用改名卡"));
            }
        }
        state.set_value(
            &["status", "nickName"],
            Value::String(nick_name.to_string()),
        )?;
    }
    Ok(result)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenameOutcome {
    /// evaluateNickName 结果码（非 0 表示昵称被拒，此时不消耗改名卡）。
    pub result: i64,
}

/// 与绑定昵称共用判定，客户端按 result 展示拒绝原因。
pub fn use_rename_card(
    package: &Package,
    state: &mut PlayerState,
    now: i64,
    item_id: &str,
    inst_id: Option<&str>,
    nick_name: &str,
) -> Result<RenameOutcome, RuleError> {
    let (item_type, _) = crate::item::item_meta(package, item_id)?;
    if item_type != "RENAMING_CARD" && item_type != "RENAMING_CARD_2" {
        return Err(RuleError::bad_request(format!(
            "该物品不是改名卡：{item_id}"
        )));
    }
    let result = evaluate_nick_name(nick_name);
    if result != NICKNAME_ACCEPTED {
        return Ok(RenameOutcome { result });
    }
    let request = UseItemRequest {
        item_id: item_id.to_string(),
        inst_id: inst_id.map(str::to_string),
        count: 1,
    };
    crate::item::check_consumable_expiry(state, item_id, request.inst_id.as_deref(), now)?;
    crate::item::Resource::of(&item_type, item_id, request.inst_id.as_deref())
        .debit(state, Some((package, now)), item_id, 1)?;
    state.set_value(
        &["status", "nickName"],
        Value::String(nick_name.to_string()),
    )?;
    Ok(RenameOutcome {
        result: NICKNAME_ACCEPTED,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuyApOutcome {
    /// false = 不能购买（每日额度耗尽，或会溢出理智上限；回业务 result:1）。
    pub allowed: bool,
    /// 购买后的理智值（未购买时为当前值）。
    pub ap: i64,
}

/// 旧内容包有每日购买上限；共享刷新锚推进前同步重置，避免购买入口再读到新锚而漏重置。
pub(crate) fn reset_buy_ap_daily_limit(
    package: &Package,
    state: &mut PlayerState,
) -> Result<bool, RuleError> {
    if flag(Some(package), "BuyApTimeNoLimitFlag").unwrap_or(true) {
        return Ok(false);
    }
    Ok(state.set_i64(&["status", "buyApRemainTimes"], BUY_AP_DAILY_LIMIT)?)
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
    // 客户端也会按此阈值禁用购买按钮。
    let threshold = constant(package, "ApBuyThreshold")
        .unwrap_or(DEFAULT_AP_BUY_THRESHOLD)
        .max(1);
    let current_ap = crate::item::current_ap(state, now);
    if current_ap.saturating_add(one_diamond_ap) > threshold {
        return Ok(BuyApOutcome {
            allowed: false,
            ap: current_ap,
        });
    }
    let unlimited = flag(package, "BuyApTimeNoLimitFlag").unwrap_or(true);
    let mut remain = 0;
    if !unlimited {
        // 分发前通常已重置额度，直接调用时也按 04:00 切日。
        let last_refresh = state.get_i64(&["status", "lastRefreshTs"]).unwrap_or(0);
        remain = state
            .get_i64(&["status", "buyApRemainTimes"])
            .unwrap_or(BUY_AP_DAILY_LIMIT);
        if last_refresh > 0
            && (now + 4 * 3600).div_euclid(86_400) > (last_refresh + 4 * 3600).div_euclid(86_400)
        {
            remain = BUY_AP_DAILY_LIMIT;
            state.set_i64(&["status", "buyApRemainTimes"], remain)?;
            state.set_i64(&["status", "lastRefreshTs"], now)?;
        }
        if remain <= 0 {
            let ap = state.get_i64(&["status", "ap"]).unwrap_or(0);
            return Ok(BuyApOutcome { allowed: false, ap });
        }
    }
    let cost = constant(package, "ApBuyCost")
        .unwrap_or(DEFAULT_AP_BUY_COST)
        .max(1);
    let diamond = state.get_i64(&["status", "androidDiamond"]).unwrap_or(0);
    if diamond < cost {
        return Err(RuleError::bad_request("至纯源石不足"));
    }
    if !unlimited {
        state.set_i64(&["status", "buyApRemainTimes"], remain - 1)?;
    }
    crate::item::Resource::Wallet(dtnext_state::WalletCurrency::AndroidDiamond)
        .debit(state, package.map(|pkg| (pkg, now)), "至纯源石", cost)?;
    let ap = grant_ap(state, now, one_diamond_ap)?;
    Ok(BuyApOutcome { allowed: true, ap })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiamondShardOutcome {
    /// 余额不足：不写存档，响应回业务 result。
    Insufficient,
    /// 已兑换：碎片数量 = count × DiamondToShdRate。
    Ok { shard: i64 },
}

/// 兑换源石碎片（count 为正整数；不足时整笔不生效）。
pub fn exchange_diamond_shard(
    package: Option<&Package>,
    state: &mut PlayerState,
    count: i64,
) -> Result<DiamondShardOutcome, RuleError> {
    if count <= 0 {
        return Err(RuleError::bad_request("非法参数"));
    }
    let diamond = state.get_i64(&["status", "androidDiamond"]).unwrap_or(0);
    if diamond < count {
        return Ok(DiamondShardOutcome::Insufficient);
    }
    let rate = constant(package, "DiamondToShdRate")
        .unwrap_or(DEFAULT_DIAMOND_TO_SHD)
        .max(1);
    let amount = count.checked_mul(rate)
        .ok_or_else(|| RuleError::bad_request("兑换数量超出上限"))?;
    let mut next = state.fork();
    crate::item::Resource::Wallet(dtnext_state::WalletCurrency::AndroidDiamond)
        .debit(&mut next, None, "至纯源石", count)?;
    let added = crate::item::Resource::Wallet(dtnext_state::WalletCurrency::DiamondShard)
        .credit(&mut next, amount)?;
    *state = next;
    Ok(DiamondShardOutcome::Ok { shard: added })
}

fn constant(package: Option<&Package>, field: &str) -> Option<i64> {
    let package = package?;
    package
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?
        .i64(field)
}

fn flag(package: Option<&Package>, field: &str) -> Option<bool> {
    let package = package?;
    package
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?
        .bool(field)
}
