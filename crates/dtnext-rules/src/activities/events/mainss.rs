//! EP15 至 EP17 的限时与常驻关卡共用同一份通关存档。

use dtnext_data::{Package, Record};
use dtnext_rules_core::stage::{StandardBattleStage, STAGE_TABLE, STAGES_CONTAINER};
use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
use dtnext_rules_core::tables::RETRO_TABLE;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::{RewardBundle, RuleError};

const TYPE: &str = "TYPE_MAINSS";
pub(crate) const ENTRY: &str = "main_03-08";
const FIRST_CLEAR_TOKEN_COUNT: i64 = 40;

struct Chapter {
    id: &'static str,
    token: &'static str,
    zone: &'static str,
    first_stage: &'static str,
    retro: &'static str,
    permanent_unlock: &'static str,
    simulation_group: &'static str,
    special_stories: &'static [&'static str],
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
        special_stories: &[],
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
        special_stories: &["spst_16-01", "spst_16-02", "spst_16-03", "spst_16-04"],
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
        special_stories: &["spst_17-01"],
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
    let record = package.record(TABLE, "BasicInfo", id)?;
    (package.enum_name("enum__Torappu_ActivityType", record.i64("Type")?) == Some(TYPE))
        .then_some(record)
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    CHAPTERS.iter().any(|chapter| chapter.id == id) && basic(package, id).is_some()
}

fn in_window(record: &Record<'_>, end: &str, now: i64) -> bool {
    matches!((record.i64("StartTime"), record.i64(end)), (Some(start), Some(end)) if start <= now && now <= end)
}

pub(crate) fn playing(package: &Package, id: &str, now: i64) -> bool {
    basic(package, id).is_some_and(|record| in_window(&record, "EndTime", now))
}

pub(crate) fn rewarding(package: &Package, id: &str, now: i64) -> bool {
    basic(package, id).is_some_and(|record| in_window(&record, "RewardEndTime", now))
}

fn passed(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or(0)
        >= 2
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    passed(state, ENTRY)
}

