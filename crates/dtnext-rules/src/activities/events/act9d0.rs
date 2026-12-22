//! 别传共用活动外壳。关卡进度跨期继承，活动任务、钱包和活动进度按期保存。

use crate::battle::activity::{DropRound, Drops};
use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use std::collections::BTreeMap;
use serde::Deserialize;
use dtnext_rules_core::stage::StandardBattleStage;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::retro;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use dtnext_rules_core::tables::{RETRO_ACT_LIST, RETRO_ROOT_CLASS, RETRO_STAGE_LIST, RETRO_TABLE};
use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::sidestory::{self, stage_cleared};
use crate::activities::shared::window::ActivityPeriod;
use crate::activities::shared::tables::{detail_list, dictionary};
use dtnext_rules_core::stage::{COMPLETE_STATE, stage_conditions_satisfied};
use crate::activities::shared::stages::{common_stage_prerequisites, resolve_player_stage_at, stage_record_at};

pub(crate) use dtnext_rules_core::activity::act9d0::{TYPE, detail, editions, entered, rewarding, token};
use dtnext_rules_core::activity::act9d0::{DETAILS, MAIN_ENTRY, basic};

pub(crate) mod retro_pass;

pub(crate) fn edition_for_shop<'a>(package: &'a Package, shop: &str, now: i64) -> Option<&'a str> {
    active_ids(package, now, true).find(|id| {
        !custom_edition(id)
            && basic(package, id).is_some_and(|row| row.str("TemplateShopId") == Some(shop))
    })
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    basic(package, id).is_some() && detail(package, id).is_some()
}

pub(crate) fn custom_edition(id: &str) -> bool {
    crate::act13d5::is_edition(id)
        || matches!(
            id,
            crate::act11d0::ORIGINAL
                | crate::act11d0::RERUN
                | crate::act19side::ORIGINAL
                | crate::act19side::RERUN
                | crate::act32side::ID
        )
}

fn news_config(detail: Record<'_>) -> BTreeMap<&str, &str> {
    dictionary(detail, "NewsServerInfoList")
        .chain(dictionary(detail, "NewsInfoList"))
        .map(|(id, row)| (id, row.str("PreposedStage").unwrap_or_default()))
        .collect()
}

pub(crate) fn refresh_news(state: &mut PlayerState, id: &str, detail: Record<'_>) -> RuleResult {
    let path = ["activity", TYPE, id, "news"];
    let mut saved = state
        .get(&path)
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    for (news, stage) in news_config(detail) {
        if stage.is_empty() || stage_cleared(state, stage) {
            saved.entry(news).or_insert(json!(0));
        }
    }
    state.set_value(&path, Value::Object(saved))?;
    Ok(())
}

pub fn read_news(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    ids: &[String],
) -> RuleResult {
    RuleError::reject_if(!rewarding(package, id, now) || !entered(state, package, id), "活动尚未开放")?;
    let detail = detail(package, id).or_bad_request("未知活动")?;
    let news = news_config(detail);
    RuleError::reject_if(ids.is_empty() || ids.len() > news.len(), "新闻列表无效")?;
    for news_id in ids {
        let Some(&stage) = news.get(news_id.as_str()) else {
            return Err(RuleError::bad_request("未知新闻"));
        };
        RuleError::reject_if(!stage.is_empty() && !stage_cleared(state, stage), "新闻尚未解锁")?;
    }
    if crate::act13d5::is_edition(id) {
        crate::act13d5::refresh(state, package, now)?;
    } else {
        refresh_edition(state, package, now, id, detail)?;
    }
    let path = ["activity", TYPE, id, "news"];
    let mut saved = state
        .get(&path)
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    for news_id in ids {
        if saved
            .get(news_id)
            .and_then(Value::as_i64)
            .unwrap_or_default()
            <= 0
        {
            saved.insert(news_id.clone(), json!(now));
        }
    }
    state.set_value(&path, Value::Object(saved))?;
    if crate::act13d5::is_edition(id) {
        settle_activity_medals(state, package, now, ActivityScope::CasimirProgress)?;
    }
    Ok(())
}

