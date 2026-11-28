use std::collections::BTreeMap;

use dtnext_data::{List, Package, Record};

use crate::RuleError;
use crate::grant::RewardBundle;

pub(super) const ACTIVITY_TYPE: &str = "TYPE_ACT55SIDE";
const ACTIVITY_TYPE_ID: i64 = 69;
pub(super) const TABLE: &str = "activity_table";
const CLASS: &str = "clz_Torappu_ActivityTable";

pub(super) struct Activity {
    pub id: String,
    pub start: i64,
    pub end: i64,
    pub entry_stage: String,
    pub papers: Vec<Paper>,
    pub influence_thresholds: Vec<(i64, i64)>,
}

pub(super) struct Paper {
    pub id: String,
    pub sort_id: i64,
    pub unlock_stage: String,
    pub unlock_ts: i64,
    pub slots: usize,
    pub card_scores: BTreeMap<String, i64>,
    pub advanced_target: i64,
    pub base_rewards: Vec<RewardBundle>,
    pub advanced_rewards: Vec<RewardBundle>,
}

pub(super) fn load(package: &Package, id: &str) -> Result<Activity, RuleError> {
    let basic = basic_info(package, id)
        .ok_or_else(|| RuleError::bad_request("未知的战时新闻委员会活动"))?;
    let detail = entries(package)
        .and_then(|list| rows(list).find_map(|(key, value)| (key == id).then_some(value)))
        .ok_or_else(|| invalid_content(id))?;
    read_activity(package, id, basic, detail).ok_or_else(|| invalid_content(id))
}

pub(super) fn active(package: &Package, now: i64) -> Result<Option<Activity>, RuleError> {
    let Some(list) = entries(package) else {
        return Ok(None);
    };
    rows(list)
        .filter_map(|(id, detail)| {
            let basic = basic_info(package, id)?;
            let (start, end) = window(basic)?;
            (start..=end)
                .contains(&now)
                .then_some((start, id, basic, detail))
        })
        .max_by_key(|(start, id, _, _)| (*start, *id))
        .map(|(_, id, basic, detail)| {
            read_activity(package, id, basic, detail).ok_or_else(|| invalid_content(id))
        })
        .transpose()
}

fn entries(package: &Package) -> Option<List<'_>> {
    package
        .root_record(TABLE, CLASS)?
        .table("Activity")?
        .list("TypeAct55SideData")
}

pub(super) fn basic_info<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let row = package.record(TABLE, "BasicInfo", id)?;
    // 2.7.91 发布包有活动内容，但 ActivityType 枚举仍缺少该成员。
    (row.i64("Type")? == ACTIVITY_TYPE_ID).then_some(row)
}

pub(super) fn window(row: Record<'_>) -> Option<(i64, i64)> {
    let start = row.i64("StartTime")?;
    let end = row.i64("EndTime")?;
    (start > 0 && start <= end).then_some((start, end))
}

fn rows(list: List<'_>) -> impl Iterator<Item = (&str, Record<'_>)> {
    (0..list.len()).filter_map(move |index| {
        let entry = list.table(index)?;
        Some((entry.str("Key")?, entry.table("Value")?))
    })
}

pub(super) fn trap_for_level(list: List<'_>, level: i64) -> Option<&str> {
    rows(list)
        .find(|(_, row)| row.i64("SortId") == Some(level))
        .map(|(id, _)| id)
}

fn strings(list: List<'_>) -> Option<Vec<&str>> {
    (0..list.len()).map(|index| list.str(index)).collect()
}

fn read_activity(
    package: &Package,
    id: &str,
    basic: Record<'_>,
    detail: Record<'_>,
) -> Option<Activity> {
    let (start, end) = window(basic)?;
    let constants = detail.table("ConstData")?;
    let base = constants.i64("HandBasicScore")?;
    let positive = constants.i64("HandPositiveScore")?;
    let negative = constants.i64("HandNegativeScore")?;
    let fixed: BTreeMap<_, _> = rows(detail.list("FixedReportDataMap")?)
        .map(|(id, row)| Some((id, row.str("FixedReportTag")?)))
        .collect::<Option<_>>()?;
    let hand: BTreeMap<_, _> = rows(detail.list("HandReportDataMap")?)
        .map(|(id, row)| {
            let positive = strings(row.list("HandReportPositiveTagList")?)?;
            let negative = strings(row.list("HandReportNegativeTagList")?)?;
            Some((id, (positive, negative)))
        })
        .collect::<Option<_>>()?;
    let mut papers = Vec::new();
    for (paper_id, row) in rows(detail.list("NewspaperDataMap")?) {
        let slots = usize::try_from(row.i64("InitEmptySlot")?).ok()?;
        let tags = strings(row.list("FixedReportIdList")?)?
            .into_iter()
            .map(|id| fixed.get(id).copied())
            .collect::<Option<Vec<_>>>()?;
        let mut card_scores = BTreeMap::new();
        for id in strings(row.list("InitCardIdList")?)? {
            let (positive_tags, negative_tags) = hand.get(id)?;
            let score = tags
                .iter()
                .filter(|tag| !tag.is_empty())
                .fold(base, |score, tag| {
                    score + i64::from(positive_tags.contains(tag)) * positive
                        - i64::from(negative_tags.contains(tag)) * negative
                });
            card_scores.insert(id.to_owned(), score);
        }
        if paper_id != row.str("StageId")? || slots == 0 || slots > card_scores.len() {
            return None;
        }
        papers.push(Paper {
            id: paper_id.to_owned(),
            sort_id: row.i64("SortId")?,
            unlock_stage: row.str("UnlockStageId")?.to_owned(),
            unlock_ts: row.i64("UnlockTs")?,
            slots,
            card_scores,
            advanced_target: row.i64("AdvancedTargetParam")?,
            base_rewards: RewardBundle::from_list(package, row.list("BaseRewardList")?),
            advanced_rewards: RewardBundle::from_list(package, row.list("AdvancedRewardList")?),
        });
    }
    papers.sort_by(|a, b| (a.sort_id, &a.id).cmp(&(b.sort_id, &b.id)));
    let influence = detail.list("BattleItemLevelDataList")?;
    let influence_thresholds = (0..influence.len())
        .map(|index| {
            let row = influence.table(index)?;
            Some((
                row.i64("Score").unwrap_or_default(),
                row.i64("Level").unwrap_or_default(),
            ))
        })
        .collect::<Option<_>>()?;
    (!papers.is_empty()).then_some(Activity {
        id: id.to_owned(),
        start,
        end,
        entry_stage: constants.str("EntryRequirement")?.to_owned(),
        papers,
        influence_thresholds,
    })
}

fn invalid_content(id: &str) -> RuleError {
    RuleError::internal(format!("战时新闻委员会内容配置无效：{id}"))
}
