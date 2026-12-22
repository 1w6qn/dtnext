//! 玛莉娅·临光的两期活动，共用关卡进度，各自保存新闻与证券。

use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::retro;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::sidestory::{self, stage_cleared as passed};
use crate::activities::shared::tables::dictionary;
use crate::act9d0::{detail, refresh_news, TYPE};

pub(crate) use dtnext_rules_core::activity::act13d5::{ORIGINAL, RERUN, edition_at};
use dtnext_rules_core::activity::act13d5::{ORIGINAL_SHOP, RERUN_SHOP, RERUN_TOKEN, TOKEN};

pub(crate) const MEDAL_TEMPLATE: &str = "ActivityCasimirReadNews";
const MAIN_ENTRY: &str = "main_01-10";
const RETRO: &str = "permanent_sidestory_6_Maria_Nearl";

pub(crate) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

pub(crate) fn unlocked(state: &mut PlayerState) -> bool {
    passed(state, MAIN_ENTRY)
}

fn favor_chars(detail: Record<'_>, now: i64) -> Vec<&str> {
    if detail
        .list("FavorUpList")
        .is_some_and(|entries| !entries.is_empty())
    {
        return dictionary(detail, "FavorUpList")
            .filter(|(_, entry)| {
                let start = entry.i64_or_zero("DisplayStartTime");
                let end = entry.i64_or_zero("DisplayEndTime");
                now >= start && (end <= 0 || now <= end)
            })
            .map(|(key, entry)| entry.str("CharId").unwrap_or(key))
            .collect();
    }
    // 两期客户端表均未列出信赖名单，按当期公告补充加成干员。
    vec![
        "char_265_sophia",
        "char_423_blemsh",
        "char_346_aosta",
        "char_381_bubble",
    ]
}

fn refresh_state(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    detail: Record<'_>,
) -> RuleResult {
    let coin_path = ["activity", TYPE, id, "coin"];
    let shop_id = package
        .record(TABLE, "BasicInfo", id)
        .and_then(|row| row.str("TemplateShopId"));
    let coin = shop_id
        .and_then(|shop| state.get_i64(&["tshop", shop, "coin"]))
        .or_else(|| state.get_i64(&coin_path))
        .unwrap_or(0);
    if let Some(shop) = shop_id {
        if coin > 0 && !state.contains(&["tshop", shop, "coin"]) {
            state.set_i64(&["tshop", shop, "coin"], coin)?;
        }
    }
    state.set_i64(&coin_path, coin)?;
    let active_favor = if edition_at(package, now, false) == Some(id) {
        favor_chars(detail, now)
    } else {
        Vec::new()
    };
    state.set_value(&["activity", TYPE, id, "favorList"], json!(active_favor))?;
    let campaign = ["activity", TYPE, id, "campaignCnt"];
    state.set_if_missing(&campaign, || json!(0))?;

    refresh_news(state, id, detail)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let id = some_or!(edition_at(package, now, true), return Ok(()));
    if !unlocked(state) {
        return Ok(());
    }
    if let Some(detail) = detail(package, id) {
        refresh_state(state, package, now, id, detail)?;
        crate::activities::missions::refresh_act13d5_missions(state, package, now)?;
    }
    Ok(())
}