pub(crate) fn read_count(state: &mut PlayerState, package: &Package, id: &str) -> Option<i64> {
    let news = news_config(detail(package, id)?);
    let Value::Object(saved) = state.get(&["activity", TYPE, id, "news"])? else {
        return None;
    };
    Some(
        news.keys()
            .filter(|&&id| saved.get(id).and_then(Value::as_i64).unwrap_or(0) > 0)
            .count() as i64,
    )
}

pub(crate) fn playing(package: &Package, id: &str, now: i64) -> bool {
    basic(package, id).is_some_and(|row| ActivityPeriod::Play.contains_with_positive_start(row, now))
}

struct Edition {
    index: usize,
    id: String,
    play: Option<std::ops::RangeInclusive<i64>>,
    claim: Option<std::ops::RangeInclusive<i64>>,
}

struct EditionSchedule(Vec<Edition>);

fn schedule(package: &Package) -> std::sync::Arc<EditionSchedule> {
    package.cached_projection(|| {
        let mut entries = Vec::new();
        if let Some(list) = detail_list(package, DETAILS) {
            // 与 editions 一样跳过残缺行，保留重复键的原始位置。缺少时间的行仍参与过期归档。
            for index in 0..list.len() {
                let Some(row) = list.table(index) else { continue };
                let (Some(id), Some(_)) = (row.str("Key"), row.table("Value")) else { continue };
                let info = basic(package, id);
                entries.push(Edition {
                    index,
                    id: id.to_owned(),
                    play: info.and_then(|row| ActivityPeriod::Play.positive_range(row)),
                    claim: info.and_then(|row| ActivityPeriod::Claim.positive_range(row)),
                });
            }
        }
        EditionSchedule(entries)
    })
}

pub(crate) fn active_ids(
    package: &Package,
    now: i64,
    reward_period: bool,
) -> impl Iterator<Item = &str> {
    let schedule = schedule(package);
    let list = detail_list(package, DETAILS);
    (0..schedule.0.len()).filter_map(move |i| {
        let entry = &schedule.0[i];
        let range = if reward_period { &entry.claim } else { &entry.play };
        if !range.as_ref()?.contains(&now) {
            return None;
        }
        list?.table(entry.index)?.str("Key")
    })
}

fn token_family(record: Record<'_>) -> Option<&str> {
    Some(record.str("TokenItemId")?.split_once("_token_")?.0)
}

fn native_zone<'a>(package: &'a Package, stage: &str) -> Option<(&'a str, &'a str, Record<'a>)> {
    let zone = package
        .record(STAGE_TABLE, STAGES_CONTAINER, stage)?
        .str("ZoneId")?;
    let (id, suffix) = zone.split_once('_')?;
    basic(package, id)?;
    let config = detail(package, id)?;
    dictionary(config, "ZoneDescList")
        .any(|(key, _)| key == zone)
        .then_some((id, suffix, config))
}

pub(crate) fn edition_for_stage<'a>(
    package: &'a Package,
    stage: &str,
    now: i64,
) -> Option<&'a str> {
    let open = |row: Record<'_>| {
        matches!((row.i64("StartTs"), row.i64("EndTs")),
            (Some(start), Some(end)) if start > 0 && (start..=end).contains(&now))
    };
    let (native, suffix, config) = native_zone(package, stage)?;
    let family = token_family(config)?;
    editions(package)
        .filter(|(id, row)| token_family(*row) == Some(family) && playing(package, id, now))
        .filter(|(id, detail)| {
            let zone = format!("{id}_{suffix}");
            dictionary(*detail, "ZoneDescList").any(|(key, _)| key == zone)
                && package
                    .record("zone_table", "ZoneValidInfo", &zone)
                    .is_some_and(open)
                && (*id != native
                    || package
                        .record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage)
                        .is_none_or(open))
        })
        .max_by_key(|(id, _)| basic(package, id).and_then(|row| row.i64("StartTime")))
        .map(|(id, _)| id)
}