pub(crate) fn permanent_missions_open(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
) -> bool {
    let Some(chapter) = CHAPTERS.iter().find(|chapter| chapter.id == id) else {
        return false;
    };
    let Some(record) = basic(package, id) else {
        return false;
    };
    if !record.i64("StartTime").is_some_and(|start| now >= start) {
        return false;
    }
    if in_window(&record, "EndTime", now) {
        entered(state)
    } else {
        passed(state, chapter.permanent_unlock)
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
        .record(STAGE_TABLE, STAGES_CONTAINER, stage)?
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

pub(crate) fn is_permanent_stage(package: &Package, stage: &str, now: i64) -> bool {
    activity_for_stage(package, stage).is_some_and(|id| {
        basic(package, id)
            .and_then(|row| row.i64("EndTime"))
            .is_some_and(|end| now > end)
    })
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
            .flat_map(|chapter| std::iter::once(chapter.first_stage).chain(chapter.special_stories.iter().copied()))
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
    let Some(chapter) = chapter_for_stage(package, stage) else {
        return true;
    };
    let permanent = basic(package, chapter.id)
        .and_then(|row| row.i64("EndTime"))
        .is_some_and(|end| now > end);
    chapter_stage_open(state, package, chapter, stage, now, permanent)
}

fn chapter_stage_open(
    state: &mut PlayerState,
    package: &Package,
    chapter: &Chapter,
    stage: &str,
    now: i64,
    permanent: bool,
) -> bool {
    let prerequisite = if permanent {
        chapter.permanent_unlock
    } else {
        ENTRY
    };
    passed(state, prerequisite)
        && dtnext_rules_core::stage::has_milestone_access(state, package, chapter.simulation_group, stage)
        && (!chapter.special_stories.contains(&stage)
            || special_story_requirements(state, package, stage, now))
}

pub(crate) fn accessible_special_stories(state: &mut PlayerState, package: &Package, now: i64) -> Vec<String> {
    let entries = package.cached_projection(|| EntryStages::load(package));
    CHAPTERS.iter().flat_map(|chapter| chapter.special_stories.iter().copied())
        .filter(|stage| entries.0.get(stage).is_some_and(|times| {
            times.open(now) && chapter_stage_open(
                state, package, times.chapter, stage, now, times.permanent_at(now),
            )
        }))
        .map(str::to_owned)
        .collect()
}

pub(crate) fn is_special_story(package: &Package, stage: &str) -> bool {
    stage.starts_with("spst_")
        && chapter_for_stage(package, stage)
            .is_some_and(|chapter| chapter.special_stories.contains(&stage))
}

fn special_story_requirements(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    let Some(row) = crate::activities::shared::stages::stage_record_at(package, stage, now) else {
        return false;
    };
    let key = row
        .list("S_extraInfo")
        .and_then(|list| list.table(0))
        .and_then(|info| info.str("KeyItemId"));
    if !key.is_some_and(|key| state.inventory_count(key) > 0) {
        return false;
    }
    row.list("S_extraCondition").is_some_and(|list| {
        !list.is_empty()
            && (0..list.len()).all(|index| {
                let Some(condition) = list.table(index) else {
                    return false;
                };
                condition.str("Template") == Some("ReadStorySome")
                    && condition
                        .list("UnlockParam")
                        .and_then(|params| params.str(0))
                        .is_some_and(|required_stage| passed(state, required_stage))
            })
    })
}

pub(crate) fn record_special_story(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> Result<bool, RuleError> {
    let first = ["dungeon", "cowLevel", stage, "fts"];
    if !is_special_story(package, stage) || state.get_i64(&first).is_some_and(|ts| ts > 0) {
        return Ok(false);
    }
    state.set_value(&["dungeon", "cowLevel", stage, "id"], json!(stage))?;
    if !state.contains(&["dungeon", "cowLevel", stage, "rts"]) {
        state.set_i64(&["dungeon", "cowLevel", stage, "rts"], -1)?;
    }
    Ok(state.set_i64(&first, now)?)
}

fn sync_wallet(
    state: &mut PlayerState,
    id: &str,
    shop: &str,
    token: &str,
    gain: i64,
) -> Result<(), RuleError> {
    let shop_coin = ["tshop", shop, "coin"];
    let activity_coin = ["activity", TYPE, id, "coin"];
    let inventory = state.inventory_count(token).max(0);
    let balance = state
        .get_i64(&shop_coin)
        .or_else(|| state.get_i64(&activity_coin))
        .unwrap_or_default()
        .checked_add(inventory)
        .and_then(|balance| balance.checked_add(gain))
        .filter(|&balance| balance >= 0)
        .ok_or_else(|| RuleError::internal("主线活动代币余额无效"))?;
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
) -> Result<(), RuleError> {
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
) -> Result<bool, RuleError> {
    let Some(chapter) = CHAPTERS
        .iter()
        .find(|chapter| shop(package, chapter) == Some(shop_id))
    else {
        return Ok(false);
    };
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
) -> Result<bool, RuleError> {
    let Some(package) = package else {
        return Ok(false);
    };
    let Some(chapter) = CHAPTERS.iter().find(|chapter| chapter.token == reward.id) else {
        return Ok(false);
    };
    let Some(shop) = shop(package, chapter) else {
        return Ok(false);
    };
    sync_wallet(state, chapter.id, shop, chapter.token, reward.count)?;
    Ok(true)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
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
            let open = passed(state, chapter.permanent_unlock);
            state.set_value(
                &["retro", "block", chapter.retro, "locked"],
                Value::Bool(!open),
            )?;
            state.set_value(
                &["retro", "block", chapter.retro, "open"],
                Value::Bool(open),
            )?;
        }
        // 特殊剧情与入口关卡共用入口资格，写入关卡和剧情记录不会改变前置通关或模拟积分。
        let mut access = None;
        let mut entry_open = |state: &mut PlayerState| *access.get_or_insert_with(|| {
            times.is_none_or(|times| {
                chapter_stage_open(state, package, times.chapter, stage, now, times.permanent_at(now))
            })
        });
        let path = ["dungeon", "stages", stage];
        if !state.contains(&path)
            && stage_open_now
            && entry_open(state)
        {
            state.seed_dungeon_stage(stage)?;
        }
        for &special in chapter.special_stories {
            let path = ["dungeon", "cowLevel", special];
            if !state.contains(&path)
                && entries.0.get(special).is_some_and(|times| times.open(now))
                && entry_open(state)
            {
                state.set_value(&path, json!({"id": special, "fts": -1, "rts": -1}))?;
            }
        }
        crate::activities::missions::refresh_mainss_permanent_missions(state, package, chapter.id, now)?;
    }
    crate::mainline_clue::refresh(state, package)
}

pub(crate) fn on_clear(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    started_at: i64,
    now: i64,
) -> Result<bool, RuleError> {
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

fn timely_stage(package: &Package, group: &str, stage: &str, token: &str) -> bool {
    let Some(rows) = package
        .record(STAGE_TABLE, "TimelyTable", group)
        .and_then(|row| row.list("DropInfo"))
    else {
        return false;
    };
    (0..rows.len())
        .filter_map(|index| rows.table(index))
        .find(|row| row.str("Key") == Some(stage))
        .and_then(|row| row.table("Value"))
        .and_then(|row| row.list("DisplayDetailRewards"))
        .is_some_and(|list| {
            (0..list.len())
                .filter_map(|index| list.table(index))
                .any(|item| item.str("Id") == Some(token))
        })
}

pub(crate) fn first_rewards(
    package: &Package,
    stage: &str,
    started_at: i64,
    rewards: &mut [RewardBundle],
) {
    let Some(chapter) = chapter_for_stage(package, stage) else {
        return;
    };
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
        let Some(timing) = timely(package, chapter, started_at) else {
            continue;
        };
        let Some(group) = timing.str("TimelyGroupId") else {
            continue;
        };
        let gate = timing.str("StageUnlock").unwrap_or(ENTRY);
        if passed(state, gate) && timely_stage(package, group, &stage.stage_id, chapter.token) {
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
    if stage.ap_cost <= 0 {
        return &[];
    }
    let Some(row) = package.record(STAGE_TABLE, STAGES_CONTAINER, &stage.stage_id) else {
        return &[];
    };
    let kind = package.enum_name("enum__Torappu_StageType", row.i64("StageType").unwrap_or(0));
    if !matches!(kind, Some("MAIN" | "DAILY")) {
        return &[];
    }
    CHAPTERS
        .iter()
        .find(|chapter| playing(package, chapter.id, started_at))
        .map_or(&[], |chapter| chapter.favored)
}
