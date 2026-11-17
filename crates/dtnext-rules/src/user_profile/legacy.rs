//! /user 个人资料与经济规则（changeSecretary / changeAvatar / changeResume / bindNickName /
//! useRenameCard / buyAp / exchangeDiamondShard / useItems）。
//!
//! 语义对齐参考实现（D:/develop/DoctorateTs/app/game/modules/user/）：
//! - changeSecretary：charInstId 必须存在于 troop.chars，否则静默 no-op（仍 200，不 500）；
//!   存在时写 status.secretary = 该干员的 charId、status.secretarySkinId = 请求 skinId；
//! - changeAvatar：id 必须命中 display_meta_table.playerAvatarData.avatarList[].avatarId，
//!   否则 400「未知头像」；通过后整体写 status.avatar = {type,id}（type 不校验，与参考实现一致）；
//! - changeResume：非字符串归一化为空串后写 status.resume（不再有 @ 开头后门）；
//! - bindNickName：evaluateNickName 的结果码 0 才落库，1/2/3 直接回给客户端；
//! - useRenameCard：先按昵称规则校验，通过后消耗改名卡（RENAMING_CARD/_2）并写 status.nickName；
//!   昵称被拒时只回 result 码，卡片与昵称都不动（与 bindNickName 判定同源）；
//! - buyAp：官方当前内容包 BuyApTimeNoLimitFlag=true ⇒ 不限购买次数（旧数据 false 回退每日 10 次）；
//!   购买不得使理智超过 ApBuyThreshold（999，溢出则 result:1）→ 扣 ApBuyCost 颗至纯源石 → 发放
//!   OneDiamondAp 点理智（AP_GAMEPLAY，可超过 maxAp，与参考实现同口径）；
//! - exchangeDiamondShard：余额不足回业务 result（不写存档），否则扣源石并按
//!   gamedata_const.DiamondToShdRate 发碎片；
//! - useItems：批量使用物品（先整体校验再逐项执行，任一非法即整批拒绝，不部分生效）。
//!
//! 本模块只做规则与状态写入，不碰网络/时间；响应增量由分片层编码。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::item::legacy::{check_use_item, grant_ap, use_item, GrantedItem, UseItemRequest};
use crate::RuleError;

/// 昵称可用（evaluateNickName 的结果码 0）。
pub const NICKNAME_ACCEPTED: i64 = 0;

/// 昵称非法字符集（与参考实现逐字一致）。
const NICKNAME_SPECIAL_CHARS: &str = "~!@#$%^&*()_+{}|:\"<>?[]\\;',./";

/// 昵称敏感词（小写比较）。
const NICKNAME_SENSITIVE_WORDS: &[&str] = &["admin", "ban", "banned", "forbidden", "root"];

/// 每日购买理智次数（仅在旧版内容包 BuyApTimeNoLimitFlag=false 时生效；参考实现 dailyRefresh 常量）。
const BUY_AP_DAILY_LIMIT: i64 = 10;
/// 缺少内容包配置时的兜底：理智购买上限阈值（官方 ApBuyThreshold=999，溢出即不可用）。
const DEFAULT_AP_BUY_THRESHOLD: i64 = 999;
/// 缺少内容包配置时的兜底：1 颗至纯源石换 135 理智。
const DEFAULT_ONE_DIAMOND_AP: i64 = 135;
/// 缺少内容包配置时的兜底：购买一次消耗 1 颗至纯源石。
const DEFAULT_AP_BUY_COST: i64 = 1;
/// 缺少内容包配置时的兜底：1 颗至纯源石换 180 碎片。
const DEFAULT_DIAMOND_TO_SHD: i64 = 180;
/// 源石碎片兑换不足时的业务文案（与参考实现逐字一致）。
pub const DIAMOND_SHARD_INSUFFICIENT_MSG: &str = "至纯源石不足，是否前往商店购买至纯源石？";

/// 昵称判定（0=通过；1=空/超长；2=特殊字符；3=敏感词）。
///
/// 判定顺序与参考实现一致：后者覆盖前者（超长且含特殊字符 → 2）。
pub fn evaluate_nick_name(nick_name: &str) -> i64 {
    if nick_name.is_empty() {
        return 1;
    }
    let mut result = NICKNAME_ACCEPTED;
    if nick_name.chars().count() > 16 {
        result = 1;
    }
    if nick_name.chars().any(|ch| NICKNAME_SPECIAL_CHARS.contains(ch)) {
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
    char_inst_id: i64,
    skin_id: &str,
) -> Result<bool, RuleError> {
    let key = char_inst_id.to_string();
    let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
        return Ok(false);
    };
    state.set_value(&["status", "secretary"], Value::String(char_id))?;
    state.set_value(&["status", "secretarySkinId"], Value::String(skin_id.to_string()))?;
    Ok(true)
}

