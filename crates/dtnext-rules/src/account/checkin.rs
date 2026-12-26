pub use dtnext_data::tables::CHECKIN_TABLE;
use crate::ext::{ext_get_i64, ext_set_i64};
use dtnext_data::List;
use dtnext_rules_core::favor::FavorCurve;
use dtnext_rules_core::prelude::*;

pub use dtnext_rules_core::tables::OPEN_SERVER_TABLE;
pub const CHECKIN_GROUPS: &str = "Groups";
pub const CHECKIN_MONTHLY_SUB: &str = "MonthlySubItem";
pub use dtnext_rules_core::tables::HANDBOOK_TABLE as HANDBOOK_INFO_TABLE;
pub const TEAM_MISSION_CONTAINER: &str = "TeamMissionList";
pub use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER as CHARACTERS_CONTAINER};
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;

fn current_group(package: &Package, now: i64) -> Option<(String, Record<'_>)> {
    package
        .keys(CHECKIN_TABLE, CHECKIN_GROUPS)?
        .into_iter()
        .find_map(|key| {
            let record = package.record(CHECKIN_TABLE, CHECKIN_GROUPS, &key)?;
            let start = record.i64("SignStartTime")?;
            let end = record.i64("SignEndTime")?;
            (start > 0 && (start..=end).contains(&now)).then_some((key, record))
        })
}

fn checkin_rewards(
    package: &Package,
    list: Option<List<'_>>,
    source: &str,
) -> RuleResult<Vec<RewardBundle>> {
    let list = list
        .filter(|list| !list.is_empty())
        .ok_or_else(|| RuleError::internal(format!("{source}奖励配置缺失")))?;
    RewardBundle::try_from_list(package, list)
        .map_err(|_| RuleError::internal(format!("{source}奖励配置无效")))
}

fn claim_record<'a>(
    map: &'a mut Map<String, Value>,
    key: &str,
) -> RuleResult<&'a mut Map<String, Value>> {
    map.entry(key)
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| RuleError::internal(format!("领取记录 {key} 必须是对象")))
}