fn linked_retro<'a>(package: &'a Package, stage: &str) -> Option<&'a str> {
    let zone = package
        .record(RETRO_TABLE, RETRO_STAGE_LIST, stage)?
        .str("ZoneId")?;
    let root = package.root_record(RETRO_TABLE, RETRO_ROOT_CLASS)?;
    let rows = root.list("ZoneToRetro")?;
    rows.records()
        .find_map(|row| {
            if row.str("Key") == Some(zone) {
                row.str("Value")
            } else {
                None
            }
        })
}

/// 记录修复跨活动期沿用关卡 ID，所有权由回溯区表确定。
pub(crate) fn retro_id<'a>(package: &'a Package, stage: &str, now: i64) -> Option<&'a str> {
    if !uses_shared_stages(package, stage) {
        return None;
    }
    let id = linked_retro(package, stage)?;
    retro::archive_open(package, id, now).then_some(id)
}

// 专属玩法也会沿用首开的关卡 ID。只认常驻表关联的活动，并按当前期次校验
// 分区；常驻关、领奖期或其他同期活动的进度都不能作为限时参与凭据。
fn linked_edition_open(package: &Package, retro_id: &str, stage: &str, now: i64) -> bool {
    let Some(ids) = package
        .record(RETRO_TABLE, RETRO_ACT_LIST, retro_id)
        .and_then(|row| row.list("LinkedActId"))
    else {
        return false;
    };
    let Some((owner, suffix)) = stage_record_at(package, stage, now)
        .and_then(|row| row.str("ZoneId"))
        .and_then(|zone| zone.split_once('_'))
    else {
        return false;
    };
    let editions = || (0..ids.len()).filter_map(|index| ids.str(index));
    editions().any(|id| id == owner)
        && editions().any(|id| {
            ActivityPeriod::Play.is_open_with_positive_start(package, id, now)
                && package
                    .record("zone_table", "ZoneValidInfo", &format!("{id}_{suffix}"))
                    .is_some_and(|zone| sidestory::valid_at(zone, now))
        })
}

pub(crate) fn record_participation(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> RuleResult {
    let retro_id = some_or!(linked_retro(package, stage), return Ok(()));
    let path = ["dnExt", "act9d0", "participated", retro_id];
    if state.get(&path) == Some(Value::Bool(true)) {
        return Ok(());
    }
    if edition_for_stage(package, stage, now).is_some()
        || crate::default_activity::stage_open(package, stage, now) == Some(true)
        || linked_edition_open(package, retro_id, stage, now)
    {
        state.set_value(&path, Value::Bool(true))?;
    }
    Ok(())
}

pub(crate) fn seed_retro_stages(
    state: &mut PlayerState,
    package: &Package,
    retro_id: &str,
    now: i64,
) -> RuleResult {
    if !package
        .record(RETRO_TABLE, RETRO_ACT_LIST, retro_id)
        .and_then(|row| row.list("LinkedActId"))
        .is_some_and(|ids| {
            (0..ids.len())
                .filter_map(|i| ids.str(i))
                .any(|id| !custom_edition(id) && is_activity(package, id))
        })
    {
        return Ok(());
    }
    for stage in package.keys(RETRO_TABLE, RETRO_STAGE_LIST).unwrap_or_default() {
        if !state.contains(&["dungeon", "stages", &stage])
            && retro_stage(package, &stage, now)
            && linked_retro(package, &stage) == Some(retro_id)
        {
            seed_stage(state, package, &stage, now)?;
        }
    }
    Ok(())
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    if crate::default_activity::stage_open(package, stage, now).is_some() {
        return false;
    }
    let family = some_or!(native_zone(package, stage).and_then(|(_, _, row)| token_family(row)), return false);
    !editions(package)
        .any(|(id, row)| token_family(row) == Some(family) && playing(package, id, now))
        && retro_id(package, stage, now).is_some()
}

pub fn stage_belongs(package: &Package, stage: &str) -> bool {
    native_zone(package, stage).is_some()
}

pub(crate) fn uses_shared_stages(package: &Package, stage: &str) -> bool {
    native_zone(package, stage).is_some_and(|(id, _, _)| !custom_edition(id))
}

pub fn entry_clear(package: &Package, stage: &str, now: i64) -> bool {
    stage == MAIN_ENTRY && active_ids(package, now, true).next().is_some()
}

pub(crate) fn limited_zone(package: &Package, stage: &str, now: i64) -> Option<String> {
    let (_, suffix, _) = native_zone(package, stage)?;
    let id = edition_for_stage(package, stage, now).filter(|id| !custom_edition(id))?;
    Some(format!("{id}_{suffix}"))
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    let (native, _, _) = native_zone(package, stage)?;
    if custom_edition(native) {
        return None;
    }
    Some(edition_for_stage(package, stage, now).is_some() || retro_stage(package, stage, now))
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    if let Some(open) = crate::default_activity::stage_open(package, stage, now) {
        return open && crate::default_activity::entered(state);
    }
    let (native, _, _) = some_or!(native_zone(package, stage), return true);
    if custom_edition(native) {
        return true;
    }
    if let Some(id) = edition_for_stage(package, stage, now) {
        return entered(state, package, id);
    }
    retro_stage(package, stage, now)
        && retro_id(package, stage, now)
            .is_some_and(|id| retro::block_open(state, id))
}

fn favor_chars<'a>(detail: Record<'a>, now: i64) -> Vec<&'a str> {
    dictionary(detail, "FavorUpList")
        .filter_map(|(id, row)| {
            let start = row.i64_or_zero("DisplayStartTime");
            let end = row.i64_or_zero("DisplayEndTime");
            (now >= start && (end <= 0 || now <= end)).then(|| row.str("CharId").unwrap_or(id))
        })
        .collect()
}

