use crate::battle::activity::{DropRound, Drops};
use crate::activities::shared::window::ActivityPeriod;
pub(crate) use dtnext_rules_core::activity::main_entry_cleared as entered;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::wallet::{ActivityMirror, ActivityWallet, WalletInit};
use crate::activities::shared::side_story::seed_static_entries;
use super::{
    content::Activity, ACTIVITY_ID, ACTIVITY_TYPE, COIN_PATH, FIRST_BATTLE,
    SECOND_BATTLE, SHOP_ID,
};

const COIN_ID: &str = "act53side_token_photo";
pub(crate) const WALLET: ActivityWallet<'static> = ActivityWallet {
    shop: SHOP_ID,
    token: COIN_ID,
    activity_coin: COIN_PATH,
    mirror: ActivityMirror::Always,
    init: WalletInit::CreateMissingShop,
    invalid_balance: "旅行者的背包余额无效",
};
const CAMPAIGN_COUNT: [&str; 4] = ["activity", ACTIVITY_TYPE, ACTIVITY_ID, "campaignCnt"];
const FAVOR: [&str; 4] = [
    "char_1015_aglna2",
    "char_4235_thumpy",
    "char_4237_jcinta",
    "char_4236_tmslot",
];

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act53side_")
}

pub(crate) fn standard_stage(stage: &str) -> bool {
    stage_belongs(stage) && !matches!(stage, FIRST_BATTLE | SECOND_BATTLE)
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> bool {
    crate::activities::shared::side_story::stage_valid(package, stage, now)
}

pub fn rewarding(package: &Package, now: i64) -> bool {
    ActivityPeriod::Claim.is_open(package, ACTIVITY_ID, now)
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char_id: &str) -> bool {
    standard_stage(stage) && FAVOR.contains(&char_id) && stage_open(package, stage, started_at)
}

pub(super) fn initialize(state: &mut PlayerState, package: &Package) -> RuleResult {
    WALLET.credit(state, 0)?;
    if !state.contains(&CAMPAIGN_COUNT) {
        state.set_i64(&CAMPAIGN_COUNT, 0)?;
    }
    state.set_value(
        &["activity", ACTIVITY_TYPE, ACTIVITY_ID, "favorList"],
        json!(FAVOR),
    )?;

    // 客户端用静态开放时间隐藏分期关卡，先补齐已满足条件的入口，跨期开启时无需重打前置。
    let stages = package.stage_ids_with_prefix("act53side_");
    seed_static_entries(state, package, stages.iter().map(String::as_str), standard_stage)
}

pub(crate) fn on_stage_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    first_pass: bool,
) -> RuleResult<Option<Value>> {
    super::refresh(state, package, now)?;
    if !first_pass {
        return Ok(None);
    }
    let activity = some_or!(Activity::load(package, ACTIVITY_ID), return Ok(None));
    // TO-5 打开旅行小记第二篇；入口动画表还记录 TO-ST-3 的第三篇提示。
    Ok((stage_id == activity.entry_stage_id || stage_id == "act53side_05"
        || activity.update_stage_id.as_deref() == Some(stage_id))
        .then(|| json!({"path":"act53sideUnlockStage","payload":{"actId":ACTIVITY_ID,"stageId":stage_id}})))
}

pub(crate) fn record_campaign(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    started_at: i64,
    kills: i64,
) -> RuleResult {
    if kills <= 0 {
        return Ok(());
    }
    let activity = some_or!(Activity::load(package, ACTIVITY_ID), return Ok(()));
    if stage_id == activity.campaign_stage_id
        && stage_open(package, stage_id, started_at)
        && (1..=activity.campaign_enemy_count).contains(&kills)
        && kills > state.get_i64_or_zero(&CAMPAIGN_COUNT)
    {
        state.set_i64(&CAMPAIGN_COUNT, kills)?;
    }
    Ok(())
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
    let Some(activity) = Activity::load(round.package, ACTIVITY_ID) else { return };
    drops.single_edition_currency(round, "act53side_", &activity.coin_id, stage_open);
}
