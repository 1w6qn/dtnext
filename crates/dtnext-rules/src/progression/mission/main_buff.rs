//! 国服第十二章预热「战备支援」的任务与信赖加成。

use super::*;
use dtnext_rules_core::stage::StandardBattleStage;

pub const ID: &str = "act1mainbuff";
const KIND: &str = "MAIN_BUFF";
const ENTRY: &[&str] = &["activity", KIND, ID];
const FAVOR_LIST: &[&str] = &["activity", KIND, ID, "favorList"];
const GROUP: &[&str] = &["mission", "missionGroups", ID];
const PREVIEW_OPERATORS: &[&str] = &[
    "char_479_sleach",
    "char_4039_horn",
    "char_4072_ironmn",
    "char_473_mberry",
    "char_4040_rockr",
    "char_4071_peper",
    "char_484_robrta",
    "char_4041_chnut",
    "char_4062_totter",
];
const EP12_OPERATORS: &[&str] = &["char_4087_ines", "char_464_cement", "char_491_humus"];
const EP12_REWARD_OPERATOR: &str = "char_154_morgan";
// 新干员登场与战备支援二期分别公布，内容表中的二期切换早于纪念活动。
const EP12_DEBUT_START: i64 = 1_680_768_000;

fn basic(package: &Package) -> Option<Record<'_>> {
    let row = package.record(ACTIVITY_TABLE, "BasicInfo", ID)?;
    let kind = package.enum_name("enum__Torappu_ActivityType", row.i64("Type")?)?;
    (kind == KIND).then_some(row)
}

fn in_window(row: Record<'_>, end_field: &str, now: i64) -> bool {
    row.i64("StartTime")
        .zip(row.i64(end_field))
        .is_some_and(|(start, end)| (start..=end).contains(&now))
}

fn records<'a>(row: Record<'a>, field: &str) -> impl Iterator<Item = Record<'a>> {
    row.list(field)
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
}

fn content(package: &Package) -> Option<Record<'_>> {
    let activity = package
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?
        .table("Activity")?;
    records(activity, "MainlineBuffData")
        .find(|row| row.str("Key") == Some(ID))?
        .table("Value")
}

fn period(detail: Record<'_>, now: i64) -> Option<Record<'_>> {
    records(detail, "PeriodDataList").find(|&row| in_window(row, "EndTime", now))
}

fn ep12(period: Record<'_>) -> bool {
    period.str("NewChapterZoneId") == Some("main_12")
}

fn featured_operators(period: Record<'_>) -> &'static [&'static str] {
    if ep12(period) {
        EP12_OPERATORS
    } else {
        PREVIEW_OPERATORS
    }
}

fn sync_entry(state: &mut PlayerState, detail: Record<'_>, now: i64) -> Result<(), RuleError> {
    let operators = period(detail, now).map_or(&[][..], featured_operators);
    state.set_value(FAVOR_LIST, json!(operators))?;
    if !state.contains(GROUP) {
        state.set_i64(GROUP, 0)?;
    }
    Ok(())
}

pub fn needs_refresh(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    basic(package).is_some_and(|row| {
        in_window(row, "RewardEndTime", now)
            || (row.i64("RewardEndTime").is_some_and(|end| now > end) && state.contains(ENTRY))
    })
}

fn detail_required(package: &Package) -> Result<Record<'_>, RuleError> {
    content(package).ok_or_else(|| RuleError::internal("第十二章战备支援缺少活动内容"))
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(basic) = basic(package) else {
        return Ok(());
    };
    if !in_window(basic, "RewardEndTime", now) {
        if basic.i64("RewardEndTime").is_some_and(|end| now > end) {
            state.remove_value_with_delta(ENTRY)?;
        }
        return Ok(());
    }
    let detail = detail_required(package)?;
    let (_, missions) = activity_missions(package, ID)
        .ok_or_else(|| RuleError::internal("第十二章战备支援缺少任务组"))?;
    sync_entry(state, detail, now)?;
    for mission in &missions {
        refresh_mission(state, package, mission)?;
    }
    Ok(())
}

pub(crate) fn on_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &StandardBattleStage,
) -> Result<bool, RuleError> {
    if !stage.zone_id.starts_with("main_") && !stage.zone_id.starts_with("weekly_") {
        return Ok(false);
    }
    let before = state.version();
    refresh(state, package, now)?;
    Ok(state.version() != before)
}

