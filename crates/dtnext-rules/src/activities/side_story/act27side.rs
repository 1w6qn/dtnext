//! 火山旅梦的汐斯塔风情街、营业奖励和活动进度。

mod content;
pub(crate) mod event;
mod market;

pub(crate) use dtnext_rules_core::activity::stage_cleared as passed;
use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use dtnext_rules_core::prelude::*;
use crate::grant::grant_rewards_with_chars;
use crate::reset::game_day_key;
use crate::activities::shared::milestone;
use crate::PlayerEdit;

pub use event::stage_belongs;
use content::MarketData;
use market::{Market, Offer, Phase};

pub const ORIGINAL: &str = "act27side";
pub const RERUN: &str = "act27sre";
pub const TYPE: &str = "TYPE_ACT27SIDE";
pub(crate) const SUPPLY: &str = "randomMaterial_siesta2";
pub const MAIN_ENTRY: &str = "main_01-10";
const STARTING_POINTS: i64 = 100_000;

pub struct NextDay {
    pub activity_id: String,
}

pub struct SaleStart {
    pub activity_id: String,
}

pub struct InquirePurchase {
    pub activity_id: String,
    pub good_id: String,
    pub shop_id: String,
}

pub struct Purchase {
    pub activity_id: String,
    pub strategy_ids: Vec<i64>,
}

pub struct InquireSell {
    pub activity_id: String,
}

pub struct Sell {
    pub activity_id: String,
    pub price: i64,
}

pub struct SaleSettle {
    pub activity_id: String,
}

pub struct Settlement {
    pub point_prev: i64,
    pub rewards: Vec<Value>,
}

pub use crate::activities::shared::milestone::Claim;