fn read_partition(state: &mut PlayerState) -> Map<String, Value> {
    match state.get(&["checkIn"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

const REFRESH_DAY: &[&str] = &["checkIn", "refreshDay"];

fn refresh_day(state: &mut PlayerState) -> Option<i64> {
    ext_get_i64(state, REFRESH_DAY)
}

pub(crate) struct DailyStatus {
    pub refreshed_today: Option<bool>,
    claim_flag: Option<i64>,
}

impl DailyStatus {
    pub fn can_claim(&self) -> Option<bool> {
        self.claim_flag.map(|flag| flag == 1)
    }

    pub fn claimed_today(&self) -> bool {
        self.refreshed_today == Some(true) && self.claim_flag == Some(0)
    }
}

pub(crate) fn daily_status(state: &mut PlayerState, now: i64) -> DailyStatus {
    let day = crate::reset::game_day_key(now);
    DailyStatus {
        refreshed_today: refresh_day(state).map(|saved| saved == day),
        claim_flag: state.get_i64(&["checkIn", "canCheckIn"]),
    }
}

fn commit_day(
    state: &mut PlayerState,
    mut prepared: PlayerState,
    map: Map<String, Value>,
    day: i64,
) -> RuleResult {
    prepared.set_value(&["checkIn"], Value::Object(map))?;
    ext_set_i64(&mut prepared, REFRESH_DAY, day)?;
    *state = prepared;
    Ok(())
}

fn int_of(map: &Map<String, Value>, key: &str) -> i64 {
    map.get(key)
        .and_then(|value| value.as_i64().or_else(|| value.as_bool().map(i64::from)))
        .unwrap_or(0)
}

fn set_int(map: &mut Map<String, Value>, key: &str, value: i64) {
    map.insert(key.to_string(), Value::from(value));
}

pub(crate) fn subscription_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<Vec<RewardBundle>> {
    let start = state.get_i64_or_zero(&["status", "monthlySubscriptionStartTime"]);
    let end = state.get_i64_or_zero(&["status", "monthlySubscriptionEndTime"]);
    if start <= 0 || end <= 0 || now < start || now > end {
        return Ok(Vec::new());
    }
    let root = package
        .root(CHECKIN_TABLE)
        .or_internal("签到内容缺少月卡配置")?;
    let current_id = root
        .str("CurrentMonthlySubId")
        .or_internal("签到内容缺少当前月卡档位")?;
    // 过期内容包不能回退到最后一档，否则仍会发出月卡奖励。
    let groups = package
        .list(CHECKIN_TABLE, CHECKIN_MONTHLY_SUB, current_id)
        .or_internal("签到内容缺少月卡奖励列表")?;
    for group in groups.records() {
        let start = group.require_i64("StartTime")?;
        let end = group.require_i64("EndTime")?;
        if (start..=end).contains(&now) {
            return checkin_rewards(package, group.list("Items"), "当前月卡");
        }
    }
    Err(RuleError::internal("签到内容未覆盖当前月卡奖励时间窗"))
}

#[derive(Debug, Default)]
pub struct CheckInOutcome {
    pub sign_in: Vec<GrantedItem>,
    pub subscription: Vec<GrantedItem>,
    pub changed: bool,
}

fn prepare_day(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
) -> RuleResult<(Map<String, Value>, i64, bool)> {
    let mut map = read_partition(state);
    let stored_day = refresh_day(state);
    let day = crate::reset::game_day_key(now);
    RuleError::reject_if(
        stored_day.is_some_and(|stored| stored > day),
        "签到时间早于已记录的游戏日",
    )?;
    let stored_group = map.field_str("checkInGroupId");
    let new_group = stored_group != Some(group_id);
    if new_group {
        // 防止时钟回拨后重复领取上个月的奖励。
        if stored_group
            .and_then(|id| package.record(CHECKIN_TABLE, CHECKIN_GROUPS, id))
            .and_then(|record| record.i64("SignStartTime"))
            .is_some_and(|start| start > now)
        {
            return Err(RuleError::bad_request("签到时间早于存档中的签到组"));
        }
        map.insert("checkInGroupId".to_string(), Value::String(group_id.into()));
        map.insert("checkInHistory".to_string(), Value::Array(Vec::new()));
        set_int(&mut map, "checkInRewardIndex", 0);
        set_int(&mut map, "canCheckIn", 1);
    } else if stored_day.is_some_and(|stored| stored < day) && int_of(&map, "canCheckIn") != 1 {
        // 未领取的档位保留；跨越多个游戏日也只推进下一档，不补签漏掉的日子。
        set_int(&mut map, "canCheckIn", 1);
        let next = int_of(&map, "checkInRewardIndex").saturating_add(1).max(0);
        set_int(&mut map, "checkInRewardIndex", next);
    }
    let progress = project_newbie_login(state, package, now, &mut map)?;
    Ok((map, day, progress || new_group || stored_day != Some(day)))
}

pub fn refresh_daily(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let (group_id, _) = some_or!(current_group(package, now), return Ok(()));
    // 时钟倒流时保留已投影的状态，照常允许客户端同步其他分区。
    let Ok((map, day, changed)) = prepare_day(state, package, now, &group_id) else {
        return Ok(());
    };
    if changed {
        let prepared = state.fork();
        commit_day(state, prepared, map, day)?;
    }
    Ok(())
}

pub fn check_in(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<CheckInOutcome> {
    let (group_id, group) =
        current_group(package, now).or_internal("签到内容未覆盖当前时间，请更新内容包")?;
    let (mut map, day, changed) = prepare_day(state, package, now, &group_id)?;

    if int_of(&map, "canCheckIn") != 1 {
        if changed {
            let prepared = state.fork();
            commit_day(state, prepared, map, day)?;
        }
        return Ok(CheckInOutcome {
            changed,
            ..CheckInOutcome::default()
        });
    }

    let index = int_of(&map, "checkInRewardIndex");
    let reward = usize::try_from(index)
        .ok()
        .and_then(|index| group.list("Items")?.table(index))
        .and_then(|item| {
            let id = item.nonempty_str("ItemId")?;
            let count = item.i64("Count").filter(|count| *count > 0)?;
            let ty = package
                .enum_name(ITEM_TYPE_ENUM, item.i64("ItemType")?)
                .filter(|ty| *ty != "NONE")?;
            Some(RewardBundle::new(id, count, ty))
        })
        .or_internal("签到奖励档位无效")?;
    let subscription = subscription_rewards(state, package, now)?;
    let show_count = int_of(&map, "showCount").max(0).saturating_add(1);
    set_int(&mut map, "showCount", show_count);
    set_int(&mut map, "checkInRewardIndex", index);
    set_int(&mut map, "canCheckIn", 0);
    map.entry("checkInHistory")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .or_internal("签到历史必须是数组")?
        .push(Value::from(0));

    let mut prepared = state.fork();
    let sign_in = crate::grant_rewards(&mut prepared, Some(package), now, &[reward])?;
    RuleError::internal_if(sign_in.is_empty(), "签到奖励未实际发放")?;
    let mut subscription_items =
        crate::grant_rewards(&mut prepared, Some(package), now, &subscription)?;
    if let Some((definition, _, _, end)) = new_pack_def(&mut prepared, package, now) {
        if now < end
            && definition
                .nonempty_str("BindGpgoodId")
                .is_some_and(|id| pack_bought(&mut prepared, id))
        {
            if let Some(history) = map.get("newbiePackage") {
                let items = release_newbie_days(&mut prepared, package, now, definition, history)?;
                dtnext_rules_core::reward::merge_items(&mut subscription_items, items);
            }
        }
    }
    crate::retro_refresh::claim_on_checkin(&mut prepared, package, now)?;
    commit_day(state, prepared, map, day)?;
    Ok(CheckInOutcome {
        sign_in,
        subscription: subscription_items,
        changed: true,
    })
}

pub fn long_term_check_in_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
) -> RuleResult<Vec<GrantedItem>> {
    let group_id = group_id.trim();
    RuleError::reject_if(group_id.is_empty(), "缺少累计签到档位")?;
    let Some(data) = package
        .root(OPEN_SERVER_TABLE)
        .and_then(|root| root.table("LongTermCheckInData"))
    else {
        return Ok(Vec::new());
    };
    let Some(group) = data
        .list("GroupList")
        .and_then(|groups| groups.find_by_str("GroupId", group_id))
    else {
        return Ok(Vec::new());
    };
    let starts = [
        data.table("ConstData").or_internal("长期签到常量缺失")?.require_i64("StartTs")?,
        group.require_i64("StartTs")?,
    ];
    if starts
        .into_iter()
        .any(|start| start > 0 && now < start)
    {
        return Ok(Vec::new());
    }
    let need_level = group.require_i64("Level")?.max(0);
    let need_days = group.require_i64("Days")?.max(0);
    let level = state.get_i64(&["status", "level"]).unwrap_or(1);
    let mut map = read_partition(state);
    if level < need_level || int_of(&map, "showCount").max(0) < need_days {
        return Ok(Vec::new());
    }
    let record = claim_record(&mut map, "longTermRecvRecord")?;
    if record.contains_key(group_id) {
        return Ok(Vec::new());
    }
    let rewards = checkin_rewards(package, group.list("RewardList"), "累计签到")?;
    let mut prepared = state.fork();
    let items = crate::grant_rewards(&mut prepared, Some(package), now, &rewards)?;
    RuleError::internal_if(items.is_empty(), "累计签到奖励未实际发放")?;
    record.insert(group_id.to_string(), Value::from(1));
    prepared.set_value(&["checkIn"], Value::Object(map))?;
    *state = prepared;
    Ok(items)
}

pub fn team_collection_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward_id: &str,
) -> RuleResult<Vec<GrantedItem>> {
    let Some(mission) = package.record(HANDBOOK_INFO_TABLE, TEAM_MISSION_CONTAINER, reward_id)
    else {
        return Ok(Vec::new());
    };
    let need = mission
        .i64("FavorPoint")
        .or_internal("团队收集任务缺少信赖要求")?;
    let power_id = mission
        .nonempty_str("PowerId")
        .or_internal("团队收集任务缺少阵营")?;
    let item = mission.table("Item").or_internal("团队收集奖励配置缺失")?;
    let reward = RewardBundle::try_from_record(package, item, |id| !id.is_empty())
        .map_err(|_| RuleError::internal("团队收集奖励配置无效"))?;

    let mut collection = match state.get(&["collectionReward"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let team = claim_record(&mut collection, "team")?;
    if team.contains_key(reward_id) {
        return Ok(Vec::new());
    }

    let total = favor_total(state, package, power_id)?;
    if total < need {
        return Ok(Vec::new());
    }

    team.insert(reward_id.to_string(), Value::from(1));
    state.try_update(|prepared| {
        let items = crate::grant_rewards(prepared, Some(package), now, &[reward])?;
        RuleError::internal_if(items.is_empty(), "团队收集奖励未实际发放")?;
        prepared.set_value(&["collectionReward"], Value::Object(collection))?;
        Ok(items)
    })
}

// PC 按显示信赖百分比累加。TraverseCharForceId 只排除 HandbookDict.IsLimited 模板，不能合并整个 SpCharGroups。
fn favor_total(state: &mut PlayerState, package: &Package, power_id: &str) -> RuleResult<i64> {
    let curve = FavorCurve::from_package(package)?;
    let chars = some_or!(state.object_rows(&["troop", "chars"]), return Ok(0));
    let mut best = std::collections::BTreeMap::<String, i64>::new();
    for (_, row) in chars {
        let char_id = some_or!(row.get_str("charId").map(|id| id.into_owned()), continue);
        let favor = row.get_f64("favorPoint").unwrap_or(0.0).max(0.0).floor() as i64;
        best.entry(char_id)
            .and_modify(|value| *value = (*value).max(favor))
            .or_insert(favor);
    }
    let mut total = 0;
    for (char_id, favor) in best {
        if belongs_to_power(package, &char_id, power_id) {
            total += curve.percent(favor);
        }
    }
    Ok(total)
}

fn belongs_to_power(package: &Package, char_id: &str, power_id: &str) -> bool {
    let handbook = some_or!(
        package.record(HANDBOOK_INFO_TABLE, "HandbookDict", char_id),
        return false
    );
    if handbook.bool("IsLimited") != Some(false) {
        return false;
    }
    let record = some_or!(
        package.record(CHARACTER_TABLE, CHARACTERS_CONTAINER, char_id),
        return false
    );
    let matches = |power: Record<'_>| {
        ["NationId", "GroupId", "TeamId"]
            .into_iter()
            .any(|field| power.str(field) == Some(power_id))
    };
    matches(record) || record.table("MainPower").is_some_and(matches)
}

const NEWBIE_PURCHASE_DAYS: i64 = 14;
const DAY: i64 = 86400;

fn new_pack_def<'a>(
    state: &mut PlayerState,
    pkg: &'a Package,
    now: i64,
) -> Option<(Record<'a>, i64, i64, i64)> {
    let reg = state.get_i64_or_zero(&["status", "registerTs"]);
    if reg <= 0 || reg > now {
        return None;
    }
    let root = pkg.root(OPEN_SERVER_TABLE)?;
    let row = root
        .records("NewbieCheckInPackageList")
        .filter(|r| {
            r.i64("StartTime")
                .zip(r.i64("EndTime"))
                .is_some_and(|(s, e)| (s..=e).contains(&now))
                && r.i64("TrigStartTime")
                    .zip(r.i64("TrigEndTime"))
                    .is_some_and(|(s, e)| (s..=e).contains(&reg))
        })
        .max_by_key(|r| r.i64("TrigStartTime"))?;
    let stop = reg.checked_add(NEWBIE_PURCHASE_DAYS * DAY)?;
    let end = reg.checked_add(row.i64("CheckInDuration")?.checked_mul(DAY)?)?;
    Some((row, reg, stop, end))
}

fn pack_bought(state: &mut PlayerState, id: &str) -> bool {
    state
        .get(&["shop", "GP", "oneTime", "info"])
        .is_some_and(|list| {
            list.array_items().any(|row| {
                row.field_str("id") == Some(id) && row.field_i64("count").is_some_and(|n| n > 0)
            })
        })
}
pub(crate) fn newbie_offer<'a>(
    state: &mut PlayerState,
    pkg: &'a Package,
    now: i64,
    id: &str,
) -> Option<(Record<'a>, i64)> {
    let (row, _, stop, end) = new_pack_def(state, pkg, now)?;
    (row.str("BindGpgoodId") == Some(id) && now < stop && now < end && !pack_bought(state, id))
        .then_some((row, stop))
}

fn project_newbie_login(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    map: &mut Map<String, Value>,
) -> RuleResult<bool> {
    let Some((def, reg, stop, end)) = new_pack_def(state, pkg, now) else {
        return Ok(false);
    };
    let group = def
        .nonempty_str("GroupId")
        .or_internal("新人累计登录组缺少标识")?;
    let key = "newbiePackage";
    if now >= end {
        if let Some(p) = map
            .get_mut(key)
            .filter(|v| v.field_str("groupId") == Some(group))
        {
            if p["open"].as_i64() == Some(1) || p["open"].as_bool() == Some(true) {
                p["open"] = json!(0);
                return Ok(true);
            }
        }
        return Ok(false);
    }
    let mut current = map
        .get(key)
        .filter(|v| v.field_str("groupId") == Some(group))
        .cloned()
        .unwrap_or_else(
            || json!({"groupId":group,"open":1,"stopSale":stop,"finish":end,"checkInHistory":[]}),
        );
    let history = current["checkInHistory"]
        .as_array_mut()
        .or_internal("新人补给签到历史不是数组")?;
    // Only record a login observed today. Do not infer missing days from account age.
    let day = crate::reset::game_day_key(now);
    if history.len() < def.require_i64("TotalCheckInDay")?.max(0) as usize
        && !history
            .iter()
            .filter_map(Value::as_i64)
            .any(|ts| ts >= reg && crate::reset::game_day_key(ts) == day)
    {
        history.push(json!(now));
    }
    current["open"] = json!(1);
    current["stopSale"] = json!(stop);
    current["finish"] = json!(end);
    if map.get(key) == Some(&current) {
        return Ok(false);
    }
    map.insert(key.into(), current);
    Ok(true)
}

fn release_newbie_days(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    def: Record<'_>,
    history: &Value,
) -> RuleResult<Vec<GrantedItem>> {
    let id = def
        .nonempty_str("GroupId")
        .or_internal("新人补给缺少组编号")?;
    let reg = state.get_i64_or_zero(&["status", "registerTs"]);
    let days: std::collections::BTreeSet<_> = history["checkInHistory"]
        .array_items()
        .filter_map(Value::as_i64)
        .filter(|t| *t >= reg && *t <= now)
        .map(crate::reset::game_day_key)
        .collect();
    let max = def.require_i64("TotalCheckInDay")?;
    let eligible = (days.len() as i64).min(max);
    // The native history is a list of observed dates, not a second copy of the settlement cursor.
    let cursor = ["checkIn", "newbiePackage", id, "deliveredDays"];
    let sent = ext_get_i64(state, &cursor).unwrap_or(0);
    if eligible <= sent {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    for i in sent + 1..=eligible {
        let rewards = def
            .list("CheckInRewardDict")
            .and_then(|entries| entries.find_by_i64("Key", i))
            .and_then(|r| r.list("Value"))
            .or_internal("新人累计登录奖励档位不完整")?;
        for wrapper in rewards.records() {
            let raw = wrapper
                .table("ItemBundle")
                .or_internal("新人累计登录奖励无物品")?;
            let bundle = RewardBundle::try_from_record(pkg, raw, |key| !key.is_empty())
                .map_err(|_| RuleError::internal("新人累计登录奖励格式错误"))?;
            let granted = crate::grant::grant_confirmed_bundle(state, Some(pkg), now, &bundle)?
                .or_internal("新人累计登录奖励无法发放")?;
            dtnext_rules_core::reward::merge_items(&mut items, granted);
        }
    }
    ext_set_i64(state, &cursor, eligible)?;
    Ok(items)
}
pub(crate) fn buy_newbie_pack(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> RuleResult<Option<Vec<GrantedItem>>> {
    let Some((def, _)) = newbie_offer(state, pkg, now, id) else {
        return Ok(None);
    };
    let mut map = read_partition(state);
    project_newbie_login(state, pkg, now, &mut map)?;
    let history = map
        .get("newbiePackage")
        .or_internal("新人累计登录记录缺失")?;
    let items = release_newbie_days(state, pkg, now, def, history)?;
    let path = ["shop", "GP", "oneTime", "info"];
    let mut info = state.get(&path).unwrap_or_else(|| json!([]));
    info.as_array_mut()
        .or_internal("组合包购买记录不是数组")?
        .push(json!({"id":id,"count":1}));
    state.set_value(&path, info)?;
    state.set_value(&["checkIn"], Value::Object(map))?;
    Ok(Some(items))
}