/// 更换头像：id 必须命中内容包头像表；通过后整体写 status.avatar。
pub fn change_avatar(
    state: &mut PlayerState,
    package: Option<&Package>,
    avatar_type: &str,
    avatar_id: &str,
) -> Result<(), RuleError> {
    let package = package.ok_or_else(|| RuleError::internal("内容包未加载，无法校验头像"))?;
    if !avatar_known(package, avatar_id) {
        return Err(RuleError::bad_request(format!("未知头像: {avatar_id}")));
    }
    state.set_value(
        &["status", "avatar"],
        json!({ "type": avatar_type, "id": avatar_id }),
    )?;
    Ok(())
}

/// 头像 id 是否在 display_meta_table.playerAvatarData.avatarList 里。
pub fn avatar_known(package: &Package, avatar_id: &str) -> bool {
    let Some(root) = package.root_record("display_meta_table", "clz_Torappu_DisplayMetaData") else {
        return false;
    };
    let Some(data) = root.table("PlayerAvatarData") else {
        return false;
    };
    let Some(list) = data.list("AvatarList") else {
        return false;
    };
    (0..list.len()).any(|index| {
        list.table(index)
            .and_then(|record| record.str("AvatarId"))
            .is_some_and(|id| id == avatar_id)
    })
}

/// 更换简介（非字符串由调用方归一化为空串）。
pub fn change_resume(state: &mut PlayerState, resume: &str) -> Result<(), RuleError> {
    state.set_value(&["status", "resume"], Value::String(resume.to_string()))?;
    Ok(())
}

/// 绑定昵称：返回 evaluateNickName 结果码，只有 0 才写 status.nickName。
pub fn bind_nick_name(state: &mut PlayerState, nick_name: &str) -> Result<i64, RuleError> {
    let result = evaluate_nick_name(nick_name);
    if result == NICKNAME_ACCEPTED {
        state.set_value(&["status", "nickName"], Value::String(nick_name.to_string()))?;
    }
    Ok(result)
}

/// useRenameCard 的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RenameOutcome {
    /// evaluateNickName 结果码（非 0 表示昵称被拒，此时不消耗改名卡）。
    pub result: i64,
}

/// 使用改名卡：先按 evaluateNickName 校验昵称，通过后才消耗卡片本体并写
/// status.nickName；昵称被拒时原样回结果码、卡片与昵称都不动（与 bindNickName 判定
/// 同源，客户端据 result 展示失败原因）。
pub fn use_rename_card(
    package: &Package,
    state: &mut PlayerState,
    now: i64,
    item_id: &str,
    inst_id: Option<&str>,
    nick_name: &str,
) -> Result<RenameOutcome, RuleError> {
    // 只接受改名卡本体（参考实现 RENAME_CARD 白名单）：拿别的物品来改名直接拒绝。
    let (item_type, _) = crate::item::legacy::item_meta(package, item_id)?;
    if item_type != "RENAMING_CARD" && item_type != "RENAMING_CARD_2" {
        return Err(RuleError::bad_request(format!("该物品不是改名卡：{item_id}")));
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
    use_item(package, state, now, &request)?;
    state.set_value(&["status", "nickName"], Value::String(nick_name.to_string()))?;
    Ok(RenameOutcome {
        result: NICKNAME_ACCEPTED,
    })
}

/// buyAp 的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuyApOutcome {
    /// false = 不能购买（每日额度耗尽，或会溢出理智上限；回业务 result:1）。
    pub allowed: bool,
    /// 购买后的理智值（未购买时为当前值）。
    pub ap: i64,
}