pub fn is_activity(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

pub fn reward_edition(package: &Package, now: i64) -> Option<&'static str> {
    content::edition(package, now, true)
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> RuleResult<Vec<Value>> {
    let id = some_or!(content::edition(package, now, true), return Ok(Vec::new()));
    if !passed(state, MAIN_ENTRY) {
        return Ok(Vec::new());
    }
    crate::activities::missions::refresh_act27side_missions(state, package, id, now)?;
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

fn mark_announced(state: &mut PlayerState, id: &str, key: &str) -> RuleResult<bool> {
    let path = ["dnExt", ORIGINAL, id, "announced", key];
    Ok(state.set_value(&path, json!(true))?)
}

fn supply_json() -> Value {
    json!({"id": SUPPLY, "count": 2, "type": "VOUCHER_MGACHA"})
}

fn points(state: &mut PlayerState, id: &str) -> i64 {
    state
        .get_i64(&["activity", TYPE, id, "milestone", "point"])
        .unwrap_or(STARTING_POINTS)
}

fn initialize(state: &mut PlayerState, id: &str, data: &MarketData<'_>, now: i64) -> RuleResult<Market> {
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
        if key == "sale" {
            state.set_if_missing(&path, || default)?;
        } else {
            state.set_if_missing_or_null(&path, || default)?;
        }
    }
    event::sync_currency(state, id)?;
    state.set_value(&["activity", TYPE, id, "favorList"], json!(event::FAVOR))?;
    for (key, default) in [("point", json!(STARTING_POINTS)), ("got", json!([]))] {
        let path = ["activity", TYPE, id, "milestone", key];
        state.set_if_missing_or_null(&path, || default)?;
    }
    let mut market = load_market(state, id)?;
    if market.group_id().is_none() && market.state != Phase::BeforeSale {
        // 早期私服存档只写入了状态码，缺少可恢复的交易。
        market.state = Phase::BeforeSale;
        save_market(state, id, &market)?;
    }
    let day = state.get_i64_or_zero(&["activity", TYPE, id, "day"]);
    let calendar = game_day_key(now);
    let signed_path = ["activity", TYPE, id, "signedIn"];
    let signed_in = state.object_row(&signed_path).and_then(|flag| flag.as_bool()) == Some(true);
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
    Ok(market)
}

fn load_market(state: &mut PlayerState, id: &str) -> RuleResult<Market> {
    let activity = state.object_row(&["activity", TYPE, id]).or_internal("汐斯塔风情街存档缺失")?;
    let fields = ["state", "stock", "sale"].into_iter()
        .filter_map(|key| Some((key.to_owned(), activity.get_value(key)?)))
        .collect();
    let invalid = |error| RuleError::internal(format!("汐斯塔风情街存档无效：{error}"));
    let mut market: Market = serde_json::from_value(Value::Object(fields)).map_err(invalid)?;
    if let Some(hidden) = state.get(&["dnExt", ORIGINAL, id, "market"]) {
        market.hidden = serde_json::from_value(hidden).map_err(invalid)?;
    }
    Ok(market)
}

fn save_market(state: &mut PlayerState, id: &str, market: &Market) -> RuleResult {
    let Value::Object(fields) =
        serde_json::to_value(market)?
    else {
        unreachable!()
    };
    for (key, value) in fields {
        let path = ["activity", TYPE, id, &key];
        if value.is_object() {
            if let Some(previous) = state.object_snapshot(&path) {
                remove_market_keys(state, &mut path.to_vec(), previous.entries(), &value)?;
            }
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
    previous: impl Iterator<Item = (&'a str, dtnext_state::ObjectRow<'a>)>,
    next: &Value,
) -> RuleResult {
    // 客户端递归合并字典，必须显式清除上一轮的预测和结算条目。
    let Some(next) = next.as_object() else { return Ok(()) };
    for (key, value) in previous {
        path.push(key);
        if let Some(current) = next.get(key) {
            remove_market_keys(state, path, value.entries(), current)?;
        } else {
            state.remove_value_with_delta(path)?;
        }
        path.pop();
    }
    Ok(())
}

fn open_market<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
    id: &str,
) -> RuleResult<(MarketData<'a>, Market, i64)> {
    if content::edition(package, now, false) != Some(id) || !passed(state, MAIN_ENTRY) {
        return Err(RuleError::bad_request("汐斯塔风情街当前未营业"));
    }
    let data = MarketData::load(package, id)?;
    RuleError::reject_if(!passed(state, data.entry_stage), "请先完成 SL-ST-1")?;
    let market = initialize(state, id, &data, now)?;
    let day = state.get_i64_or_zero(&["activity", TYPE, id, "day"]);
    Ok((data, market, day))
}

fn signed_in(state: &mut PlayerState, id: &str) -> bool {
    state.object_row(&["activity", TYPE, id])
        .and_then(|row| row.get_bool("signedIn")) == Some(true)
}

pub fn next_day(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: NextDay,
) -> RuleResult {
    let state = player.state;
    let id = command.activity_id.as_str();
    let (_, market, day) = open_market(state, package, now, id)?;
    let calendar = game_day_key(now);
    let sign_in = ["dnExt", ORIGINAL, id, "signInDate"];
    if signed_in(state, id) || state.get_i64(&sign_in) == Some(calendar) {
        return Ok(());
    }
    market.check_next_day()?;
    let next = if market.state == Phase::AfterSettle {
        state.set_i64(&["dnExt", ORIGINAL, id, "settledDay"], day)?;
        day.saturating_add(1)
    } else {
        day.max(1)
    };
    state.set_i64(&["activity", TYPE, id, "day"], next)?;
    state.set_value(&["activity", TYPE, id, "signedIn"], json!(true))?;
    state.set_value(&["activity", TYPE, id, "reward"], supply_json())?;
    state.set_i64(&sign_in, calendar)?;
    Ok(())
}

pub fn sale_start(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SaleStart,
) -> RuleResult {
    let state = player.state;
    let id = command.activity_id.as_str();
    let (data, mut market, day) = open_market(state, package, now, id)?;
    RuleError::reject_if(!signed_in(state, id) || day <= 0, "请先开启营业日")?;
    if matches!(market.state, Phase::Purchase | Phase::Sell | Phase::BeforeSettle)
        || (market.state == Phase::AfterSettle
            && state.get_i64(&["dnExt", ORIGINAL, id, "settledDay"]).unwrap_or(day) >= day)
    {
        return Ok(());
    }
    let launch = data.launches.iter().rev()
        .find(|launch| launch.available(state, now))
        .or_internal("没有可营业的商品组")?;
    let seed = market_seed(state, id, day, now);
    market.start(
        &data.offer(launch.id)?,
        day,
        data.inquiries(day, points(state, id)),
        seed,
    )?;
    state.set_value(&["dnExt", ORIGINAL, id, "seed"], json!(seed))?;
    state.set_i64(&["dnExt", ORIGINAL, id, "inquireDate"], game_day_key(now))?;
    save_market(state, id, &market)
}

fn current_offer<'a>(data: &'a MarketData<'_>, market: &Market) -> RuleResult<Offer<'a>> {
    data.offer(market.group_id().or_bad_request("请先开始营业")?)
}

fn trade(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    operation: impl FnOnce(&mut Market, &Offer<'_>, u64) -> RuleResult,
) -> RuleResult {
    let (data, mut market, day) = open_market(state, package, now, id)?;
    let offer = current_offer(&data, &market)?;
    let seed = state
        .get(&["dnExt", ORIGINAL, id, "seed"])
        .and_then(|value| value.as_u64())
        .unwrap_or_else(|| market_seed(state, id, day, 0));
    operation(&mut market, &offer, seed)?;
    save_market(state, id, &market)
}

pub fn inquire_purchase(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: InquirePurchase,
) -> RuleResult {
    trade(player.state, package, now, &command.activity_id, |market, offer, seed| {
        market.inquire_purchase(offer, &command.good_id, &command.shop_id, seed)
    })
}

pub fn purchase(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Purchase,
) -> RuleResult {
    trade(player.state, package, now, &command.activity_id, |market, offer, seed| {
        market.purchase(offer, &command.strategy_ids, seed)
    })
}

pub fn inquire_sell(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: InquireSell,
) -> RuleResult {
    trade(player.state, package, now, &command.activity_id, Market::inquire_sell)
}

pub fn sell(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Sell,
) -> RuleResult {
    trade(player.state, package, now, &command.activity_id, |market, offer, seed| {
        market.sell(offer, command.price, seed)
    })
}

pub fn sale_settle(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SaleSettle,
) -> RuleResult<Settlement> {
    let state = player.state;
    let id = command.activity_id.as_str();
    let (data, mut market, day) = open_market(state, package, now, id)?;
    let offer = current_offer(&data, &market)?;
    let settled = ["dnExt", ORIGINAL, id, "settledDay"];
    let point_prev = ["dnExt", ORIGINAL, id, "pointPrev"];
    if state.get_i64(&settled) == Some(day) && market.state == Phase::AfterSettle {
        return Ok(Settlement {
            point_prev: state.get_i64(&point_prev).unwrap_or_else(|| points(state, id)),
            rewards: vec![supply_json()],
        });
    }
    let profit = market.settle(&offer)?.or_bad_request("请先完成本日营业")?;
    let previous = points(state, id);
    state.set_i64(
        &["activity", TYPE, id, "milestone", "point"],
        previous.saturating_add(profit).clamp(0, i64::from(i32::MAX)),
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
    state.set_i64(&["dnExt", ORIGINAL, id, "signInDate"], game_day_key(now))?;
    settle_activity_medals(state, package, now, ActivityScope::Volcano)?;
    save_market(state, id, &market)?;
    Ok(Settlement { point_prev: previous, rewards })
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
) -> RuleResult<Claim> {
    if content::edition(package, now, true) != Some(id) || !passed(state, MAIN_ENTRY) {
        return Err(RuleError::bad_request("风情街营业奖励当前未开放"));
    }
    let data = MarketData::load(package, id)?;
    RuleError::reject_if(!passed(state, data.entry_stage), "请先完成 SL-ST-1")?;
    let points = points(state, id);
    let path = ["activity", TYPE, id, "milestone", "got"];
    let claimed = milestone::claimed(state, &path)
        .map_err(|error| RuleError::internal(format!("风情街营业领奖记录无效：{error}")))?;
    let milestones = content::milestones(package, id)?;
    RuleError::reject_if(!milestone::request_reachable(&milestones, milestone_id, points), "营业奖励档位不存在或消费券不足")?;
    milestone::grant_reached(
        state,
        package,
        now,
        &path,
        claimed,
        milestones,
        |key| milestone_id.is_none_or(|id| id == key),
        points,
        |state, _, reward| {
            if id == RERUN && reward.item_type == "FURN" {
                event::convert_furniture(state, package, &reward)
            } else {
                Ok(vec![reward])
            }
        },
    )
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

pub(crate) use event::mission_rules;
