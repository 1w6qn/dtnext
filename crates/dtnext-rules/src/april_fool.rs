//! 愚人节活动：官方 ActivityTable.ActFunData、PlayerActFun3..7 与客户端 Lua 契约。
//! 开战和结算使用独立凭证；战报沿用客户端 AES 协议，不能经普通关卡入口发奖。
//! 所有操作在候选态执行，分片将已提交的分区结果写入 WAL，不在恢复时重算随机结果。

mod achievements;
mod act4;
mod battles;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::grant::{grant_rewards_with_chars, RewardBundle};
use crate::RuleError;

const FAMILIES: [&str; 5] = ["act3fun", "act4fun", "act5fun", "act6fun", "act7fun"];

pub(super) fn fun_data(package: &Package) -> Result<Record<'_>, RuleError> {
    package
        .root_record("activity_table", "clz_Torappu_ActivityTable")
        .and_then(|root| root.table("ActFunData"))
        .ok_or_else(|| RuleError::internal("内容包缺少愚人节活动定义"))
}

fn entry<'a>(record: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    let list = record.list(field)?;
    (0..list.len()).find_map(|i| {
        let item = list.table(i)?;
        (item.str("Key") == Some(key)).then_some(item)
    })
}

pub(super) fn dict<'a>(record: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    entry(record, field, key)?.table("Value")
}

pub(super) fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, RuleError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("{key} 必须是非空字符串")))
}

pub(super) fn integer(value: &Value, key: &str) -> Result<i64, RuleError> {
    value
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::bad_request(format!("{key} 必须是整数")))
}

fn window(package: &Package, family: &str, now: i64, reward: bool) -> bool {
    let Some(info) = package.record("activity_table", "BasicInfo", family) else {
        return false;
    };
    if info
        .i64("Type")
        .and_then(|ty| package.enum_name("enum__Torappu_ActivityType", ty))
        != Some("APRIL_FOOL")
    {
        return false;
    }
    let Some(first_start) = info
        .i64("StartTime")
        .filter(|start| *start >= 0 && *start <= now)
    else {
        return false;
    };
    // PRTS《四月辑录》：往年愚人节玩法在后续年份的愚人节活动中复刻。
    // https://prts.wiki/w/四月辑录
    // 复用内容包已登记的后续窗口，不根据系统年份虚构每年开放日期；
    // 首次上线之前的玩法仍不可用，普通窗口与领奖截止也分别读取。
    FAMILIES.iter().any(|event| {
        let Some(info) = package.record("activity_table", "BasicInfo", event) else {
            return false;
        };
        if info
            .i64("Type")
            .and_then(|ty| package.enum_name("enum__Torappu_ActivityType", ty))
            != Some("APRIL_FOOL")
        {
            return false;
        }
        let (Some(start), Some(end)) = (
            info.i64("StartTime"),
            info.i64(if reward { "RewardEndTime" } else { "EndTime" }),
        ) else {
            return false;
        };
        start >= first_start && end >= start && now >= start && now <= end
    })
}

fn initialize(state: &mut PlayerState, package: &Package, family: &str) -> Result<(), RuleError> {
    let value = match family {
        "act3fun" | "act7fun" => json!({"stages":{}}),
        "act4fun" => return act4::initialize(state, package),
        "act5fun" => json!({"stageState":{},"highScore":0}),
        "act6fun" => json!({"stages":{},"recvList":[]}),
        _ => return Err(RuleError::bad_request("未知愚人节活动")),
    };
    if state.get(&["aprilFool", family]).is_none() {
        state.set_value(&["aprilFool", family], value)?;
    }
    let stages = fun_data(package)?
        .list("Stages")
        .ok_or_else(|| RuleError::internal("内容包缺少愚人节关卡"))?;
    for index in 0..stages.len() {
        let Some(item) = stages.table(index) else {
            continue;
        };
        let Some(id) = item
            .str("Key")
            .filter(|id| id.starts_with(&format!("{family}_")))
        else {
            continue;
        };
        let field = if family == "act5fun" {
            "stageState"
        } else {
            "stages"
        };
        if state.get(&["aprilFool", family, field, id]).is_some() {
            continue;
        }
        let Some(stage) = item.table("Value") else {
            continue;
        };
        if !unlocked(state, family, stage) {
            continue;
        }
        if battles::check_stage(state, package, family, id).is_err() {
            continue;
        }
        let value = match family {
            "act3fun" => json!({"state":0,"scores":[]}),
            "act6fun" => json!({"stageId":id,"state":0,"speedrunning":0,"achievements":{}}),
            _ => json!(0),
        };
        state.set_value(&["aprilFool", family, field, id], value)?;
    }
    Ok(())
}

