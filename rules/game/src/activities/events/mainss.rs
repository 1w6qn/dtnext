//! EP15 至 EP17 的限时与常驻关卡共用同一份通关存档。

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::{battle_stats, reward::ITEM_TYPE_ENUM};
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::activity::tables::{timely_token, verified_basic};
use dtnext_rules_core::activity::window::ActivityPeriod;
use dtnext_rules_core::stage::{StandardBattleStage, STAGE_TABLE};
use dtnext_rules_core::tables::RETRO_TABLE;

const TYPE: &str = "TYPE_MAINSS";
pub(crate) use dtnext_rules_core::activity::{stage_3_8_cleared as entered, STAGE_3_8 as ENTRY};
const FIRST_CLEAR_TOKEN_COUNT: i64 = 40;

struct Chapter {
    id: &'static str,
    token: &'static str,
    zone: &'static str,
    first_stage: &'static str,
    retro: &'static str,
    permanent_unlock: &'static str,
    simulation_group: &'static str,
    favored: &'static [&'static str],
}

const CHAPTERS: [Chapter; 3] = [
    Chapter {
        id: "act2mainss",
        token: "act2mainss_token",
        zone: "act2mainss_zone1",
        first_stage: "st_15-01",
        retro: "permanent_main_1_Dissociative_Recombination",
        permanent_unlock: ENTRY,
        simulation_group: "main_15",
        favored: &["char_4179_monstr", "char_4178_alanna", "char_445_wscoot"],
    },
    Chapter {
        id: "act3mainss",
        token: "act3mainss_token",
        zone: "act3mainss_zone1",
        first_stage: "st_16-01",
        retro: "permanent_main_2_Abnormal_Spectrum",
        permanent_unlock: "st_15-03",
        simulation_group: "main_16",
        favored: &["char_4204_mantra", "char_4207_branch", "char_4208_wintim"],
    },
    Chapter {
        id: "act4mainss",
        token: "act4mainss_token",
        zone: "act4mainss_zone1",
        first_stage: "st_17-01",
        retro: "permanent_main_3_One_Day_More",
        permanent_unlock: "st_16-02",
        simulation_group: "main_17",
        favored: &[
            "char_1052_kalts2",
            "char_4228_closur",
            "char_4225_tanya",
            "char_4226_veen",
            "char_4227_gallus",
        ],
    },
];

fn basic<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    verified_basic(package, id, TYPE)
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    CHAPTERS.iter().any(|chapter| chapter.id == id) && basic(package, id).is_some()
}

pub(crate) fn playing(package: &Package, id: &str, now: i64) -> bool {
    basic(package, id).is_some_and(|row| ActivityPeriod::Play.contains_with_positive_start(row, now))
}

pub(crate) fn rewarding(package: &Package, id: &str, now: i64) -> bool {
    basic(package, id).is_some_and(|row| ActivityPeriod::Claim.contains_with_positive_start(row, now))
}

pub(crate) fn permanent_missions_open(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
) -> bool {
    let chapter = some_or!(CHAPTERS.iter().find(|chapter| chapter.id == id), return false);
    let record = some_or!(basic(package, id), return false);
    if !record.i64("StartTime").is_some_and(|start| now >= start) {
        return false;
    }
    if ActivityPeriod::Play.contains(record, now) {
        entered(state)
    } else {
        stage_cleared(state, chapter.permanent_unlock)
    }
}

pub(crate) fn is_permanent_block(package: &Package, retro_id: &str) -> bool {
    permanent_activity(package, retro_id).is_some()
}

pub(crate) fn permanent_activity(package: &Package, retro_id: &str) -> Option<&'static str> {
    CHAPTERS
        .iter()
        .find(|chapter| chapter.retro == retro_id && basic(package, chapter.id).is_some())
        .map(|chapter| chapter.id)
}

pub(crate) fn permanent_groups() -> impl Iterator<Item = (&'static str, &'static str)> {
    CHAPTERS.iter().map(|chapter| (chapter.id, chapter.retro))
}

fn chapter_for_stage(package: &Package, stage: &str) -> Option<&'static Chapter> {
    let zone = package
        .stage(stage)?
        .str("ZoneId")?;
    CHAPTERS
        .iter()
        .find(|chapter| chapter.zone == zone && basic(package, chapter.id).is_some())
}

pub(crate) fn activity_for_stage(package: &Package, stage: &str) -> Option<&'static str> {
    chapter_for_stage(package, stage).map(|chapter| chapter.id)
}

pub fn is_stage(package: &Package, stage: &str) -> bool {
    activity_for_stage(package, stage).is_some()
}

struct StageTimes {
    chapter: &'static Chapter,
    start: Option<i64>,
    end: Option<i64>,
    limited: Option<i64>,
    permanent: Option<i64>,
}

impl StageTimes {
    fn load(package: &Package, stage: &str) -> Option<Self> {
        let chapter = chapter_for_stage(package, stage)?;
        let row = basic(package, chapter.id)?;
        let valid_from = |table: &str| package.record(table, "StageValidInfo", stage)?.i64("StartTs");
        Some(Self {
            chapter,
            start: row.i64("StartTime"),
            end: row.i64("EndTime"),
            limited: valid_from(STAGE_TABLE),
            permanent: valid_from(RETRO_TABLE),
        })
    }

