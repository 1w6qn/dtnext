//! 四月辑录的活动窗口、关卡进度与独立战斗凭证。

mod achievements;
mod act4;
mod act6;
mod battles;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::grant::{grant_rewards_with_chars, RewardBundle};
use crate::RuleError;

const FAMILIES: [&str; 5] = ["act3fun", "act4fun", "act5fun", "act6fun", "act7fun"];
pub(crate) const RAP_ACTIVITY: &str = "act17d7";
const RAP_STAGE: &str = "act17d7_01";

pub(crate) fn fun_data(package: &Package) -> Result<Record<'_>, RuleError> {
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

pub(crate) fn dict<'a>(record: Record<'a>, field: &str, key: &str) -> Option<Record<'a>> {
    entry(record, field, key)?.table("Value")
}

pub(crate) fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, RuleError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("{key} 必须是非空字符串")))
}

pub(crate) fn integer(value: &Value, key: &str) -> Result<i64, RuleError> {
    value
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::bad_request(format!("{key} 必须是整数")))
}

fn activity_info<'a>(package: &'a Package, family: &str) -> Option<Record<'a>> {
    let info = package.record("activity_table", "BasicInfo", family)?;
    (info
        .i64("Type")
        .and_then(|ty| package.enum_name("enum__Torappu_ActivityType", ty))
        == Some("APRIL_FOOL"))
    .then_some(info)
}

fn in_window(info: Record<'_>, now: i64, reward: bool) -> bool {
    let end = if reward { "RewardEndTime" } else { "EndTime" };
    info.i64("StartTime")
        .zip(info.i64(end))
        .is_some_and(|(start, end)| start > 0 && (start..=end).contains(&now))
}

fn window(package: &Package, family: &str, now: i64, reward: bool) -> bool {
    let Some(first_start) = activity_info(package, family).and_then(|info| info.i64("StartTime"))
    else {
        return false;
    };
    first_start > 0 && now >= first_start && archive_open(package, now, reward)
}

// 《四月辑录》复刻沿用当年活动窗口，旧活动的大厅开关仍各自按首开窗口投影。
fn archive_open(package: &Package, now: i64, reward: bool) -> bool {
    FAMILIES
        .iter()
        .filter_map(|id| activity_info(package, id))
        .any(|info| in_window(info, now, reward))
}

pub(crate) fn archive_open_since_2021(package: &Package, now: i64) -> bool {
    package
        .record("activity_table", "BasicInfo", RAP_ACTIVITY)
        .is_some_and(|info| in_window(info, now, false))
        || archive_open(package, now, false)
}

pub(crate) fn announcement_open(package: &Package, family: &str, now: i64) -> Option<bool> {
    FAMILIES
        .contains(&family)
        .then(|| window(package, family, now, false))
}

pub(crate) fn rap_stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    (stage == RAP_STAGE).then(|| archive_open_since_2021(package, now))
}

fn stage_field(family: &str) -> &str {
    if family == "act5fun" {
        "stageState"
    } else {
        "stages"
    }
}

fn initialize(state: &mut PlayerState, package: &Package, family: &str) -> Result<(), RuleError> {
    let value = match family {
        "act3fun" | "act7fun" => json!({"stages":{}}),
        "act4fun" => return act4::initialize(state, package),
        "act5fun" => json!({"stageState":{},"highScore":0}),
        "act6fun" => json!({"stages":{},"recvList":[]}),
        _ => return Err(RuleError::bad_request("未知愚人节活动")),
    };
    if state
        .get(&["aprilFool", family])
        .is_none_or(|v| v.is_null())
    {
        state.set_value(&["aprilFool", family], value)?;
    }
    let stages = fun_data(package)?
        .list("Stages")
        .ok_or_else(|| RuleError::internal("内容包缺少愚人节关卡"))?;
    let prefix = format!("{family}_");
    let field = stage_field(family);
    for index in 0..stages.len() {
        let Some(item) = stages.table(index) else {
            continue;
        };
        let Some(id) = item.str("Key").filter(|id| id.starts_with(&prefix)) else {
            continue;
        };
        let Some(stage) = item.table("Value") else {
            continue;
        };
        let path = ["aprilFool", family, field, id];
        // 投资课的辑录界面用字典全部完成判断领奖状态，挑战关锁定时也需要占位。
        if family != "act5fun" && !unlocked(state, package, family, id, stage)? {
            if matches!(family, "act6fun" | "act7fun") {
                state.remove_value_with_delta(&path)?;
            }
            continue;
        }
        if state.get(&path).is_some_and(|v| !v.is_null()) {
            continue;
        }
        let value = match family {
            "act3fun" => json!({"state":0,"scores":[]}),
            "act6fun" => json!({"stageId":id,"state":0,"speedrunning":-1,"achievements":{}}),
            _ => json!(0),
        };
        state.set_value(&path, value)?;
    }
    Ok(())
}

pub(crate) fn stage_state(state: &mut PlayerState, family: &str, stage: &str) -> i64 {
    match family {
        "act5fun" => state.get_i64(&["aprilFool", family, "stageState", stage]),
        "act7fun" => state.get_i64(&["aprilFool", family, "stages", stage]),
        _ => state.get_i64(&["aprilFool", family, "stages", stage, "state"]),
    }
    .unwrap_or(0)
}