fn stage_state(state: &mut PlayerState, family: &str, stage: &str) -> i64 {
    match family {
        "act5fun" => state.get_i64(&["aprilFool", family, "stageState", stage]),
        "act7fun" => state.get_i64(&["aprilFool", family, "stages", stage]),
        _ => state.get_i64(&["aprilFool", family, "stages", stage, "state"]),
    }
    .unwrap_or(0)
}

fn unlocked(state: &mut PlayerState, family: &str, stage: Record<'_>) -> bool {
    let Some(conditions) = stage.list("UnlockCondition") else {
        return true;
    };
    (0..conditions.len()).all(|i| {
        conditions.table(i).is_some_and(|condition| {
            let Some(id) = condition.str("StageId") else {
                return false;
            };
            id.starts_with(&format!("{family}_"))
                && condition
                    .i64("CompleteState")
                    .is_some_and(|required| stage_state(state, family, id) >= required)
        })
    })
}

/// 同步只投影开关，且仅初始化处于开放窗口的官方活动；不清除历史进度。
pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    for family in FAMILIES {
        if package
            .record("activity_table", "BasicInfo", family)
            .is_none()
        {
            continue;
        }
        let open = window(package, family, now, false);
        state.set_value(&["activity", "APRIL_FOOL", family, "isOpen"], json!(open))?;
        if open {
            initialize(state, package, family)?;
        }
    }
    Ok(())
}

/// 返回业务字段；playerDataDelta 的消费与 WAL 提交由分片负责。
pub fn execute(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    family: &str,
    action: &str,
    args: &Value,
    battle_id: &str,
) -> Result<Value, RuleError> {
    if !FAMILIES.contains(&family) || !args.is_object() {
        return Err(RuleError::bad_request("无效的愚人节请求"));
    }
    let package = package.ok_or_else(|| RuleError::internal("内容包未加载"))?;
    let reward = matches!(action, "recvReward" | "recvMission");
    if !window(package, family, now, reward) {
        return Err(RuleError::bad_request("愚人节活动未开放或已结束"));
    }
    let mut staged = state.fork();
    initialize(&mut staged, package, family)?;
    let result = match action {
        "battleStart" => start(&mut staged, package, now, family, args, battle_id)?,
        "battleFinish" => finish(&mut staged, package, now, family, args)?,
        "recvReward" if family == "act6fun" => {
            battles::receive_reward(&mut staged, package, now, args)?
        }
        "liveSettle" | "recvMission" if family == "act4fun" => {
            act4::command(&mut staged, package, now, action, args)?
        }
        _ => return Err(RuleError::bad_request("未知愚人节操作")),
    };
    *state = staged;
    Ok(result)
}

fn start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    family: &str,
    args: &Value,
    battle_id: &str,
) -> Result<Value, RuleError> {
    let id = text(args, "stageId")?;
    let stage = dict(fun_data(package)?, "Stages", id)
        .filter(|_| id.starts_with(&format!("{family}_")))
        .ok_or_else(|| RuleError::bad_request("关卡不属于此愚人节活动"))?;
    if !unlocked(state, family, stage) {
        return Err(RuleError::bad_request("关卡尚未解锁"));
    }
    battles::check_stage(state, package, family, id)?;
    let login = crate::tower::login_time_of(state);
    state.set_value(
        &["dnExt", "aprilFool", "pending"],
        json!({
            "battleId":battle_id,"family":family,"stageId":id,"loginTime":login,"startedAt":now
        }),
    )?;
    let seq = state
        .get_i64(&["dnExt", "aprilFool", "sequence"])
        .unwrap_or(0);
    state.set_i64(
        &["dnExt", "aprilFool", "sequence"],
        seq.checked_add(1)
            .ok_or_else(|| RuleError::internal("愚人节战斗序号耗尽"))?,
    )?;
    let mut result = json!({"result":0,"battleId":battle_id});
    if family != "act6fun" {
        result.as_object_mut().unwrap().extend(
            json!({"isApProtect":false,"apFailReturn":0,
            "notifyPowerScoreNotEnoughIfFailed":false,"inApProtectPeriod":false})
            .as_object()
            .unwrap()
            .clone(),
        );
    }
    Ok(result)
}