    fn permanent_at(&self, now: i64) -> bool {
        self.end.is_some_and(|end| now > end)
    }

    fn open(&self, now: i64) -> bool {
        let valid_from = if self.permanent_at(now) {
            self.permanent
        } else if self.end.is_some() && self.start.is_some_and(|start| now >= start) {
            self.limited
        } else {
            None
        };
        valid_from.is_some_and(|start| now >= start)
    }
}

struct EntryStages(std::collections::HashMap<&'static str, StageTimes>);

impl EntryStages {
    fn load(package: &Package) -> Self {
        Self(CHAPTERS.iter()
            .map(|chapter| chapter.first_stage)
            .filter_map(|stage| Some((stage, StageTimes::load(package, stage)?)))
            .collect())
    }
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    Some(StageTimes::load(package, stage)?.open(now))
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    let chapter = some_or!(chapter_for_stage(package, stage), return true);
    let permanent = basic(package, chapter.id)
        .and_then(|row| row.i64("EndTime"))
        .is_some_and(|end| now > end);
    chapter_stage_open(state, package, chapter, stage, permanent)
}

fn chapter_stage_open(
    state: &mut PlayerState,
    package: &Package,
    chapter: &Chapter,
    stage: &str,
    permanent: bool,
) -> bool {
    let prerequisite = if permanent {
        chapter.permanent_unlock
    } else {
        ENTRY
    };
    stage_cleared(state, prerequisite)
        && dtnext_rules_core::stage::has_milestone_access(state, package, chapter.simulation_group, stage)
}

fn sync_wallet(state: &mut PlayerState, id: &str, shop: &str, token: &str, gain: i64) -> RuleResult {
    let shop_coin = ["tshop", shop, "coin"];
    let activity_coin = ["activity", TYPE, id, "coin"];
    let inventory = state.inventory_count(token).max(0);
    let balance = state
        .get_i64(&shop_coin)
        .or_else(|| state.get_i64(&activity_coin))
        .unwrap_or_default()
        .checked_add(inventory)
        .and_then(|balance| balance.checked_add(gain))
        .filter(|&balance| balance >= 0).or_internal("主线活动代币余额无效")?;
    for path in [&activity_coin[..2], &activity_coin[..3], &shop_coin[..2]] {
        if state.get(path) == Some(Value::Null) {
            state.set_value(path, json!({}))?;
        }
    }
    state.set_i64(&shop_coin, balance)?;
    state.set_i64(&activity_coin, balance)?;
    for (field, default) in [("info", json!([])), ("progressInfo", json!({}))] {
        let path = ["tshop", shop, field];
        if state.get(&path).is_none_or(|value| value.is_null()) {
            state.set_value(&path, default)?;
        }
    }
    if inventory > 0 {
        state.inventory_remove_with_delta(token)?;
    }
    Ok(())
}

fn shop<'a>(package: &'a Package, chapter: &Chapter) -> Option<&'a str> {
    basic(package, chapter.id)?.str("TemplateShopId")
}

fn refresh_activity(
    state: &mut PlayerState,
    package: &Package,
    chapter: &Chapter,
    now: i64,
) -> RuleResult {
    if let Some(shop) = shop(package, chapter) {
        sync_wallet(state, chapter.id, shop, chapter.token, 0)?;
    }
    let favored = if playing(package, chapter.id, now) {
        chapter.favored
    } else {
        &[]
    };
    state.set_value(&["activity", TYPE, chapter.id, "favorList"], json!(favored))?;
    Ok(())
}

pub(crate) fn sync_shop(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    shop_id: &str,
) -> RuleResult<bool> {
    let chapter = some_or!(CHAPTERS.iter().find(|chapter| shop(package, chapter) == Some(shop_id)), return Ok(false));
    if !entered(state) || !rewarding(package, chapter.id, now) {
        return Ok(false);
    }
    refresh_activity(state, package, chapter, now)?;
    Ok(true)
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    package: Option<&Package>,
    reward: &RewardBundle,
) -> RuleResult<bool> {
    let package = some_or!(package, return Ok(false));
    let chapter = some_or!(CHAPTERS.iter().find(|chapter| chapter.token == reward.id), return Ok(false));
    let shop = some_or!(shop(package, chapter), return Ok(false));
    sync_wallet(state, chapter.id, shop, chapter.token, reward.count)?;
    Ok(true)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let unlocked = entered(state);
    let entries = package.cached_projection(|| EntryStages::load(package));
    for chapter in &CHAPTERS {
        if unlocked && rewarding(package, chapter.id, now) {
            refresh_activity(state, package, chapter, now)?;
            crate::activities::missions::refresh_mainss_missions(state, package, chapter.id, now)?;
        } else if basic(package, chapter.id)
            .and_then(|row| row.i64("RewardEndTime"))
            .is_some_and(|end| now > end)
        {
            state.remove_value_with_delta(&["activity", TYPE, chapter.id])?;
        }
        let stage = chapter.first_stage;
        let times = entries.0.get(stage);
        let stage_open_now = times.is_some_and(|times| times.open(now));
        if stage_open_now && times.is_some_and(|times| times.permanent_at(now)) {
            let locked = !stage_cleared(state, chapter.permanent_unlock);
            state.set_i64(&["retro", "block", chapter.retro, "locked"], i64::from(locked))?;
            state.set_i64(&["retro", "block", chapter.retro, "open"], 1)?;
        }
        if !state.contains(&["dungeon", "stages", stage])
            && stage_open_now
            && times.is_some_and(|times| {
                chapter_stage_open(state, package, times.chapter, stage, times.permanent_at(now))
            })
        {
            state.seed_dungeon_stage(stage)?;
        }
        crate::activities::missions::refresh_mainss_permanent_missions(state, package, chapter.id, now)?;
    }
    crate::combat::special_story::refresh(state, package, now, None, None)?;
    crate::mainline_clue::refresh(state, package)
}