pub(crate) fn battle_favor<'a>(package: &'a Package, stage: &str, now: i64) -> Vec<&'a str> {
    edition_for_stage(package, stage, now)
        .filter(|id| !custom_edition(id))
        .and_then(|id| Some(favor_chars(detail(package, id)?, now)))
        .unwrap_or_default()
}

fn write_wallet(
    state: &mut PlayerState,
    id: &str,
    shop: &str,
    token: &str,
    delta: i64,
    visible: bool,
) -> RuleResult {
    let wallet = ["tshop", shop, "coin"];
    let coin = ["activity", TYPE, id, "coin"];
    let inventory = ["inventory", token];
    let previous = ShopCoin::new(shop, coin).balance(state);
    let loose = state.get_i64_or_zero(&inventory);
    let balance = previous
        .checked_add(loose)
        .and_then(|held| held.checked_add(delta))
        .filter(|&balance| {
            previous >= 0 && loose >= 0 && (0..=i64::from(i32::MAX)).contains(&balance)
        }).or_internal("活动代币余额无效")?;
    if state.contains(&["tshop", shop]) {
        state.set_i64(&wallet, balance)?;
    } else {
        state.set_value(
            &["tshop", shop],
            json!({"coin": balance, "info": [], "progressInfo": {}}),
        )?;
    }
    if visible || state.contains(&coin) {
        state.set_i64(&coin, balance)?;
    }
    if loose > 0 {
        state.inventory_remove_with_delta(token)?;
    }
    Ok(())
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<bool> {
    let Some((id, _)) = editions(package).find(|(id, row)| {
        !custom_edition(id) && row.str("TokenItemId") == Some(reward.id.as_str())
    }) else {
        return Ok(false);
    };
    let shop = some_or!(basic(package, id).and_then(|row| row.str("TemplateShopId")), return Ok(false));
    write_wallet(
        state,
        id,
        shop,
        &reward.id,
        reward.count,
        rewarding(package, id, now),
    )?;
    Ok(true)
}

fn refresh_edition(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    detail: Record<'_>,
) -> RuleResult {
    if let Some((shop, token)) = basic(package, id)
        .and_then(|row| row.str("TemplateShopId"))
        .zip(detail.str("TokenItemId"))
    {
        write_wallet(state, id, shop, token, 0, true)?;
    }
    let favors: Vec<_> = if playing(package, id, now) {
        favor_chars(detail, now)
    } else {
        Vec::new()
    };
    state.set_value(&["activity", TYPE, id, "favorList"], json!(favors))?;
    refresh_news(state, id, detail)?;
    let campaign = ["activity", TYPE, id, "campaignCnt"];
    if !state.contains(&campaign) {
        state.set_i64(&campaign, 0)?;
    }
    Ok(())
}

pub fn needs_refresh(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    if entered(state, package, "") && active_ids(package, now, true).next().is_some() {
        return true;
    }
    state
        .object_keys(&["activity", TYPE])
        .is_some_and(|entries| {
            entries
                .iter()
                .any(|id| is_activity(package, id) && !rewarding(package, id, now))
        })
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let opened = entered(state, package, "");
    let list = detail_list(package, DETAILS);
    for entry in &schedule(package).0 {
        let id = entry.id.as_str();
        let visible = ["activity", TYPE, id];
        let history = ["dnExt", "act9d0", "history", id];
        if !entry.claim.as_ref().is_some_and(|range| range.contains(&now)) {
            if let Some(value) = state.get(&visible) {
                state.set_value(&history, value)?;
                state.remove_value_with_delta(&visible)?;
            }
        } else if opened {
            if !state.contains(&visible) {
                if let Some(value) = state.get(&history) {
                    state.set_value(&visible, value)?;
                    state.remove_value(&history)?;
                }
            }
            if !custom_edition(id) || matches!(id, crate::act11d0::ORIGINAL | crate::act11d0::RERUN)
            {
                let detail = list.and_then(|rows| rows.table(entry.index))
                    .and_then(|row| row.table("Value")).expect("indexed edition in same package");
                refresh_edition(state, package, now, id, detail)?;
            }
        }
    }
    if opened {
        seed_stages(state, package, now)?;
        crate::activities::missions::refresh_act9d0_missions(state, package, now)?;
        retro_pass::refresh_permissions(state, package, now)?;
    }
    Ok(())
}

struct StageSeed {
    id: String,
    family: String,
    prerequisites: Vec<(String, i64)>,
}

struct StageFamilies(Vec<StageSeed>);

fn seed_stages(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let families: Vec<_> = active_ids(package, now, false)
        .filter(|id| !custom_edition(id) || crate::act13d5::is_edition(id))
        .filter_map(|id| token_family(detail(package, id)?))
        .collect();
    if families.is_empty() {
        return Ok(());
    }
    // 首开和复刻沿用关卡。只索引静态归属，保留原表顺序以便依次检查前置关卡。
    let stages = package.cached_projection(|| {
        let mut entries = Vec::new();
        for id in package.keys(STAGE_TABLE, STAGES_CONTAINER).unwrap_or_default() {
            if let Some(family) =
                native_zone(package, &id).and_then(|(_, _, detail)| token_family(detail))
            {
                entries.push(StageSeed {
                    prerequisites: common_stage_prerequisites(package, &id),
                    id,
                    family: family.to_owned(),
                });
            }
        }
        StageFamilies(entries)
    });
    for stage in &stages.0 {
        if families.contains(&stage.family.as_str())
            && !state.contains(&["dungeon", "stages", &stage.id])
            && stage_conditions_satisfied(state, &stage.prerequisites)
        {
            seed_stage(state, package, &stage.id, now)?;
        }
    }
    Ok(())
}

fn seed_stage(state: &mut PlayerState, package: &Package, id: &str, now: i64) -> RuleResult {
    sidestory::seed_resolved_stage(state, id, |state| {
        resolve_player_stage_at(state, package, id, now).map(|(stage, _)| stage)
    })
}

pub(crate) fn on_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
) -> RuleResult {
    if entry_clear(package, stage, now) {
        refresh(state, package, now)?;
    } else if let Some(id) = edition_for_stage(package, stage, now).filter(|id| !custom_edition(id))
    {
        if let Some(config) = detail(package, id).filter(|row| !news_config(*row).is_empty()) {
            refresh_news(state, id, config)?;
        }
    }
    Ok(())
}

