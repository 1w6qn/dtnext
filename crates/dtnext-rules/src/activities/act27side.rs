//! 火山旅梦的汐斯塔风情街、营业奖励和活动进度。

mod content;
pub(crate) mod event;
mod market;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::grant::{grant_rewards_with_chars, RewardBundle};
use crate::reset::game_day_key;
use crate::RuleError;

use content::MarketData;
use market::{Market, Phase};

pub const ORIGINAL: &str = "act27side";
pub const RERUN: &str = "act27sre";
pub const TYPE: &str = "TYPE_ACT27SIDE";
pub(crate) const SUPPLY: &str = "randomMaterial_siesta2";
pub const MAIN_ENTRY: &str = "main_01-10";
const STARTING_POINTS: i64 = 100_000;

#[derive(Debug)]
pub enum Action {
    NextDay,
    Start,
    InquirePurchase { good_id: String, shop_id: String },
    Purchase { strategy_ids: Vec<i64> },
    InquireSell,
    Sell { price: i64 },
    Settle,
}

pub struct Settlement {
    pub point_prev: i64,
    pub rewards: Vec<Value>,
}

pub struct Claim {
    pub milestone_list: Vec<String>,
    pub items: Vec<Value>,
}

pub fn is_activity(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

pub fn stage_belongs(stage: &str) -> bool {
    event::stage_belongs(stage)
}

pub fn reward_edition(package: &Package, now: i64) -> Option<&'static str> {
    content::edition(package, now, true)
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> Result<Vec<Value>, RuleError> {
    let Some(id) = content::edition(package, now, true) else {
        return Ok(Vec::new());
    };
    if !passed(state, MAIN_ENTRY) {
        return Ok(Vec::new());
    }
    crate::mission::refresh_act27side_missions(state, package, id, now)?;
    let data = MarketData::load(package, id)?;
    initialize(state, id, &data, now)?;
    let mut messages = Vec::new();
    if let Some(stage) = cleared_stage.filter(|_| content::edition(package, now, false) == Some(id))
    {
        if stage == data.entry_stage && mark_announced(state, id, "sale")? {
            messages.push(json!({"path": "act27sideUnlockSale", "payload": {"activityId": id}}));
        }
        for launch in &data.launches {
            if launch.stage == Some(stage)
                && launch.start <= now
                && mark_announced(state, id, launch.id)?
            {
                messages.push(json!({"path": "act27sideUnlockLaunch", "payload": {
                    "activityId": id, "groupId": launch.id,
                }}));
            }
        }
    }
    Ok(messages)
}

fn mark_announced(state: &mut PlayerState, id: &str, key: &str) -> Result<bool, RuleError> {
    let path = ["dnExt", ORIGINAL, id, "announced", key];
    Ok(state.set_value(&path, json!(true))?)
}

pub(crate) fn passed(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or_default()
        >= 2
}

fn supply_json() -> Value {
    json!({"id": SUPPLY, "count": 2, "type": "VOUCHER_MGACHA"})
}

fn points(state: &mut PlayerState, id: &str) -> i64 {
    state
        .get_i64(&["activity", TYPE, id, "milestone", "point"])
        .unwrap_or(STARTING_POINTS)
}

fn initialize(
    state: &mut PlayerState,
    id: &str,
    data: &MarketData<'_>,
    now: i64,
) -> Result<(), RuleError> {
    for (key, default) in [
        ("day", json!(0)),
        ("signedIn", json!(false)),
        ("stock", json!({})),
        ("reward", supply_json()),
        ("state", json!(0)),
        ("sale", Value::Null),
        ("campaignCnt", json!(0)),
    ] {
        let path = ["activity", TYPE, id, key];
        if !state.contains(&path) || (key != "sale" && state.get(&path) == Some(Value::Null)) {
            state.set_value(&path, default)?;
        }
    }
    event::sync_currency(state, id)?;
    state.set_value(&["activity", TYPE, id, "favorList"], json!(event::FAVOR))?;
    for (key, default) in [("point", json!(STARTING_POINTS)), ("got", json!([]))] {
        let path = ["activity", TYPE, id, "milestone", key];
        if state.get(&path).is_none_or(|value| value.is_null()) {
            state.set_value(&path, default)?;
        }
    }
    let mut market = load_market(state, id)?;
    if market.group_id().is_none() && market.state != Phase::BeforeSale {
        // 早期私服存档只写入了状态码，缺少可恢复的交易。
        market.state = Phase::BeforeSale;
        save_market(state, id, &market)?;
    }
    let day = state
        .get_i64(&["activity", TYPE, id, "day"])
        .unwrap_or_default();
    let calendar = game_day_key(now);
    let signed_path = ["activity", TYPE, id, "signedIn"];
    let signed_in = state.get(&signed_path) == Some(json!(true));
    let calendar_path = ["dnExt", ORIGINAL, id, "signInDate"];
    let last_signed_in = state.get_i64(&calendar_path);
    if let Some(previous) = last_signed_in {
        if previous < calendar
            && market.state == Phase::AfterSettle
            && state
                .get_i64(&["dnExt", ORIGINAL, id, "settledDay"])
                .unwrap_or(day)
                >= day
        {
            state.set_value(&signed_path, json!(false))?;
        }
    } else if signed_in {
        state.set_i64(&calendar_path, calendar)?;
    }
    if matches!(market.state, Phase::Purchase | Phase::Sell) {
        let inquire_path = ["dnExt", ORIGINAL, id, "inquireDate"];
        if state.get_i64(&inquire_path).unwrap_or(calendar) < calendar {
            market.refresh_inquiries(data.inquiries(day, points(state, id)));
            save_market(state, id, &market)?;
        }
        state.set_i64(&inquire_path, calendar)?;
    }
    Ok(())
}

fn load_market(state: &mut PlayerState, id: &str) -> Result<Market, RuleError> {
    let row = state
        .get(&["activity", TYPE, id])
        .unwrap_or_else(|| json!({}));
    let invalid = |error| RuleError::internal(format!("汐斯塔风情街存档无效：{error}"));
    let mut market: Market = serde_json::from_value(row).map_err(invalid)?;
    if let Some(hidden) = state.get(&["dnExt", ORIGINAL, id, "market"]) {
        market.hidden = serde_json::from_value(hidden).map_err(invalid)?;
    }
    Ok(market)
}

fn save_market(state: &mut PlayerState, id: &str, market: &Market) -> Result<(), RuleError> {
    let Value::Object(fields) =
        serde_json::to_value(market).map_err(|error| RuleError::internal(error.to_string()))?
    else {
        unreachable!()
    };
    for (key, value) in fields {
        let path = ["activity", TYPE, id, &key];
        if let Some(previous) = state.get(&path) {
            remove_market_keys(state, &mut path.to_vec(), &previous, &value)?;
        }
        state.set_value(&path, value)?;
    }
    state.set_value(
        &["dnExt", ORIGINAL, id, "market"],
        serde_json::to_value(&market.hidden)
            .map_err(|error| RuleError::internal(error.to_string()))?,
    )?;
    Ok(())
}

fn remove_market_keys<'a>(
    state: &mut PlayerState,
    path: &mut Vec<&'a str>,
    previous: &'a Value,
    next: &Value,
) -> Result<(), RuleError> {
    // 客户端递归合并字典，必须显式清除上一轮的预测和结算条目。
    if let (Some(previous), Some(next)) = (previous.as_object(), next.as_object()) {
        for (key, value) in previous {
            path.push(key);
            if let Some(current) = next.get(key) {
                remove_market_keys(state, path, value, current)?;
            } else {
                state.remove_value_with_delta(path)?;
            }
            path.pop();
        }
    }
    Ok(())
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    action: Action,
) -> Result<Option<Settlement>, RuleError> {
    if content::edition(package, now, false) != Some(id) || !passed(state, MAIN_ENTRY) {
        return Err(RuleError::bad_request("汐斯塔风情街当前未营业"));
    }
    let data = MarketData::load(package, id)?;
    if !passed(state, data.entry_stage) {
        return Err(RuleError::bad_request("请先完成 SL-ST-1"));
    }
    initialize(state, id, &data, now)?;
    let market = &mut load_market(state, id)?;
    let day_path = ["activity", TYPE, id, "day"];
    let day = state.get_i64(&day_path).unwrap_or_default();
    let calendar = game_day_key(now);
    let sign_in = ["dnExt", ORIGINAL, id, "signInDate"];
    let settled = ["dnExt", ORIGINAL, id, "settledDay"];
    let seed_path = ["dnExt", ORIGINAL, id, "seed"];
    let point_prev = ["dnExt", ORIGINAL, id, "pointPrev"];
    let signed_in = state.get(&["activity", TYPE, id, "signedIn"]) == Some(json!(true));
    let registered = state.get_i64(&sign_in) == Some(calendar);

    match action {
        Action::NextDay => {
            if signed_in || registered {
                return Ok(None);
            }
            market.check_next_day()?;
            if market.state == Phase::AfterSettle {
                state.set_i64(&settled, day)?;
            }
            let next = if market.state == Phase::AfterSettle {
                day.saturating_add(1)
            } else {
                day.max(1)
            };
            state.set_i64(&day_path, next)?;
            state.set_value(&["activity", TYPE, id, "signedIn"], json!(true))?;
            state.set_value(&["activity", TYPE, id, "reward"], supply_json())?;
            state.set_i64(&sign_in, calendar)?;
            return Ok(None);
        }
        Action::Start => {
            if !signed_in || day <= 0 {
                return Err(RuleError::bad_request("请先开启营业日"));
            }
            if matches!(
                market.state,
                Phase::Purchase | Phase::Sell | Phase::BeforeSettle
            ) || (market.state == Phase::AfterSettle
                && state.get_i64(&settled).unwrap_or(day) >= day)
            {
                return Ok(None);
            }
            let launch = data
                .launches
                .iter()
                .rev()
                .find(|launch| launch.available(state, now))
                .ok_or_else(|| RuleError::internal("没有可营业的商品组"))?;
            let seed = market_seed(state, id, day, now);
            market.start(
                &data.offer(launch.id)?,
                day,
                data.inquiries(day, points(state, id)),
                seed,
            )?;
            state.set_value(&seed_path, json!(seed))?;
            state.set_i64(&["dnExt", ORIGINAL, id, "inquireDate"], calendar)?;
            save_market(state, id, market)?;
            return Ok(None);
        }
        _ => {}
    }

    let group = market
        .group_id()
        .ok_or_else(|| RuleError::bad_request("请先开始营业"))?;
    let offer = data.offer(group)?;
    let seed = state
        .get(&seed_path)
        .and_then(|value| value.as_u64())
        .unwrap_or_else(|| market_seed(state, id, day, 0));
    let result = match action {
        Action::InquirePurchase { good_id, shop_id } => {
            market.inquire_purchase(&offer, &good_id, &shop_id, seed)?;
            None
        }
        Action::Purchase { strategy_ids } => {
            market.purchase(&offer, &strategy_ids, seed)?;
            None
        }
        Action::InquireSell => {
            market.inquire_sell(&offer, seed)?;
            None
        }
        Action::Sell { price } => {
            market.sell(&offer, price, seed)?;
            None
        }
        Action::Settle => {
            if state.get_i64(&settled) == Some(day) && market.state == Phase::AfterSettle {
                return Ok(Some(Settlement {
                    point_prev: state
                        .get_i64(&point_prev)
                        .unwrap_or_else(|| points(state, id)),
                    rewards: vec![supply_json()],
                }));
            }
            let profit = market
                .settle(&offer)?
                .ok_or_else(|| RuleError::bad_request("请先完成本日营业"))?;
            let previous = points(state, id);
            state.set_i64(
                &["activity", TYPE, id, "milestone", "point"],
                previous
                    .saturating_add(profit)
                    .clamp(0, i64::from(i32::MAX)),
            )?;
            let rewards = grant_rewards_with_chars(
                state,
                package,
                now,
                &[RewardBundle::new(SUPPLY, 2, "VOUCHER_MGACHA")],
            )?
            .reward_items;
            state.set_i64(&settled, day)?;
            state.set_i64(&point_prev, previous)?;
            state.set_i64(&sign_in, calendar)?;
            crate::medal_progress::settle_volcano_medals(state, package, now)?;
            Some(Settlement {
                point_prev: previous,
                rewards,
            })
        }
        Action::NextDay | Action::Start => unreachable!(),
    };
    save_market(state, id, market)?;
    Ok(result)
}