fn unlocked(
    state: &mut PlayerState,
    package: &Package,
    family: &str,
    stage_id: &str,
    stage: Record<'_>,
) -> Result<bool, RuleError> {
    match family {
        "act5fun" => return battles::bet_unlocked(state, package, stage_id),
        "act6fun" => {
            return if stage_state(state, family, stage_id) > 0 {
                Ok(true)
            } else {
                act6::unlocked(state, package, stage_id)
            }
        }
        "act7fun" => return act7_unlocked(state, package, stage_id),
        _ => {}
    }
    let Some(conditions) = stage.list("UnlockCondition") else {
        return Ok(true);
    };
    Ok((0..conditions.len()).all(|i| {
        conditions.table(i).is_some_and(|condition| {
            let Some(id) = condition.str("StageId") else {
                return false;
            };
            id.starts_with(&format!("{family}_"))
                && condition
                    .i64("CompleteState")
                    .is_some_and(|required| stage_state(state, family, id) >= required)
        })
    }))
}

fn act7_unlocked(state: &mut PlayerState, package: &Package, id: &str) -> Result<bool, RuleError> {
    let data = fun_data(package)?
        .table("Act7FunData")
        .ok_or_else(|| RuleError::internal("缺少 Act7FunData"))?;
    let stages = data
        .list("StageAdditionMap")
        .ok_or_else(|| RuleError::internal("黑色博士坠落缺少关卡表"))?;
    if dict(data, "StageAdditionMap", id).is_none() {
        return Ok(false);
    }
    if data.table("ConstData").and_then(|c| c.str("DefaultStage")) == Some(id)
        || stage_state(state, "act7fun", id) > 0
    {
        return Ok(true);
    }
    let previous = (0..stages.len())
        .filter_map(|i| stages.table(i)?.str("Key"))
        .filter(|key| *key < id)
        .max();
    Ok(previous.is_some_and(|key| stage_state(state, "act7fun", key) >= 2))
}

fn featured(package: &Package, family: &str, now: i64) -> bool {
    activity_info(package, family).is_some_and(|info| in_window(info, now, false))
}

pub(crate) fn needs_refresh(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    FAMILIES.iter().any(|family| {
        if featured(package, family, now) {
            state.get(&["activity", "APRIL_FOOL", family, "isOpen"]) != Some(Value::Bool(true))
        } else {
            state.contains(&["activity", "APRIL_FOOL", family])
        }
    })
}

pub(crate) fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    for family in FAMILIES {
        if featured(package, family, now) {
            state.set_value(&["activity", "APRIL_FOOL", family, "isOpen"], Value::Bool(true))?;
        } else {
            state.remove_value_with_delta(&["activity", "APRIL_FOOL", family])?;
        }
        if window(package, family, now, true) {
            initialize(state, package, family)?;
        }
    }
    Ok(())
}

/// 在分片候选态执行。分片仅在规则、响应和 WAL 均成功后发布候选态。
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
    initialize(state, package, family)?;
    match action {
        "battleStart" => start(state, package, family, args, battle_id),
        "battleFinish" => finish(state, package, now, family, args),
        "recvReward" if family == "act6fun" => act6::receive_reward(state, package, now, args),
        "liveSettle" | "recvMission" if family == "act4fun" => {
            act4::command(state, package, now, action, args)
        }
        _ => Err(RuleError::bad_request("未知愚人节操作")),
    }
}

fn start(
    state: &mut PlayerState,
    package: &Package,
    family: &str,
    args: &Value,
    battle_id: &str,
) -> Result<Value, RuleError> {
    let id = text(args, "stageId")?;
    let stage = dict(fun_data(package)?, "Stages", id)
        .filter(|_| id.starts_with(&format!("{family}_")))
        .ok_or_else(|| RuleError::bad_request("关卡不属于此愚人节活动"))?;
    if !unlocked(state, package, family, id, stage)? {
        return Err(RuleError::bad_request("关卡尚未解锁"));
    }
    let login = crate::battle::report::login_time_of(state);
    state.set_value(
        &["dnExt", "aprilFool", "pending"],
        json!({
            "battleId":battle_id,"family":family,"stageId":id,"loginTime":login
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
    let battle_data = args
        .get("battleData")
        .filter(|value| value.is_object())
        .ok_or_else(|| RuleError::bad_request("battleData 必须是对象"))?;
    let pending = state
        .get(&["dnExt", "aprilFool", "pending"])
        .filter(|v| v.get("family").and_then(Value::as_str) == Some(family))
        .ok_or_else(|| RuleError::bad_request("没有对应活动的待结算战斗"))?;
    let battle_id = text(&pending, "battleId")?;
    let stage_id = text(&pending, "stageId")?;
    let login = integer(&pending, "loginTime")?;
    let mut report = crate::battle::report::decrypt_battle_data(data, login)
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
    crate::battle::report::merge_activity_battle_stats(&mut report, Some(battle_data));
    if !report["battleData"].is_object() {
        report["battleData"] = json!({});
    }
    if report["battleData"]["completeTime"].is_null() {
        if let Some(elapsed) = battle_data.get("completeTime").and_then(Value::as_i64) {
            report["battleData"]["completeTime"] = json!(elapsed);
        }
    }
    let previous = stage_state(state, family, stage_id);
    let prior_stages = if family == "act7fun" {
        state
            .object_keys(&["aprilFool", family, "stages"])
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let (mut result, complete) = match family {
        "act4fun" => act4::battle_finish(state, package, stage_id, battle_id, &report, complete)?,
        "act6fun" => (
            act6::finish(state, package, stage_id, &report, complete)?,
            complete,
        ),
        _ => battles::finish(
            state, package, now, family, stage_id, &report, complete, previous,
        )?,
    };
    let field = stage_field(family);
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
pub(crate) fn grant(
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
            "CHAR_SKIN" => package
                .record("skin_table", "CharSkins", &reward.id)
                .is_some(),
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
        outcome.push(crate::grant::grant_activity_potential(
            state, package, now, reward,
        )?);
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