pub(crate) fn record_campaign(
    state: &mut PlayerState,
    package: &Package,
    started_at: i64,
    now: i64,
    stage: &str,
    kills: i64,
) -> RuleResult {
    let id = some_or!(edition_for_stage(package, stage, started_at).filter(|id| !custom_edition(id)), return Ok(()));
    let config = some_or!(detail(package, id).and_then(|row| row.table("ConstData")), return Ok(()));
    if config.str("CampaignStageId") == Some(stage)
        && config
            .i64("CampaignEnemyCnt")
            .is_some_and(|max| (1..=max).contains(&kills))
    {
        let path: &[&str] =
            if rewarding(package, id, now) || state.contains(&["activity", TYPE, id]) {
                &["activity", TYPE, id, "campaignCnt"]
            } else {
                &["dnExt", "act9d0", "history", id, "campaignCnt"]
            };
        if kills > state.get_i64_or_zero(path) {
            state.set_i64(path, kills)?;
        }
    }
    Ok(())
}

pub(crate) fn adjust_drops(
    DropRound { package, started_at: now, stage, rank, .. }: DropRound<'_>,
    Drops { first, normal, .. }: &mut Drops,
) {
    let (native, _, config) = some_or!(native_zone(package, &stage.stage_id), return);
    if custom_edition(native) {
        return;
    }
    let native_coin = some_or!(config.str("TokenItemId"), return);
    let active = edition_for_stage(package, &stage.stage_id, now)
        .and_then(|id| Some((id, token(package, id)?)));
    sidestory::battle::clear_currency(first, normal, |item| {
        item == native_coin || active.is_some_and(|(_, coin)| item == coin)
    });
    let Some((id, coin)) = active else { return };
    append_coin_drops(first, normal, package, id, &stage.stage_id, rank, coin, "ACTIVITY_ITEM");
}

