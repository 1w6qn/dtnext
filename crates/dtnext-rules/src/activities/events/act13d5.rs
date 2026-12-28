//! 玛莉娅·临光的两期活动，共用关卡进度，各自保存新闻与证券。

use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::activity::MAIN_ENTRY;
pub(crate) use dtnext_rules_core::activity::main_entry_cleared as unlocked;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::retro;
use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::sidestory;
use crate::act9d0::{detail, refresh_news, TYPE};

pub(crate) use dtnext_rules_core::activity::act13d5::{ORIGINAL, RERUN, edition_at};
use dtnext_rules_core::activity::act13d5::{ORIGINAL_SHOP, RERUN_SHOP, RERUN_TOKEN, TOKEN};

pub(crate) const MEDAL_TEMPLATE: &str = "ActivityCasimirReadNews";
const RETRO: &str = "permanent_sidestory_6_Maria_Nearl";

pub(crate) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
}

fn favor_chars(detail: Record<'_>, now: i64) -> RuleResult<Vec<&str>> {
    if detail
        .list("FavorUpList")
        .is_some_and(|entries| !entries.is_empty())
    {
        return crate::activities::shared::stages::favor_chars(detail, now);
    }
    // 两期客户端表均未列出信赖名单，按当期公告补充加成干员。
    Ok(vec![
        "char_265_sophia",
        "char_423_blemsh",
        "char_346_aosta",
        "char_381_bubble",
    ])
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
        .activity_info(id)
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
        favor_chars(detail, now)?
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
    let stage = package.stage(stage)?;
    if let Some(id) = edition_at(package, now, false) {
        let zone = stage.str("ZoneId")?.rsplit_once('_')?.1;
        let zone = package.zone_valid_info(&format!("{id}_{zone}"))?;
        return Some((zone.i64("StartTs")?..=zone.i64("EndTs")?).contains(&now));
    }
    Some(retro_stage(package, stage.str("StageId")?, now))
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    stage.starts_with("act13d5_")
        && edition_at(package, now, false).is_none()
        && package.retro_stage(stage).is_some()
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

crate::activities::shared::currency::edition_shops! {
    grant_securities;
    [(ORIGINAL, ORIGINAL_SHOP, TOKEN), (RERUN, RERUN_SHOP, RERUN_TOKEN)]
    => |state, id, shop, _item, gain| ShopCoin::new(shop, ["activity", TYPE, id, "coin"]).credit_mirrors(state, gain)
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
    let Some((id, _)) = drops.edition_currency(
        &round.stage.stage_id, "act13d5_", CURRENCIES, || edition_at(round.package, round.started_at, false),
    ) else { return };
    if let Some(token) = crate::act9d0::token(round.package, id) {
        drops.append_coin_drops(round, id, token, "ACTIVITY_ITEM");
    }
}

pub(crate) fn battle_favor<'a>(
    package: Option<&'a Package>,
    now: i64,
    stage: &str,
) -> RuleResult<Vec<&'a str>> {
    if !stage.starts_with("act13d5_") {
        return Ok(Vec::new());
    }
    let package = some_or!(package, return Ok(Vec::new()));
    let id = some_or!(edition_at(package, now, false), return Ok(Vec::new()));
    favor_chars(detail(package, id).or_internal("玛莉娅·临光活动配置缺失")?, now)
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
        let value = if meta.template == "EnemyKill" && param_at(meta, 0) == "0" {
            let matching = battle.filter(|ctx| stage_clear::stage_matches(meta, &ctx.stage_id));
            saved.saturating_add(matching.map_or(0, |ctx| ctx.kills))
        } else {
            let clear = battle.map(|ctx| (ctx.stage_id.as_str(), ctx.complete_state));
            some_or!(EditionClears::CountRanked.progress(state, meta, saved, clear), return Ok(false))
        };
        write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value.max(0))
    }
}