fn market_seed(state: &mut PlayerState, id: &str, day: i64, now: i64) -> u64 {
    let uid = state.get_str(&["status", "uid"]).unwrap_or_default();
    uid.bytes().chain(id.bytes()).fold(
        crate::random::splitmix64(day as u64 ^ now as u64),
        |seed, byte| (seed ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3),
    )
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    milestone_id: Option<&str>,
) -> Result<Claim, RuleError> {
    if content::edition(package, now, true) != Some(id) || !passed(state, MAIN_ENTRY) {
        return Err(RuleError::bad_request("风情街营业奖励当前未开放"));
    }
    let data = MarketData::load(package, id)?;
    if !passed(state, data.entry_stage) {
        return Err(RuleError::bad_request("请先完成 SL-ST-1"));
    }
    let points = points(state, id);
    let path = ["activity", TYPE, id, "milestone", "got"];
    let mut claimed = state
        .get(&path)
        .filter(|value| !value.is_null())
        .map(serde_json::from_value::<Vec<String>>)
        .transpose()
        .map_err(|error| RuleError::internal(format!("风情街营业领奖记录无效：{error}")))?
        .unwrap_or_default();
    let milestones = content::milestones(package, id)?;
    if milestone_id.is_some_and(|id| {
        !milestones
            .iter()
            .any(|row| row.id == id && row.points <= points)
    }) {
        return Err(RuleError::bad_request("营业奖励档位不存在或消费券不足"));
    }
    let mut milestone_list = Vec::new();
    let mut rewards = Vec::new();
    for row in milestones {
        if row.points > points
            || claimed.contains(&row.id)
            || milestone_id.is_some_and(|id| id != row.id)
        {
            continue;
        }
        if id == RERUN && row.reward.item_type == "FURN" {
            rewards.extend(event::convert_furniture(state, package, &row.reward)?);
        } else {
            rewards.push(row.reward);
        }
        milestone_list.push(row.id);
    }
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    if !milestone_list.is_empty() {
        claimed.extend(milestone_list.iter().cloned());
        state.set_value(&path, json!(claimed))?;
    }
    Ok(Claim {
        milestone_list,
        items,
    })
}

pub(crate) fn medal_progress(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    target: i64,
) -> Option<(i64, i64)> {
    let id = content::edition(package, now, true)?;
    let current = state.get_i64(&["activity", TYPE, id, "milestone", "point"]);
    if id == ORIGINAL {
        current.map(|points| (points, 500_000))
    } else {
        let original = state.get_i64(&["activity", TYPE, ORIGINAL, "milestone", "point"]);
        current
            .into_iter()
            .chain(original)
            .max()
            .map(|points| (points, target))
    }
}