fn finish(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    family: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let data = text(args, "data")?;
    if !args.get("battleData").is_some_and(Value::is_object) {
        return Err(RuleError::bad_request("battleData 必须是对象"));
    }
    let pending = state
        .get(&["dnExt", "aprilFool", "pending"])
        .filter(|v| v.get("family").and_then(Value::as_str) == Some(family))
        .ok_or_else(|| RuleError::bad_request("没有对应活动的待结算战斗"))?;
    let battle_id = text(&pending, "battleId")?;
    let stage_id = text(&pending, "stageId")?;
    let login = integer(&pending, "loginTime")?;
    let report = crate::tower::decrypt_battle_data(data, login)
        .map_err(|_| RuleError::bad_request("无法解密愚人节战报"))?;
    if text(&report, "battleId")? != battle_id
        || report
            .get("stageId")
            .and_then(Value::as_str)
            .is_some_and(|id| id != stage_id)
    {
        return Err(RuleError::bad_request("战报与开战凭证不符"));
    }
    let complete = integer(&report, "completeState")?;
    if !(0..=3).contains(&complete) {
        return Err(RuleError::bad_request("无效的通关状态"));
    }
    let previous = stage_state(state, family, stage_id);
    let prior_stages = if family == "act7fun" {
        state
            .object_keys(&["aprilFool", family, "stages"])
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut result = if family == "act4fun" {
        act4::battle_finish(state, package, now, stage_id, battle_id, &report, complete)?
    } else {
        battles::finish(
            state, package, now, family, stage_id, &report, complete, previous,
        )?
    };
    let field = if family == "act5fun" {
        "stageState"
    } else {
        "stages"
    };
    if matches!(family, "act5fun" | "act7fun") {
        state.set_i64(
            &["aprilFool", family, field, stage_id],
            previous.max(complete),
        )?;
    } else {
        state.set_i64(
            &["aprilFool", family, field, stage_id, "state"],
            previous.max(complete),
        )?;
    }
    state.remove_value(&["dnExt", "aprilFool", "pending"])?;
    initialize(state, package, family)?;
    if family == "act7fun" {
        let mut unlocked = state
            .object_keys(&["aprilFool", family, "stages"])
            .unwrap_or_default();
        unlocked.retain(|id| !prior_stages.contains(id));
        unlocked.sort();
        result["unlockedStages"] = json!(unlocked);
    }
    Ok(result)
}

/// 愚人节奖励中的表情套组是解锁主题，不是背包中的普通材料。
pub(super) fn grant(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<Vec<Value>, RuleError> {
    for reward in rewards {
        // 家具和头像不属于 ItemTable.Items，不能用普通物品索引把合法首通奖励拒掉。
        let known = match reward.item_type.as_str() {
            "FURN" => package
                .root_record("building_data", "clz_Torappu_BuildingData")
                .and_then(|r| r.table("CustomData"))
                .and_then(|r| dict(r, "Furnitures", &reward.id))
                .is_some(),
            "PLAYER_AVATAR" => crate::user_profile::avatar_known(package, &reward.id),
            _ => {
                package
                    .record("item_table", "Items", &reward.id)
                    .and_then(|r| r.i64("ItemType"))
                    .and_then(|t| package.enum_name(crate::item::ITEM_TYPE_ENUM, t))
                    == Some(reward.item_type.as_str())
            }
        };
        if reward.count <= 0 || !known {
            return Err(RuleError::internal("愚人节奖励定义无效"));
        }
    }
    let normal: Vec<_> = rewards
        .iter()
        .filter(|r| {
            !matches!(
                r.item_type.as_str(),
                "EMOTICON_SET" | "FAVOR_ADD_ITEM" | "ACTIVITY_POTENTIAL"
            )
        })
        .cloned()
        .collect();
    let mut outcome = grant_rewards_with_chars(state, package, now, &normal)?.reward_items;
    // 官方 ItemTable.Items[voucher_ulika].Usage：“首次获得道具时获得干员”；
    // 后续文件夹留在原生 consumable，由 charBuild/boostPotential 消耗。
    // 先处理首次获得，再发同批 FAVOR_ADD_ITEM，避免批量领奖互相阻塞。
    for reward in rewards
        .iter()
        .filter(|r| r.item_type == "ACTIVITY_POTENTIAL")
    {
        let mapping = package
            .record("item_table", "ActivityPotentialCharacters", &reward.id)
            .ok_or_else(|| RuleError::internal("活动文件夹缺少干员映射"))?;
        let char_id = mapping
            .str("CharId")
            .ok_or_else(|| RuleError::internal("活动文件夹缺少干员"))?;
        let owned = state
            .object_keys(&["troop", "chars"])
            .unwrap_or_default()
            .iter()
            .any(|key| {
                state.get_str(&["troop", "chars", key, "charId"]).as_deref() == Some(char_id)
            });
        let mut remaining = reward.count;
        let mut char_get = Value::Null;
        if !owned {
            let received = grant_rewards_with_chars(
                state,
                package,
                now,
                &[RewardBundle::new(char_id, 1, "CHAR")],
            )?;
            char_get = received
                .reward_items
                .first()
                .and_then(|item| item.get("charGet"))
                .cloned()
                .unwrap_or(Value::Null);
            remaining -= 1;
        }
        if remaining > 0 {
            grant_rewards_with_chars(
                state,
                package,
                now,
                &[RewardBundle::new(&reward.id, remaining, &reward.item_type)],
            )?;
        }
        outcome.push(
            json!({"id":reward.id,"count":reward.count,"type":reward.item_type,"charGet":char_get}),
        );
    }
    for reward in rewards.iter().filter(|r| r.item_type == "FAVOR_ADD_ITEM") {
        let mapping = package
            .record("item_table", "FavorCharacters", &reward.id)
            .ok_or_else(|| RuleError::internal("信赖道具缺少干员映射"))?;
        let char_id = mapping
            .str("CharId")
            .ok_or_else(|| RuleError::internal("信赖道具缺少干员"))?;
        let add = mapping
            .i64("FavorAddAmt")
            .filter(|n| *n > 0)
            .and_then(|n| n.checked_mul(reward.count))
            .ok_or_else(|| RuleError::internal("非法信赖增量"))?;
        let mut chars = state.object_keys(&["troop", "chars"]).unwrap_or_default();
        chars.sort();
        let key = chars
            .into_iter()
            .find(|key| {
                state.get_str(&["troop", "chars", key, "charId"]).as_deref() == Some(char_id)
            })
            .ok_or_else(|| RuleError::bad_request("请先取得信赖道具对应的干员，再领取此奖励"))?;
        let current = state
            .get_f64(&["troop", "chars", &key, "favorPoint"])
            .unwrap_or(0.0);
        let group = state
            .get_f64(&["troop", "charGroup", char_id, "favorPoint"])
            .unwrap_or(0.0);
        let base = current.max(group);
        let next =
            base.max((base + add as f64).min(crate::intimacy::load_max_favor(package) as f64));
        state.set_f64(&["troop", "chars", &key, "favorPoint"], next)?;
        state.set_f64(&["troop", "charGroup", char_id, "favorPoint"], next)?;
        outcome.push(
            json!({"id":reward.id,"count":reward.count,"type":reward.item_type,"charGet":null}),
        );
    }
    for reward in rewards.iter().filter(|r| r.item_type == "EMOTICON_SET") {
        let mut themes = state
            .get(&["emoticon", "unlockTheme"])
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        if !themes.iter().any(|v| v.as_str() == Some(&reward.id)) {
            themes.push(json!(reward.id));
            state.set_value(&["emoticon", "unlockTheme"], Value::Array(themes))?;
        }
        outcome.push(json!({"id":reward.id,"count":reward.count,"type":reward.item_type}));
    }
    Ok(outcome)
}