pub(crate) fn on_stage_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
) -> RuleResult {
    if stage == MAIN_ENTRY {
        return refresh(state, package, now);
    }
    if stage.starts_with("act13d5_") {
        if let Some(id) = edition_at(package, now, true) {
            if let Some(detail) = detail(package, id) {
                refresh_state(state, package, now, id, detail)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !stage.starts_with("act13d5_") {
        return None;
    }
    let stage = package.record(STAGE_TABLE, STAGES_CONTAINER, stage)?;
    if let Some(id) = edition_at(package, now, false) {
        let zone = stage.str("ZoneId")?.rsplit_once('_')?.1;
        let zone = package.record("zone_table", "ZoneValidInfo", &format!("{id}_{zone}"))?;
        return Some((zone.i64("StartTs")?..=zone.i64("EndTs")?).contains(&now));
    }
    Some(retro_stage(package, stage.str("StageId")?, now))
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    stage.starts_with("act13d5_")
        && edition_at(package, now, false).is_none()
        && package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage).is_some()
        && sidestory::archive_open(package, RETRO, now)
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    !stage.starts_with("act13d5_")
        || (unlocked(state)
            && (!retro_stage(package, stage, now)
                || retro::block_open(state, RETRO)))
}

/// 复刻的多件限定奖励逐件检查持有上限，超出的数量换成情报凭证。
pub(crate) fn rerun_rewards(
    package: &Package,
    state: &mut PlayerState,
    mut reward: RewardBundle,
) -> Vec<RewardBundle> {
    let owned = match reward.item_type.as_str() {
        "FURN" => state.get_i64(&["building", "furniture", &reward.id, "count"]),
        "CHAR_SKIN" => state.get_i64(&["skin", "characterSkins", &reward.id]),
        _ => return vec![reward],
    }
    .unwrap_or_default()
    .max(0);
    let Some((limit, unit_value)) =
        dtnext_rules_core::reward::positive_replication_exchange(package, RERUN, &reward.id)
    else {
        return vec![reward];
    };
    let duplicates = dtnext_rules_core::reward::duplicate_count(reward.count, owned, limit);
    let intel = some_or!(duplicates.checked_mul(unit_value).filter(|value| *value > 0), return vec![reward]);
    let mut rewards = Vec::new();
    reward.count -= duplicates;
    if reward.count > 0 {
        rewards.push(reward);
    }
    rewards.push(RewardBundle::new("REP_COIN", intel, "REP_COIN"));
    rewards
}

fn is_securities(id: &str) -> bool {
    matches!(id, TOKEN | RERUN_TOKEN)
}

pub(crate) fn grant_securities(state: &mut PlayerState, reward: &RewardBundle) -> RuleResult<bool> {
    let (id, shop) = match reward.id.as_str() {
        TOKEN => (ORIGINAL, ORIGINAL_SHOP),
        RERUN_TOKEN => (RERUN, RERUN_SHOP),
        _ => return Ok(false),
    };
    ShopCoin::new(shop, ["activity", TYPE, id, "coin"])
        .credit_mirrors(state, reward.count)?;
    Ok(true)
}

pub(crate) fn adjust_drops(
    DropRound { package, started_at: now, stage, rank: victory, .. }: DropRound<'_>,
    Drops { first, normal, .. }: &mut Drops,
) {
    if !stage.stage_id.starts_with("act13d5_") { return }
    sidestory::battle::clear_currency(first, normal, is_securities);
    let id = some_or!(edition_at(package, now, false), return);
    let token = some_or!(detail(package, id).and_then(|row| row.str("TokenItemId")), return);

    crate::act9d0::append_coin_drops(first, normal, package, id, &stage.stage_id, victory, token, "ACTIVITY_ITEM");
}

pub(crate) fn battle_favor<'a>(
    package: Option<&'a Package>,
    now: i64,
    stage: &str,
) -> Vec<&'a str> {
    if !stage.starts_with("act13d5_") {
        return Vec::new();
    }
    let package = some_or!(package, return Vec::new());
    let id = some_or!(edition_at(package, now, false), return Vec::new());
    detail(package, id).map_or_else(Vec::new, |detail| favor_chars(detail, now))
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;

    pub(crate) fn refresh_act13d5_missions(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
    ) -> RuleResult<usize> {
        update_act13d5_missions(state, pkg, now, None)
    }

    pub(crate) fn update_act13d5_missions(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        battle: Option<&BattleMissionCtx>,
    ) -> RuleResult<usize> {
        let edition = some_or!(crate::act13d5::edition_at(pkg, now, battle.is_none()), return Ok(0));
        if !crate::act13d5::unlocked(state) {
            return Ok(0);
        }
        let mut touched = 0;
        for meta in &unlocked_missions(state, pkg, edition) {
            touched += usize::from(update_act13d5_mission(state, pkg, meta, battle)?);
        }
        Ok(touched)
    }

    pub(crate) fn update_act13d5_mission(
        state: &mut PlayerState,
        pkg: &Package,
        meta: &MissionDef,
        battle: Option<&BattleMissionCtx>,
    ) -> RuleResult<bool> {
        if !mission_active(state, pkg, meta) {
            return Ok(false);
        }
        let saved = saved_value(state, meta);
        let stages = param_at(meta, 1);
        let battle = battle.filter(|ctx| stages.split('^').any(|id| id == ctx.stage_id));
        let value = match (meta.template.as_str(), param_at(meta, 0)) {
            ("CompleteAnyStage", "0") => saved.max(stage_progress(state, meta)),
            // 复刻继承关卡存档，场外活动专区从本期战报累计。
            ("CompleteStageAct", "1") => {
                let required = int_or(param_at(meta, 3), 2);
                let cleared = battle.is_some_and(|ctx| ctx.complete_state >= required);
                saved.saturating_add(i64::from(cleared))
            }
            ("EnemyKill", "0") => saved.saturating_add(battle.map_or(0, |ctx| ctx.kills)),
            _ => return Ok(false),
        };
        write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value.max(0))
    }
}
