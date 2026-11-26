use std::collections::BTreeMap;

use dtnext_data::{Package, Record};

use super::{ORIGINAL, RERUN, TYPE};
use crate::{grant::RewardBundle, RuleError};

const TABLE: &str = "activity_table";
const CLASS: &str = "clz_Torappu_ActivityTable";
const DETAIL: &str = "TypeAct13SideData";

pub(super) struct Activity {
    pub id: String,
    pub start: i64,
    pub end: i64,
    pub unlock_stage: String,
    pub agenda_recover: i64,
    pub agenda_max: i64,
    pub agenda_hint: i64,
    pub pool_max: usize,
    pub board_max: usize,
    pub hidden_start: i64,
    pub hidden_prerequisites: Vec<(String, i64)>,
    pub orgs: BTreeMap<String, Org>,
    pub daily: BTreeMap<String, Daily>,
    pub search_items: Vec<RewardBundle>,
    pub principal_descriptions: BTreeMap<String, usize>,
    pub material_groups: BTreeMap<String, Vec<RewardBundle>>,
    pub long_missions: BTreeMap<String, LongMission>,
    pub long_groups: BTreeMap<String, Vec<String>>,
}

pub(super) struct Org {
    pub open_time: i64,
    pub prestige_id: String,
    pub ranks: Vec<Rank>,
    pub principals: Vec<String>,
    pub agenda_prestige: BTreeMap<i64, RewardBundle>,
}

pub(super) struct Rank {
    pub rank: i64,
    pub threshold: i64,
    pub reward: Option<RewardBundle>,
}

pub(super) struct Daily {
    pub stage_id: String,
    pub params: Vec<String>,
    pub agenda: i64,
    pub org_pool: Vec<String>,
    pub reward_pool: Vec<String>,
    pub rewards: Vec<RewardBundle>,
}

pub(super) struct LongMission {
    pub org_id: String,
    pub requirement: LongRequirement,
    pub rewards: Vec<RewardBundle>,
}

pub(super) enum LongRequirement {
    Stage {
        stage_id: String,
        stars: i64,
        target: i64,
    },
    Stages {
        stages: Vec<String>,
        target: i64,
    },
    Daily {
        target: i64,
    },
}

pub(super) fn open_window(package: &Package, id: &str) -> Option<(i64, i64, i64)> {
    if ![RERUN, ORIGINAL].contains(&id) {
        return None;
    }
    let row = package.record(TABLE, "BasicInfo", id)?;
    let ty = package.enum_name("enum__Torappu_ActivityType", row.i64("Type")?)?;
    let start = row.i64("StartTime")?;
    let end = row.i64("EndTime")?;
    let reward_end = row.i64("RewardEndTime")?;
    (ty == TYPE && row.str("Id") == Some(id) && start > 0 && start <= end && end <= reward_end)
        .then_some((start, end, reward_end))
}

