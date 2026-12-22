//! 次生预案的活动窗口、投影和奖励。战报与产线时钟属于服务端扩展状态。

pub(crate) mod missions;
mod outpost;
mod production;
mod roster;
mod tech;

use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::tables::{ACTIVITY_TABLE as TABLE, ITEM_TABLE};
use crate::activities::shared::window::ActivityWindow;
use std::collections::BTreeMap;

pub(crate) use dtnext_data::record::{rows, key_values as entries, strings};
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use crate::grant::grant_rewards_with_chars;
use roster::{Recruit, Troop};

pub const MAIN_ENTRY: &str = "main_01-10";
pub(crate) const ID: &str = "act1vhalfidle";
const TYPE: &str = "HALFIDLE_VERIFY1";
const SAVE: [&str; 3] = ["activity", TYPE, ID];
const EXT: &str = "halfidle";

pub fn is_activity(id: &str) -> bool {
    id == ID
}

pub(crate) use dtnext_rules_core::activity::halfidle_stage_belongs as stage_belongs;

struct Content<'a> {
    detail: Record<'a>,
    constants: Record<'a>,
    items: Record<'a>,
    start: i64,
    end: i64,
    reward_end: i64,
}

impl<'a> Content<'a> {
    fn load(package: &'a Package) -> Option<Self> {
        let basic = package.record(TABLE, "BasicInfo", ID)?;
        if package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, basic.i64("Type")?) != Some(TYPE) {
            return None;
        }
        let root = package.root_record(TABLE, "clz_Torappu_ActivityTable")?;
        let detail = entries(root.table("Activity")?.list("TypeAct1VHalfIdleData"))
            .find_map(|(id, row)| (id == ID).then_some(row))?;
        let (start, end, reward_end) = ActivityWindow::from_fields(basic)?.bounds();
        Some(Self {
            detail,
            constants: detail.table("ConstData")?,
            items: root.table("HalfIdleData")?,
            start,
            end,
            reward_end,
        })
    }

    fn stage(&self, id: &str) -> Option<Record<'a>> {
        entries(self.detail.list("StageProductionData"))
            .find_map(|(key, row)| (key == id).then_some(row))
    }

    fn milestone_id(&self) -> RuleResult<&'a str> {
        self.constants
            .str("MilestoneId").or_internal("次生预案缺少建设促进计划点数配置")
    }

    fn item_key(&self, id: &str) -> Option<&'a str> {
        let short = id.strip_prefix("act1vhalfidle_").unwrap_or(id);
        entries(self.items.list("ItemData"))
            .filter(|(_, row)| row.str("ActId") == Some(ID))
            .find_map(|(key, _)| (key == id || key == short).then_some(key))
    }

    fn playing(&self, now: i64) -> bool {
        (self.start..=self.end).contains(&now)
    }

    fn rewarding(&self, now: i64) -> bool {
        (self.start..=self.reward_end).contains(&now)
    }
}