/// 购买理智：官方语义 = 次数不限（BuyApTimeNoLimitFlag）+ 理智不得溢出上限阈值
/// （ApBuyThreshold=999）→ 扣源石 → 发放理智；旧内容包（flag=false）回退每日 10 次。
pub fn buy_ap(
    package: Option<&Package>,
    state: &mut PlayerState,
    now: i64,
) -> Result<BuyApOutcome, RuleError> {
    let one_diamond_ap = constant(package, "OneDiamondAp")
        .unwrap_or(DEFAULT_ONE_DIAMOND_AP)
        .max(1);
    // 官方「理智」页语义：至纯源石回复最多到 ApBuyThreshold（999），任何可能溢出的回复都
    // 无法使用（客户端购买按钮按同一阈值禁用；服务端兜底回业务结果 1，不改状态）。
    let threshold = constant(package, "ApBuyThreshold")
        .unwrap_or(DEFAULT_AP_BUY_THRESHOLD)
        .max(1);
    let current_ap = state.get_i64(&["status", "ap"]).unwrap_or(0);
    if current_ap.saturating_add(one_diamond_ap) > threshold {
        return Ok(BuyApOutcome {
            allowed: false,
            ap: current_ap,
        });
    }
    // 官方当前内容包 BuyApTimeNoLimitFlag=true：购买次数不限；只有旧版数据（false）才保留
    // 参考实现的「每日 10 次、跨天惰性重置」额度语义。
    let unlimited = flag(package, "BuyApTimeNoLimitFlag").unwrap_or(true);
    let mut remain = 0;
    if !unlimited {
        // 跨天惰性重置：参考实现的 dailyRefresh 在每次刷新时把额度置回 10；
        // 本项目没有全局日刷新钩子，因此在购买时按 lastRefreshTs 的日界判定一次。
        let last_refresh = state.get_i64(&["status", "lastRefreshTs"]).unwrap_or(0);
        remain = state
            .get_i64(&["status", "buyApRemainTimes"])
            .unwrap_or(BUY_AP_DAILY_LIMIT);
        if last_refresh > 0 && now.div_euclid(86_400) != last_refresh.div_euclid(86_400) {
            remain = BUY_AP_DAILY_LIMIT;
            state.set_i64(&["status", "buyApRemainTimes"], remain)?;
            state.set_i64(&["status", "lastRefreshTs"], now)?;
        }
        if remain <= 0 {
            let ap = state.get_i64(&["status", "ap"]).unwrap_or(0);
            return Ok(BuyApOutcome {
                allowed: false,
                ap,
            });
        }
    }
    let cost = constant(package, "ApBuyCost").unwrap_or(DEFAULT_AP_BUY_COST).max(1);
    let diamond = state.get_i64(&["status", "androidDiamond"]).unwrap_or(0);
    if diamond < cost {
        return Err(RuleError::bad_request("至纯源石不足"));
    }
    if !unlimited {
        state.set_i64(&["status", "buyApRemainTimes"], remain - 1)?;
    }
    state.set_i64(&["status", "androidDiamond"], diamond - cost)?;
    let ap = grant_ap(state, now, one_diamond_ap)?;
    Ok(BuyApOutcome { allowed: true, ap })
}

/// exchangeDiamondShard 的判定结果。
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
    let shard = state.get_i64(&["status", "diamondShard"]).unwrap_or(0);
    let added = shard.saturating_add(count.saturating_mul(rate));
    state.set_i64(&["status", "androidDiamond"], diamond - count)?;
    state.set_i64(&["status", "diamondShard"], added)?;
    Ok(DiamondShardOutcome::Ok { shard: added })
}

/// 一条批量使用物品命令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseItemCommand {
    pub item_id: String,
    pub inst_id: Option<String>,
    pub count: i64,
}

/// 解析 useItems 请求体里的 items 数组；非法结构返回 None（调用方转 400）。
pub fn parse_use_item_commands(items: &Value) -> Option<Vec<UseItemCommand>> {
    let array = items.as_array()?;
    let mut out = Vec::with_capacity(array.len());
    for entry in array {
        let item_id = entry.get("itemId")?.as_str()?.to_string();
        let count = entry.get("cnt")?.as_i64()?;
        if count <= 0 {
            return None;
        }
        let inst_id = match entry.get("instId") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.clone()),
            Some(Value::Number(number)) => Some(number.to_string()),
            _ => return None,
        };
        out.push(UseItemCommand {
            item_id,
            inst_id,
            count,
        });
    }
    Some(out)
}

/// useItems 的结果（回执里的 items 为所有礼包/理智产出之和）。
#[derive(Debug, Clone, Default)]
pub struct UseItemsOutcome {
    pub items: Vec<GrantedItem>,
}

/// 批量使用物品：先整体校验（存在性/配置/余额），再逐项执行，避免部分生效。
pub fn use_items(
    package: &Package,
    state: &mut PlayerState,
    now: i64,
    commands: &[UseItemCommand],
) -> Result<UseItemsOutcome, RuleError> {
    let mut requests = Vec::with_capacity(commands.len());
    for command in commands {
        let request = UseItemRequest {
            item_id: command.item_id.clone(),
            inst_id: command.inst_id.clone(),
            count: command.count,
        };
        check_use_item(package, state, &request)?;
        requests.push(request);
    }
    let mut outcome = UseItemsOutcome::default();
    for request in &requests {
        let used = use_item(package, state, now, request)?;
        outcome.items.extend(used.items);
    }
    Ok(outcome)
}

/// 读 gamedata_const 的整数常量（缺包/缺字段 → None）。
fn constant(package: Option<&Package>, field: &str) -> Option<i64> {
    let package = package?;
    package
        .root_record("gamedata_const", "clz_Torappu_GameDataConsts")?
        .i64(field)
}

/// 读 gamedata_const 的布尔常量（缺包/缺字段 → None）。
fn flag(package: Option<&Package>, field: &str) -> Option<bool> {
    let package = package?;
    package
        .root_record("gamedata_const", "clz_Torappu_GameDataConsts")?
        .bool(field)
}