pub(super) fn load(package: &Package, id: &str) -> Result<Activity, RuleError> {
    let (start, end, _) =
        open_window(package, id).ok_or_else(|| RuleError::bad_request("未知的长夜临光活动"))?;
    let root = package
        .root_record(TABLE, CLASS)
        .ok_or_else(|| missing(TABLE))?;
    let activity = table(root, "Activity")?;
    let detail = records(activity, DETAIL)?
        .into_iter()
        .find_map(|(key, row)| (key == id).then_some(row))
        .ok_or_else(|| missing(DETAIL))?;
    let constants = table(detail, "ConstData")?;
    let hidden = records(detail, "HiddenAreaData")?
        .into_iter()
        .find_map(|(key, row)| (key == "act13side_hidden01").then_some(row))
        .ok_or_else(|| missing("HiddenAreaData"))?;
    let hidden_prerequisites = rows(hidden, "PreposedStage")?
        .into_iter()
        .map(|row| {
            Ok((
                string(row, "StageId")?,
                row.i64("UnlockRank").unwrap_or_default(),
            ))
        })
        .collect::<Result<_, RuleError>>()?;

    let mut orgs = BTreeMap::new();
    let mut long_groups = BTreeMap::new();
    let mut section_orgs = BTreeMap::new();
    for (org_id, row) in records(detail, "OrgDataMap")? {
        orgs.insert(org_id.to_owned(), org(package, row, start)?);
        for section in rows(row, "OrgSectionList")? {
            let group = table(section, "GroupData")?;
            if group.str("OrgId") != Some(org_id) {
                return Err(missing("OrgSectionList.GroupData.OrgId"));
            }
            let group_id = string(group, "GroupId")?;
            section_orgs.insert(group_id.clone(), org_id);
            long_groups.insert(group_id, strings(group, "MissionList")?);
        }
    }
    let principal_descriptions = records(detail, "PrincipalDataMap")?
        .into_iter()
        .map(|(key, row)| Ok((key.to_owned(), strings(row, "PrincipalDescList")?.len())))
        .collect::<Result<_, RuleError>>()?;
    let daily = rows(detail, "DailyMissionDataList")?
        .into_iter()
        .map(|row| Ok((string(row, "Id")?, daily(package, row)?)))
        .collect::<Result<_, RuleError>>()?;
    let material_groups = records(detail, "DailyRewardGroupDataMap")?
        .into_iter()
        .map(|(key, row)| (key.to_owned(), rewards(package, row, "Rewards")))
        .collect();
    let long_missions = long_missions(package, detail, id, &long_groups, &section_orgs)?;

    Ok(Activity {
        id: id.to_owned(),
        start,
        end,
        unlock_stage: string(constants, "UnlockPrestigeCond")?,
        agenda_recover: positive(constants, "AgendaRecover")?,
        agenda_max: positive(constants, "AgendaMax")?,
        agenda_hint: positive(constants, "AgendaHint")?,
        pool_max: positive(constants, "MissionPoolMax")? as usize,
        board_max: positive(constants, "MissionBoardMax")? as usize,
        hidden_start: positive(hidden, "PreposedTime")?,
        hidden_prerequisites,
        orgs,
        daily,
        search_items: rewards(package, constants, "ItemRandomList"),
        principal_descriptions,
        material_groups,
        long_missions,
        long_groups,
    })
}

fn org(package: &Package, row: Record<'_>, start: i64) -> Result<Org, RuleError> {
    let ranks = rows(row, "PrestigeList")?
        .into_iter()
        .map(|entry| Rank {
            rank: entry.i64("Rank").unwrap_or_default(),
            threshold: entry.i64("Threshold").unwrap_or_default(),
            reward: entry
                .table("Reward")
                .map(|reward| RewardBundle::from_record(package, reward)),
        })
        .collect();
    let agenda_prestige = rows(row, "AgendaCount2PrestigeItemMap")?
        .into_iter()
        .map(|entry| {
            let count = positive(entry, "Key")?;
            let reward = RewardBundle::from_record(package, table(entry, "Value")?);
            Ok((count, reward))
        })
        .collect::<Result<_, RuleError>>()?;
    // 两个初始阵营的 OpenTime 为无符号最大值，内容包读取后为 -1。
    let open_time = row.i64("OpenTime").filter(|&ts| ts > 0).unwrap_or(start);
    Ok(Org {
        open_time,
        prestige_id: string(table(row, "PrestigeItem")?, "Id")?,
        ranks,
        principals: strings(row, "PrincipalIdList")?,
        agenda_prestige,
    })
}

fn daily(package: &Package, row: Record<'_>) -> Result<Daily, RuleError> {
    Ok(Daily {
        stage_id: string(row, "JumpStageId")?,
        params: strings(row, "Param")?,
        agenda: positive(row, "AgendaCount")?,
        org_pool: strings(row, "OrgPool")?,
        reward_pool: strings(row, "RewardPool")?,
        rewards: rewards(package, row, "Rewards"),
    })
}