pub(crate) fn rewarding(package: &Package, now: i64) -> bool {
    Content::load(package).is_some_and(|content| content.rewarding(now))
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct Progress {
    coin: i64,
    global_ban: bool,
    troop: Troop,
    stage: BTreeMap<String, Stage>,
    settle_info: Option<Settlement>,
    production: production::Production,
    recruit: Recruit,
    milestone: Milestone,
    inventory: BTreeMap<String, i64>,
    tech: tech::Tech,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct Stage {
    rate: Option<BTreeMap<String, i64>>,
    boss_state: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Settlement {
    rate: BTreeMap<String, i64>,
    boss_state: i64,
    stage_id: String,
    progress: i64,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Milestone {
    point: i64,
    got: Vec<String>,
}

#[derive(Clone, Copy, Debug)]
pub enum Upgrade {
    Level,
    Skill,
    Evolve,
}

#[derive(Debug)]
pub enum Action {
    Start {
        stage: String,
        slots: Value,
        traps: Vec<String>,
    },
    Finish {
        data: String,
        stats: Value,
        settlement: Value,
    },
    RefreshProduct,
    Harvest,
    ReplaceRate {
        stage: String,
        replace: bool,
    },
    UnlockTech(String),
    RecruitNormal {
        pool: String,
        count: i64,
    },
    RecruitDirect {
        pool: String,
        character: String,
    },
    Upgrade {
        character: String,
        target: i64,
        kind: Upgrade,
    },
    SetAssist {
        index: i64,
        friend: Value,
    },
}

pub struct Claim {
    pub milestones: Vec<String>,
    pub items: Vec<Value>,
}

fn entered(state: &mut PlayerState) -> bool {
    stage_cleared(state, MAIN_ENTRY)
}

fn load(state: &mut PlayerState) -> RuleResult<Progress> {
    state
        .get(&SAVE)
        .filter(|value| !value.is_null())
        .map(serde_json::from_value)
        .transpose()
        .map(|progress| progress.unwrap_or_default())
        .map_err(RuleError::from)
}

fn save(state: &mut PlayerState, progress: &Progress) -> RuleResult {
    // 客户端对字典合并 delta，显式删除已撤下的未任命助战实例。
    for key in state
        .object_keys(&["activity", TYPE, ID, "troop", "char"])
        .unwrap_or_default()
    {
        if !progress.troop.chars.contains_key(&key) {
            state.remove_value_with_delta(&["activity", TYPE, ID, "troop", "char", &key])?;
        }
    }
    state.set_value(&SAVE, serde_json::to_value(progress)?)?;
    Ok(())
}

fn initialize(
    state: &mut PlayerState,
    package: &Package,
    content: &Content<'_>,
    progress: &mut Progress,
) -> RuleResult {
    if progress.production.refresh_ts <= 0 {
        progress.production.refresh_ts = content.start;
        progress.production.harvest_ts = content.start;
    }
    for stage in strings(content.detail.list("StageIds")) {
        progress.stage.entry(stage.to_owned()).or_default();
    }
    tech::initialize(progress, content);
    roster::init(progress, content, state, package)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<Vec<String>> {
    let content = some_or!(Content::load(package).filter(|content| content.rewarding(now)), return Ok(Vec::new()));
    if !entered(state) {
        return Ok(Vec::new());
    }
    let mut progress = load(state)?;
    initialize(state, package, &content, &mut progress)?;
    production::accrue(state, &content, &mut progress.production, now)?;
    save(state, &progress)?;
    missions::sync(state, package, now)?;
    outpost::unlock_stages(state, package, &content, now)
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    action: &Action,
    seed: u64,
    battle_id: &str,
) -> RuleResult<Value> {
    let content = Content::load(package)
        .filter(|content| is_activity(activity_id) && content.rewarding(now) && entered(state))
        .or_bad_request("次生预案未开放")?;
    let mut progress = load(state)?;
    initialize(state, package, &content, &mut progress)?;
    RuleError::reject_if(progress.global_ban, "次生预案玩法已受限")?;
    RuleError::reject_if(!content.playing(now) && matches!(action, Action::Start { .. }), "支点建设已结束")?;
    // 新产线从本次操作时刻生效，旧产线先完成其已运行时间的结算。
    if matches!(
        action,
        Action::Finish { .. }
            | Action::RefreshProduct
            | Action::Harvest
            | Action::ReplaceRate { .. }
    ) {
        production::accrue(state, &content, &mut progress.production, now)?;
    }
    let previous_troop = progress.troop.clone();
    let previous_inventory = progress.inventory.clone();
    let mut gained = BTreeMap::new();
    let body = match action {
        Action::Start {
            stage,
            slots,
            traps,
        } => outpost::start(
            state, package, &content, &progress, now, stage, slots, traps, battle_id,
        )?,
        Action::Finish {
            data,
            stats,
            settlement,
        } => outpost::finish(
            state,
            package,
            &content,
            &mut progress,
            now,
            data,
            stats,
            settlement,
            &mut gained,
        )?,
        Action::RefreshProduct => json!({}),
        Action::Harvest => {
            gained = production::harvest(&mut progress.production, now);
            let points = credit(&mut progress, &content, &gained)?;
            json!({"milestoneAdd": points, "items": item_list(&gained)})
        }
        Action::ReplaceRate { stage, replace } => {
            let settlement = progress
                .settle_info
                .take()
                .filter(|settlement| &settlement.stage_id == stage).or_bad_request("支点没有待确认的产线")?;
            if *replace {
                progress.stage.entry(stage.clone()).or_default().rate = Some(settlement.rate);
                production::sync_rate(&content, &mut progress);
            }
            json!({})
        }
        Action::UnlockTech(node) => {
            let (response, items) = tech::unlock(&mut progress, &content, node)?;
            gained = items;
            response
        }
        Action::RecruitNormal { pool, count } => {
            roster::recruit_normal(&mut progress, &content, state, package, pool, *count, seed)?
        }
        Action::RecruitDirect { pool, character } => {
            roster::recruit_direct(&mut progress, &content, state, package, pool, character)?
        }
        Action::Upgrade {
            character,
            target,
            kind,
        } => {
            let response = roster::upgrade(
                &mut progress,
                &content,
                state,
                package,
                character,
                *target,
                *kind,
            )?;
            if matches!(kind, Upgrade::Evolve) {
                missions::evolve(state, character, *target)?;
                if let Some((id, count)) = response["item"]["itemId"]
                    .as_str()
                    .and_then(|id| {
                        Some((content.item_key(id)?, response["item"]["count"].as_i64()?))
                    })
                    .filter(|(_, count)| *count > 0)
                {
                    gained.insert(id.to_owned(), count);
                }
            }
            response
        }
        Action::SetAssist { index, friend } => {
            roster::set_assist(&mut progress, &content, state, package, *index, friend)?
        }
    };
    for (inst, operator) in &progress.troop.chars {
        if !operator.is_assist && !previous_troop.chars.contains_key(inst) {
            crate::system_push::enqueue(state, "act1halfidleGetChar",
                json!({"actId":ID,"charInstId":inst,"charId":operator.char_id}))?;
        }
    }
    for trap in progress.troop.trap.iter().filter(|trap| !previous_troop.trap.contains(trap)) {
        crate::system_push::enqueue(state, "act1halfidleGetTrap", json!({"actId":ID,"trapId":trap}))?;
    }
    notify_items(state, &previous_inventory, &gained)?;
    save(state, &progress)?;
    missions::gain_items(state, &gained)?;
    missions::sync(state, package, now)?;
    Ok(body)
}

fn credit(
    progress: &mut Progress,
    content: &Content<'_>,
    gained: &BTreeMap<String, i64>,
) -> RuleResult<i64> {
    let point_id = content.milestone_id()?;
    let points = gained.get(point_id).copied().unwrap_or(0);
    progress.milestone.point = progress
        .milestone
        .point
        .saturating_add(points)
        .min(i32::MAX.into());
    for (id, count) in gained.iter().filter(|(id, _)| id.as_str() != point_id) {
        let item = progress.inventory.entry(id.clone()).or_default();
        *item = item.saturating_add(*count).min(i32::MAX.into());
    }
    Ok(points)
}

fn full_item_id(id: &str) -> String {
    if id.starts_with("act1vhalfidle_") {
        id.to_owned()
    } else {
        format!("act1vhalfidle_{id}")
    }
}

fn item_list(items: &BTreeMap<String, i64>) -> Vec<Value> {
    items
        .iter()
        .filter(|(_, count)| **count > 0)
        .map(|(id, count)| json!({"itemId": full_item_id(id), "count": count}))
        .collect()
}

fn notify_items(
    state: &mut PlayerState,
    inventory: &BTreeMap<String, i64>,
    gained: &BTreeMap<String, i64>,
) -> RuleResult {
    for (id, count) in gained {
        if *count <= 0 || inventory.get(id).copied().unwrap_or_default() > 0 {
            continue;
        }
        let seen = ["halfidle", "noticedItem", id];
        if crate::ext::ext_get(state, &seen).is_none() {
            crate::ext::ext_set(state, &seen, json!(true))?;
            crate::system_push::enqueue(state, "act1halfidleGetItem",
                json!({"actId":ID,"itemId":full_item_id(id)}))?;
        }
    }
    Ok(())
}

pub(crate) const ELITE_PACK: &str = "act1vhalfidle_itempack_asc";

pub(crate) fn elite_pack_contents(
    package: &Package,
    reward: &RewardBundle,
) -> RuleResult<Vec<RewardBundle>> {
    let invalid = || RuleError::internal("次生预案精英进阶信物的内容包定义无效");
    if reward.id != ELITE_PACK || reward.item_type != "ITEM_PACK" {
        return Err(invalid());
    }
    let contents = package
        .record(ITEM_TABLE, "ItemPackInfos", ELITE_PACK)
        .filter(|row| row.str("PackId") == Some(ELITE_PACK))
        .and_then(|row| row.list("Content"))
        .filter(|rows| !rows.is_empty())
        .ok_or_else(invalid)?;
    (0..contents.len())
        .map(|index| {
            let row = contents.table(index).ok_or_else(invalid)?;
            let mut item = RewardBundle::from_record(package, row);
            if !item.id.starts_with("act1vhalfidle_") || item.item_type != "ACTIVITY_ITEM" {
                return Err(invalid());
            }
            item.count = item.count.checked_mul(reward.count)
                .filter(|count| *count > 0)
                .ok_or_else(invalid)?;
            Ok(item)
        })
        .collect()
}

pub(crate) fn grant_activity_item(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<bool> {
    if !reward.id.starts_with("act1vhalfidle_") {
        return Ok(false);
    }
    let content = some_or!(Content::load(package), return Ok(false));
    let key = some_or!(content.item_key(&reward.id), return Ok(false));
    let mut progress = load(state)?;
    let gained = BTreeMap::from([(key.to_owned(), reward.count)]);
    notify_items(state, &progress.inventory, &gained)?;
    credit(&mut progress, &content, &gained)?;
    save(state, &progress)?;
    if content.rewarding(now) {
        missions::gain_items(state, &gained)?;
    }
    Ok(true)
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    milestone: Option<&str>,
) -> RuleResult<Claim> {
    let content = Content::load(package)
        .filter(|content| content.rewarding(now) && entered(state)).or_bad_request("建设促进计划未开放")?;
    let mut progress = load(state)?;
    initialize(state, package, &content, &mut progress)?;
    let mut milestones = Vec::new();
    let mut rewards = Vec::new();
    for row in rows(content.detail.list("MilestoneList")) {
        let id = some_or!(row.str("MilestoneId"), continue);
        if milestone.is_some_and(|target| target != id)
            || progress.milestone.got.iter().any(|got| got == id)
            || row.i64("AvailTime").is_none_or(|available| available > now)
            || row
                .i64("TokenNum")
                .is_none_or(|target| target > progress.milestone.point)
        {
            continue;
        }
        let bundle = row
            .table("Reward")
            .map(|reward| RewardBundle::from_record(package, reward))
            .filter(|reward| !reward.id.is_empty() && reward.count > 0)
            .or_internal("建设促进计划奖励配置无效")?;
        progress.milestone.got.push(id.to_owned());
        milestones.push(id.to_owned());
        rewards.push(bundle);
    }
    RuleError::reject_if(milestone.is_some() && rewards.is_empty(), "建设促进计划奖励无法领取")?;
    save(state, &progress)?;
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    missions::sync(state, package, now)?;
    Ok(Claim {
        milestones,
        items,
    })
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::halfidle::{
        missions::{active, Progress},
        ID,
    };

    pub(crate) fn refresh(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        if !active(state, pkg, now) {
            return Ok(());
        }
        let (group, missions) = some_or!(activity_missions(pkg, ID), return Ok(()));
        refresh_group(state, pkg, &group, &missions)
    }

    pub(crate) fn refresh_group(
        state: &mut PlayerState,
        pkg: &Package,
        group: &GroupDef,
        missions: &[MissionDef],
    ) -> RuleResult {
        if !group_unlocked(state, group) {
            return Ok(());
        }
        let mut progress = Progress::read(state);
        for meta in missions {
            if !conditions_met(state, pkg, meta)
                || state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
            {
                continue;
            }
            let previous = saved_value(state, meta);
            if let Some((target, value)) = progress.task(pkg, meta, previous) {
                set_node(
                    state,
                    meta,
                    MISSION_STATE_ACTIVE,
                    target,
                    value.max(previous),
                )?;
            }
        }
        progress.save_baselines(state)?;
        ensure_group_marker(state, ID)?;
        complete_rewardless_activity_group(state, ID, group)
    }
}