pub(crate) fn append_coin_drops(
    first: &mut Vec<RewardBundle>, normal: &mut Vec<RewardBundle>, package: &Package,
    id: &str, stage: &str, rank: i64, coin: &str, item_type: &str,
) {
    if let Some(count) = first_coin_count(package, id, stage).filter(|n| *n > 0) {
        first.push(RewardBundle::new(coin, count, item_type));
    }
    if let Some(count) = normal_coin_count(package, id, stage, rank).filter(|n| *n > 0) {
        normal.push(RewardBundle::new(coin, count, item_type));
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StageCoins {
    content_hash: String,
    editions: BTreeMap<String, BTreeMap<String, CoinAmounts>>,
}

#[derive(Clone, Copy, Default, Deserialize)]
struct CoinAmounts {
    first: Option<i64>,
    pass: Option<i64>,
    complete: Option<i64>,
}

fn configured(package: &Package, id: &str, stage: &str) -> Option<CoinAmounts> {
    struct Config(Option<StageCoins>);
    let config = package.cached_projection(|| Config(
        package.rule_data("act9d0-stage-coins")
            .and_then(|bytes| dtnext_json::from_slice::<StageCoins>(bytes).ok())
            .filter(|data| data.content_hash == package.content_hash && data.editions.iter().all(|(id, stages)| {
                !stages.is_empty() && stages.iter().all(|(stage, amounts)| {
                    coin_display(package, id, stage).is_some_and(|(first, regular)| {
                        [ (amounts.first, first), (amounts.pass, regular), (amounts.complete, regular) ]
                            .into_iter()
                            .all(|(quantity, displayed)| quantity.is_none_or(|n| {
                                (0..=i64::from(i32::MAX)).contains(&n) && (n == 0 || displayed)
                            }))
                    })
                })
            }))
    ));
    config.0.as_ref()?.editions.get(id)?.get(stage).copied()
}

fn native_first(package: &Package, id: &str, stage: &str) -> Option<i64> {
    let coin = token(package, id)?;
    let info = package.record(STAGE_TABLE, STAGES_CONTAINER, stage)?.table("StageDropInfo")?;
    let mut total: Option<i64> = None;
    for field in ["FirstPassRewards", "FirstCompleteRewards"] {
        let Some(rows) = info.list(field) else { continue };
        for i in 0..rows.len() {
            let row = rows.table(i)?;
            if row.str("Id") == Some(coin) {
                let item = RewardBundle::try_from_record(package, row, |id| id == coin).ok()?;
                let amount = item.count;
                total = Some(total.unwrap_or(0).checked_add(amount)?);
            }
        }
    }
    total
}

pub(crate) fn first_coin_count(package: &Package, id: &str, stage: &str) -> Option<i64> {
    native_first(package, id, stage)
        .or_else(|| configured(package, id, stage)?.first.filter(|n| *n >= 0))
}

fn normal_coin_count(package: &Package, id: &str, stage: &str, rank: i64) -> Option<i64> {
    let amounts = configured(package, id, stage)?;
    match rank { COMPLETE_STATE => amounts.complete, 2 => amounts.pass, _ => None }.filter(|n| *n >= 0)
}

pub(crate) fn coin_display(package: &Package, id: &str, stage: &str) -> Option<(bool, bool)> {
    let edition = detail(package, id)?;
    let coin = edition.nonempty_str("TokenItemId")?;
    let (_, suffix, native) = native_zone(package, stage)?;
    if token_family(native)? != token_family(edition)?
        || !dictionary(edition, "ZoneDescList").any(|(zone, _)| {
            zone.split_once('_') == Some((id, suffix))
        })
    {
        return None;
    }
    let native = native.nonempty_str("TokenItemId")?;
    let info = package.record(STAGE_TABLE, STAGES_CONTAINER, stage)?.table("StageDropInfo")?;
    let list = info.list("DisplayDetailRewards")?;
    let (mut first, mut normal) = (false, false);
    for i in 0..list.len() {
        let row = list.table(i)?;
        let item = row.nonempty_str("Id")?;
        if item == native || item == coin {
            match row.i64_or_zero("DropType") {
                1 | 8 => first = true,
                2 => normal = true,
                _ => {}
            }
        }
    }
    Some((first, normal))
}

fn drop_edition<'a>(package: &'a Package, stage: &str, now: i64) -> Option<&'a str> {
    if crate::default_activity::stage_open(package, stage, now) == Some(true) {
        return None;
    }
    if crate::act11d0::stage_belongs(stage) {
        crate::act11d0::active_id(package, now)
    } else if stage.starts_with("act13d5_") {
        crate::act13d5::edition_at(package, now, false)
    } else if crate::act19side::stage_belongs(stage) {
        crate::act19side::edition_at(package, now, false)
    } else if crate::act32side::stage_belongs(stage) {
        crate::act32side::battle::stage_open(package, stage, now).then_some(crate::act32side::ID)
    } else {
        edition_for_stage(package, stage, now).filter(|id| !custom_edition(id))
    }
}