fn long_missions(
    package: &Package,
    detail: Record<'_>,
    id: &str,
    sections: &BTreeMap<String, Vec<String>>,
    section_orgs: &BTreeMap<String, &str>,
) -> Result<BTreeMap<String, LongMission>, RuleError> {
    let group = package
        .record(TABLE, "MissionGroup", id)
        .ok_or_else(|| missing("MissionGroup"))?;
    let mission_ids = strings(group, "MissionIds")?;
    let mut missions = BTreeMap::new();
    for (mission_id, meta) in records(detail, "LongTermMissionDataMap")? {
        let group_id = string(meta, "GroupId")?;
        let section = sections.get(&group_id).ok_or_else(|| missing("GroupId"))?;
        if !mission_ids.iter().any(|id| id == mission_id)
            || !section.iter().any(|id| id == mission_id)
        {
            return Err(missing("MissionIds"));
        }
        let row = package
            .record(TABLE, "MissionData", mission_id)
            .filter(|row| row.str("MissionGroup") == Some(id))
            .ok_or_else(|| missing("MissionData"))?;
        missions.insert(
            mission_id.to_owned(),
            LongMission {
                org_id: section_orgs[&group_id].to_owned(),
                requirement: long_requirement(row)?,
                rewards: rewards(package, row, "Rewards"),
            },
        );
    }
    if mission_ids
        .iter()
        .chain(sections.values().flatten())
        .any(|id| !missions.contains_key(id))
    {
        return Err(missing("MissionList"));
    }
    Ok(missions)
}

fn long_requirement(row: Record<'_>) -> Result<LongRequirement, RuleError> {
    let template = string(row, "Template")?;
    let params = strings(row, "Param")?;
    let number = |param: &String| {
        param
            .parse::<i64>()
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(|| missing("Param"))
    };
    match (template.as_str(), params.as_slice()) {
        ("CompleteAnyStage", [_, stage, stars]) => Ok(LongRequirement::Stage {
            stage_id: stage.clone(),
            stars: number(stars)?,
            target: 1,
        }),
        ("CompleteStageAct", [branch, stage, target, stars]) if branch == "1" => {
            Ok(LongRequirement::Stage {
                stage_id: stage.clone(),
                stars: number(stars)?,
                target: number(target)?,
            })
        }
        ("CompleteStageAct", [branch, stages, target]) if branch == "0" => {
            Ok(LongRequirement::Stages {
                stages: stages.split('^').map(str::to_owned).collect(),
                target: number(target)?,
            })
        }
        ("Act13sideCompleteDailyMission", [_, target]) => Ok(LongRequirement::Daily {
            target: number(target)?,
        }),
        _ => Err(missing("MissionData.Template")),
    }
}

fn table<'a>(row: Record<'a>, field: &str) -> Result<Record<'a>, RuleError> {
    row.table(field).ok_or_else(|| missing(field))
}

fn rows<'a>(row: Record<'a>, field: &str) -> Result<Vec<Record<'a>>, RuleError> {
    let list = row.list(field).ok_or_else(|| missing(field))?;
    (0..list.len())
        .map(|index| list.table(index).ok_or_else(|| missing(field)))
        .collect()
}

fn records<'a>(row: Record<'a>, field: &str) -> Result<Vec<(&'a str, Record<'a>)>, RuleError> {
    rows(row, field)?
        .into_iter()
        .map(|entry| {
            let key = entry
                .str("Key")
                .filter(|key| !key.is_empty())
                .ok_or_else(|| missing(field))?;
            Ok((key, table(entry, "Value")?))
        })
        .collect()
}

fn strings(row: Record<'_>, field: &str) -> Result<Vec<String>, RuleError> {
    let Some(list) = row.list(field) else {
        return Ok(Vec::new());
    };
    (0..list.len())
        .map(|index| {
            list.str(index)
                .map(str::to_owned)
                .ok_or_else(|| missing(field))
        })
        .collect()
}

fn rewards(package: &Package, row: Record<'_>, field: &str) -> Vec<RewardBundle> {
    row.list(field)
        .map(|list| RewardBundle::from_list(package, list))
        .unwrap_or_default()
}

fn positive(row: Record<'_>, field: &str) -> Result<i64, RuleError> {
    row.i64(field)
        .filter(|&value| value > 0)
        .ok_or_else(|| missing(field))
}

fn string(row: Record<'_>, field: &str) -> Result<String, RuleError> {
    row.str(field)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| missing(field))
}

fn missing(field: &str) -> RuleError {
    RuleError::internal(format!("长夜临光内容字段无效：{field}"))
}
