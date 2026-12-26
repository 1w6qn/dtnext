//! 「时间啊，向前！」的活动窗口、战时新闻委员会和活动代币。

mod content;

use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use dtnext_rules_core::activity::stage_state;
use dtnext_rules_core::stage::{STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use crate::activities::shared::window::ActivityPeriod;
use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use crate::activities::shared::sidestory::{self, ActivityEntry, stage_cleared as passed};
use dtnext_rules_core::activity::wallet::{ActivityMirror, ActivityWallet, WalletInit};
use dtnext_rules_core::stage::COMPLETE_STATE;
use crate::grant::grant_rewards_with_chars;
use content::{ACTIVITY_TYPE as TYPE, Activity, Paper};
pub(crate) const DROP_RULE: crate::activities::shared::SingleEditionCurrency =
    crate::activities::shared::SingleEditionCurrency {
        prefix: "act55side_",
        coin: COIN,
        open: stage_open,
    };

pub const ID: &str = "act55side";
pub(crate) const MAIN_ENTRY: &str = "main_01-10";
pub(crate) const SHOP: &str = "shop_act55side";
pub(crate) const COIN: &str = "act55side_token_record";
const COIN_PATH: [&str; 4] = ["activity", TYPE, ID, "coin"];
pub(crate) const WALLET: ActivityWallet<'static> = ActivityWallet {
    shop: SHOP,
    token: COIN,
    activity_coin: COIN_PATH,
    mirror: ActivityMirror::Always,
    init: WalletInit::RepairNulls,
    invalid_balance: "失效的记录余额无效",
};
const FAVOR: [&str; 4] = [
    "char_4247_oxi",
    "char_4244_tocka",
    "char_4246_dminon",
    "char_4245_alga",
];
pub(crate) const TRAP_DOMAIN: &str = "template_trap_55side";
const TRAPS: [&str; 3] = ["templateTrap", "domains", TRAP_DOMAIN];
const LOCKED: i64 = 0;
const UNLOCKED: i64 = 1;
const BASE_FINISHED: i64 = 2;
const ADVANCED_FINISHED: i64 = 3;

pub(crate) const MEDAL_ALL: &str = "Act55sideCompleteAllNewspaper";
pub(crate) const MEDAL_SCORE: &str = "Act55sideNewspaperScore";

#[derive(Debug, Clone, Default)]
pub struct Unlocks {
    pub activity_id: String,
    pub outer: bool,
    pub papers: Vec<String>,
}

impl Unlocks {
    pub fn messages(&self) -> impl Iterator<Item = Value> + '_ {
        let id = &self.activity_id;
        let open = self.outer.then(|| json!({"path": "act55sideOuterOpen", "payload": {"actId": id}}));
        open.into_iter().chain(self.papers.iter().map(move |paper| {
            json!({
                "path": "act55sideUnlockNewspaper",
                "payload": {"actId": id, "newspaperId": paper},
            })
        }))
    }
}

pub struct SettleGame {
    pub activity_id: String,
    pub newspaper_id: String,
    pub card_list: Vec<String>,
}

pub struct Settlement {
    pub rewards: Vec<Value>,
    pub score: i64,
    pub prev_state: i64,
    pub prev_score: i64,
    pub push_message: Option<Vec<Value>>,
}

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act55side_")
}