/// A display card has no quantity. Check any attainable rank before a paid run is started.
pub(crate) fn require_battle_coins(
    package: &Package, stage: &StandardBattleStage, now: i64, first: bool, rank: Option<i64>,
) -> RuleResult {
    let Some(id) = drop_edition(package, &stage.stage_id, now) else { return Ok(()) };
    let coin = token(package, id).or_internal("当前内容包缺少别传活动代币")?;
    let native = native_zone(package, &stage.stage_id).and_then(|(_, _, row)| row.str("TokenItemId"));
    let shows = |item: &str| item == coin || Some(item) == native;
    let display = coin_display(package, id, &stage.stage_id);
    if first && (display.is_none_or(|(offered, _)| offered) || stage.first_rewards.iter().any(|reward| shows(&reward.id)))
        && first_coin_count(package, id, &stage.stage_id).is_none()
    {
        return Err(RuleError::internal(format!("当前内容包缺少别传首通代币数量：{id}/{}", stage.stage_id)));
    }
    if display.is_none_or(|(_, offered)| offered) || stage.drop_entries.iter().any(|entry| shows(&entry.item_id)) {
        for required in [2, COMPLETE_STATE] {
            if rank.is_none_or(|r| r == required) && normal_coin_count(package, id, &stage.stage_id, required).is_none() {
                return Err(RuleError::internal(format!("当前内容包缺少别传 {required} 星代币数量：{id}/{}", stage.stage_id)));
            }
        }
    }
    Ok(())
}