fn refresh_mission(
    state: &mut PlayerState,
    package: &Package,
    mission: &MissionDef,
) -> Result<bool, RuleError> {
    if state_of(state, &mission.ty, &mission.id) == MISSION_STATE_CLAIMED {
        return Ok(false);
    }
    let value = match (mission.template.as_str(), param_at(mission, 0)) {
        ("CompleteAnyStage", "0") => evaluate_value(state, package, mission),
        ("CompleteMainStage", "1") => {
            let stage = param_at(mission, 1);
            let passed = stage_state(state, stage) >= 2
                || stage
                    .strip_prefix("easy_")
                    .is_some_and(|suffix| stage_state(state, &format!("main_{suffix}")) >= 2)
                || stage
                    .strip_prefix("easy_")
                    .or_else(|| stage.strip_prefix("main_"))
                    .is_some_and(|suffix| stage_state(state, &format!("tough_{suffix}")) >= 2);
            i64::from(passed)
        }
        _ => {
            return Err(RuleError::internal(format!(
                "战备支援任务模板无效：{}",
                mission.id
            )));
        }
    };
    write_node(state, mission, MISSION_STATE_ACTIVE, 1, value)
}

pub(super) fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if matches!(claim, ActivityClaim::Group(_))
        || !basic(package).is_some_and(|row| in_window(row, "RewardEndTime", now))
    {
        return Ok(out);
    }
    let (group, missions) = activity_missions(package, ID)
        .ok_or_else(|| RuleError::internal("第十二章战备支援缺少任务组"))?;
    let mut one = [String::new()];
    for id in activity_claim_ids(ID, claim, &group, &mut one) {
        if let Some(mission) = missions.iter().find(|mission| mission.id == *id) {
            claim_one(state, package, now, mission, &group, &mut out)?;
        }
    }
    Ok(out)
}

pub(super) fn claim_one(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    mission: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    if !basic(package).is_some_and(|row| in_window(row, "RewardEndTime", now))
        || !activity_reward_window_open(state, package, now, mission, group)
    {
        return Ok(());
    }
    let detail = detail_required(package)?;
    sync_entry(state, detail, now)?;
    out.changed |= refresh_mission(state, package, mission)?;
    if state_of(state, &mission.ty, &mission.id) != MISSION_STATE_ACTIVE
        || !progress_full(state, mission)
        || !conditions_met(state, package, mission)
    {
        return Ok(());
    }

    let expiries = Value::Object(
        records(detail, "ApSupplyOutOfDateDict")
            .filter_map(|row| Some((row.str("Key")?.to_owned(), Value::from(row.i64("Value")?))))
            .collect(),
    );
    let items = crate::grant::grant_activity_rewards(
        state,
        package,
        now,
        ID,
        &mission.rewards,
        Some(&expiries),
    )?;
    out.reward_items
        .extend(items.iter().map(GrantedItem::to_json));
    merge_items(&mut out.items, items);
    write_node(state, mission, MISSION_STATE_CLAIMED, 1, 1)?;
    complete_rewardless_activity_group(state, ID, group)?;
    out.changed = true;
    Ok(())
}

pub fn is_mission_id(id: &str) -> bool {
    id.strip_prefix(ID)
        .is_some_and(|suffix| suffix.starts_with('_'))
}

pub(crate) struct FavorBonus {
    all: i64,
    featured: &'static [&'static str],
    featured_rate: i64,
    ep12_debut: bool,
}

impl FavorBonus {
    pub(crate) fn percent(&self, char_id: &str) -> i64 {
        let featured = self.featured.contains(&char_id);
        self.all
            + if featured { self.featured_rate } else { 0 }
            + if self.ep12_debut && (featured || char_id == EP12_REWARD_OPERATOR) {
                50
            } else {
                0
            }
    }
}

fn percent(text: &str) -> Option<i64> {
    let (before, _) = text.split_once('%')?;
    before
        .rsplit(|ch: char| !ch.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

pub(crate) fn battle_bonus(
    state: &mut PlayerState,
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
) -> Option<FavorBonus> {
    if stage.ap_cost <= 0
        || !(stage.zone_id.starts_with("main_") || stage.zone_id.starts_with("weekly_"))
        || !in_window(basic(package)?, "EndTime", started_at)
    {
        return None;
    }
    let period = period(content(package)?, started_at)?;
    let all = records(period, "StepDataList")
        .filter(|step| !step.bool("IsBlock").unwrap_or(false))
        .filter_map(|step| {
            (stage_state(state, step.str("BindStageId")?) >= 2).then_some(())?;
            percent(step.str("FavorUpDesc")?)
        })
        .sum();
    Some(FavorBonus {
        all,
        featured: featured_operators(period),
        featured_rate: period.str("FavorUpCharDesc").and_then(percent).unwrap_or(0),
        ep12_debut: ep12(period) && started_at >= EP12_DEBUT_START,
    })
}