pub fn rewarding(package: &Package, now: i64) -> bool {
    content::basic_info(package, ID).is_some_and(|row| ActivityPeriod::Claim.contains(row, now))
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    passed(state, MAIN_ENTRY)
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> bool {
    if !stage_belongs(stage)
        || !content::basic_info(package, ID)
            .and_then(content::window)
            .is_some_and(|(start, end)| (start..=end).contains(&now))
    {
        return false;
    }
    let valid = package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage);
    let base_valid = || {
        package.record(
            STAGE_TABLE,
            STAGE_VALID_INFO_CONTAINER,
            stage.strip_suffix("#f#")?,
        )
    };
    valid.or_else(base_valid).is_some_and(|row| sidestory::valid_at(row, now))
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char: &str) -> bool {
    sidestory::battle::stage_favor_bonus(&FAVOR, char, || {
        stage_open(package, stage, started_at)
    })
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> RuleResult<Unlocks> {
    if cleared_stage.is_some_and(|stage| stage != MAIN_ENTRY && !stage_belongs(stage))
        || !rewarding(package, now)
        || !entered(state)
    {
        return Ok(Unlocks::default());
    }
    WALLET.credit(state, 0)?;
    let activity = some_or!(content::active(package, now)?, return Ok(Unlocks::default()));
    if cleared_stage.is_none() {
        seed_stage_entries(state, package, now)?;
    }
    let papers = refresh_papers(state, &activity, now)?;
    papers.save_score(state, package, &activity)?;
    Ok(papers.unlocks)
}

fn seed_stage_entries(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    sidestory::seed_stage_entries(
        state,
        package,
        now,
        ["act55side_st01", "act55side_ex01", "act55side_s01"],
        |_, id| stage_open(package, id, now),
    )
}

struct Newspapers {
    unlocks: Unlocks,
    open: bool,
    total: i64,
}

impl Newspapers {
    fn save_score(&self, state: &mut PlayerState, package: &Package, activity: &Activity) -> RuleResult {
        state.set_i64(&["activity", TYPE, &activity.id, "totalHighScore"], self.total)?;
        sync_influence(state, package, activity, self.total, self.open)
    }
}

fn refresh_papers(state: &mut PlayerState, activity: &Activity, now: i64) -> RuleResult<Newspapers> {
    let id = &activity.id;
    let base = ["activity", TYPE, id];
    state.set_if_missing_or_null(&base, || json!({}))?;
    let previous = state.object_row(&base).and_then(|row| row.get_bool("outerOpen"));
    let entry = ActivityEntry::resolve(previous, || {
        stage_state(state, &activity.entry_stage) >= COMPLETE_STATE
    });
    let mut unlocks = Unlocks {
        activity_id: id.clone(),
        outer: entry.newly_opened(),
        papers: Vec::new(),
    };
    state.set_value(&["activity", TYPE, id, "favorList"], json!(FAVOR))?;
    state.set_value(&["activity", TYPE, id, "outerOpen"], json!(entry.open))?;
    let mut total = 0;
    for paper in &activity.papers {
        let path = ["activity", TYPE, id, "newspaperMap", &paper.id];
        let saved = state.object_row(&path).filter(|row| !row.is_null());
        let previous = saved.and_then(|row| row.get_i64("state")).unwrap_or(LOCKED);
        let score = saved.and_then(|row| row.get_i64("highScore")).unwrap_or_default();
        let missing = saved.is_none();
        // 首份报纸从活动首秒开放，各日新增报纸的表值为开放前一秒。
        let date_open = paper.unlock_ts <= activity.start || now > paper.unlock_ts;
        if previous == LOCKED && entry.open && date_open && passed(state, &paper.unlock_stage) {
            state.set_value(
                &path,
                json!({"highScore": score, "state": UNLOCKED, "cardList": []}),
            )?;
            if !unlocks.outer {
                unlocks.papers.push(paper.id.clone());
            }
        } else if missing {
            state.set_value(
                &path,
                json!({"highScore": 0, "state": LOCKED, "cardList": []}),
            )?;
        }
        total += score;
    }
    Ok(Newspapers { unlocks, open: entry.open, total })
}

fn sync_influence(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    total: i64,
    outer_open: bool,
) -> RuleResult {
    let level = activity
        .influence_thresholds
        .iter()
        .filter(|(score, _)| *score <= total && outer_open)
        .map(|(_, level)| *level)
        .max()
        .unwrap_or_default();
    let Some(traps) = package
        .record(content::TABLE, "ActivityTraps", TRAP_DOMAIN)
        .and_then(|domain| domain.list("TemplateTraps"))
    else {
        return Ok(());
    };
    let current = content::trap_for_level(traps, level);
    // 各档符文独立提供完整的费用减免，战斗只使用当前最高档。
    let owned = [TRAPS[0], TRAPS[1], TRAPS[2], "traps"];
    if let Some(previous) = state.object_keys(&owned) {
        for id in previous {
            if current != Some(id.as_str()) {
                state.remove_value_with_delta(&[owned[0], owned[1], owned[2], owned[3], &id])?;
            }
        }
    } else {
        state.set_value(&owned, json!({}))?;
    }
    if let Some(id) = current {
        state.set_value(
            &[owned[0], owned[1], owned[2], owned[3], id],
            json!({"count": 1}),
        )?;
    }
    let squad: Vec<_> = current.into_iter().collect();
    state.set_value(&[TRAPS[0], TRAPS[1], TRAPS[2], "squad"], json!(squad))?;
    Ok(())
}

pub(crate) fn valid_trap_squad(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    squad: &[String],
) -> bool {
    content::basic_info(package, ID)
        .and_then(content::window)
        .is_some_and(|(start, end)| (start..=end).contains(&now))
        && entered(state)
        && state.get(&[TRAPS[0], TRAPS[1], TRAPS[2], "squad"]) == Some(json!(squad))
}

pub fn settle_game(
    player: crate::PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SettleGame,
) -> RuleResult<Settlement> {
    let state = player.state;
    let activity_id = command.activity_id.as_str();
    let newspaper_id = command.newspaper_id.as_str();
    let card_list = command.card_list.as_slice();
    let activity = content::load(package, activity_id)?;
    RuleError::reject_if(!(activity.start..=activity.end).contains(&now) || !entered(state), "战时新闻委员会当前不可印刷")?;
    let paper = activity
        .papers
        .iter().find(|paper| paper.id == newspaper_id).or_bad_request("未知的报纸版面")?;
    let score = score(paper, card_list)?;
    let mut papers = refresh_papers(state, &activity, now)?;
    let path = ["activity", TYPE, activity_id, "newspaperMap", newspaper_id];
    let state_path = [
        "activity",
        TYPE,
        activity_id,
        "newspaperMap",
        newspaper_id,
        "state",
    ];
    let prev_state = state.get_i64(&state_path).unwrap_or(LOCKED);
    if !papers.open
        || !(UNLOCKED..=ADVANCED_FINISHED).contains(&prev_state)
    {
        return Err(RuleError::bad_request("报纸版面尚未开放"));
    }
    let prev_score = high_score(state, activity_id, newspaper_id).unwrap_or(0);
    let next_state = if score >= paper.advanced_target {
        ADVANCED_FINISHED
    } else {
        prev_state.max(BASE_FINISHED)
    };
    let mut bundles = Vec::new();
    if prev_state < BASE_FINISHED {
        bundles.extend_from_slice(&paper.base_rewards);
    }
    if prev_state < ADVANCED_FINISHED && next_state == ADVANCED_FINISHED {
        bundles.extend_from_slice(&paper.advanced_rewards);
    }
    let rewards = grant_rewards_with_chars(state, package, now, &bundles)?.reward_items;
    if prev_state < BASE_FINISHED || score > prev_score {
        state.set_value(
            &path,
            json!({"highScore": score, "state": next_state, "cardList": card_list}),
        )?;
        papers.total = papers.total - prev_score + score;
    } else if next_state != prev_state {
        state.set_i64(&state_path, next_state)?;
    }
    papers.save_score(state, package, &activity)?;
    settle_activity_medals(state, package, now, ActivityScope::Newspaper(activity_id))?;
    let messages: Vec<_> = papers.unlocks.messages().collect();
    Ok(Settlement {
        rewards,
        score,
        prev_state,
        prev_score,
        push_message: (!messages.is_empty()).then_some(messages),
    })
}

fn score(paper: &Paper, cards: &[String]) -> RuleResult<i64> {
    RuleError::reject_if(cards.len() != paper.slots, "请填满报纸的所有空栏")?;
    let mut used = BTreeSet::new();
    let mut total = 0;
    for id in cards {
        RuleError::reject_if(!used.insert(id), "同一份稿件不能重复使用")?;
        total += paper
            .card_scores
            .get(id).or_bad_request("该报纸无法使用这份稿件")?;
    }
    Ok(total)
}

pub(crate) fn high_score(
    state: &mut PlayerState,
    activity_id: &str,
    paper_id: &str,
) -> Option<i64> {
    state.get_i64(&[
        "activity",
        TYPE,
        activity_id,
        "newspaperMap",
        paper_id,
        "highScore",
    ])
}

pub(crate) fn completed_all(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
) -> Option<bool> {
    if !state.contains(&["activity", TYPE, activity_id, "newspaperMap"]) {
        return None;
    }
    let activity = content::load(package, activity_id).ok()?;
    Some(activity.papers.iter().all(|paper| {
        state
            .get_i64(&[
                "activity",
                TYPE,
                activity_id,
                "newspaperMap",
                &paper.id,
                "state",
            ])
            .is_some_and(|value| value >= BASE_FINISHED)
    }))
}