pub(crate) fn on_clear(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    started_at: i64,
    now: i64,
) -> RuleResult<bool> {
    let before = state.version();
    if let Some(id) = activity_for_stage(package, stage) {
        crate::activities::missions::advance_mainss_missions(state, package, id, stage, started_at)?;
        crate::activities::missions::refresh_mainss_permanent_missions(state, package, id, started_at)?;
    }
    if stage == ENTRY
        || CHAPTERS
            .iter()
            .any(|chapter| stage == chapter.permanent_unlock)
    {
        refresh(state, package, now)?;
    }
    Ok(state.version() != before)
}

fn timely<'a>(package: &'a Package, chapter: &Chapter, started_at: i64) -> Option<Record<'a>> {
    let group = format!("exDrop_{}", chapter.id);
    let row = package.record(STAGE_TABLE, "TimelyStageDropInfo", &group)?;
    (row.i64("StartTs")? <= started_at && started_at <= row.i64("EndTs")?).then_some(row)
}

pub(crate) fn plot_reward(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    started_at: i64,
    stats: &Value,
) -> Option<RewardBundle> {
    let record = crate::activities::shared::stages::stage_record_at(package, stage, started_at)?;
    let drop = record.table("StageDropInfo")?.records("DisplayDetailRewards").find(|item| {
        item.enum_name("DropType", dtnext_data::enums::STAGE_DROP_TYPE) == Some("CONDITION_DROP")
            && item.enum_name("Type", ITEM_TYPE_ENUM) == Some("PLOT_ITEM")
    })?;
    let id = drop.nonempty_str("Id")?;
    if state.inventory_count(id) > 0 {
        return None;
    }
    let enemies = &stats["enemyStats"];
    let earned = match id {
        "main16_spitem_1" => battle_stats::enemy_total(enemies, "REACH_EXIT", |unit| unit == "enemy_3010_mcreep") > 0,
        "main16_spitem_2" => battle_stats::trap_defeats(
            &stats["extraBattleInfo"], enemies, &stats["charStats"], "trap_272_nomstn",
        ) >= 7,
        // 17-18 的 main17_spitem_1 需击碎全部防火墙漏洞。kill_murad 在点击前就已记录，
        // musnake_heal_self 记录首领回血，两者和首领击杀数都不能证明破墙。
        _ => false,
    };
    earned.then(|| RewardBundle::new(id, 1, "PLOT_ITEM"))
}

pub(crate) fn first_rewards(
    package: &Package,
    stage: &str,
    started_at: i64,
    rewards: &mut [RewardBundle],
) {
    let chapter = some_or!(chapter_for_stage(package, stage), return);
    if playing(package, chapter.id, started_at) {
        for reward in rewards
            .iter_mut()
            .filter(|reward| reward.id == chapter.token)
        {
            reward.count = FIRST_CLEAR_TOKEN_COUNT;
        }
    }
}

pub(crate) fn repeat_rewards(
    state: &mut PlayerState,
    package: &Package,
    stage: &StandardBattleStage,
    started_at: i64,
    ap: i64,
    rewards: &mut Vec<RewardBundle>,
) -> bool {
    if ap <= 0 {
        return false;
    }
    let before = rewards.len();
    for chapter in &CHAPTERS {
        let timing = some_or!(timely(package, chapter, started_at), continue);
        let group = some_or!(timing.str("TimelyGroupId"), continue);
        let gate = timing.str("StageUnlock").unwrap_or(ENTRY);
        if stage_cleared(state, gate) && timely_token(package, group, &stage.stage_id, chapter.token) {
            rewards.push(RewardBundle::new(chapter.token, ap, "ACTIVITY_ITEM"));
        }
    }
    rewards.len() != before
}

pub(crate) fn favored(
    package: &Package,
    stage: &StandardBattleStage,
    started_at: i64,
) -> &'static [&'static str] {
    if stage.ap_cost <= 0 || !crate::activities::shared::favor::main_or_resource(package, &stage.stage_id) {
        return &[];
    }
    CHAPTERS
        .iter()
        .find(|chapter| playing(package, chapter.id, started_at))
        .map_or(&[], |chapter| chapter.favored)
}
