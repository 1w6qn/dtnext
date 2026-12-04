use std::collections::BTreeMap;

use dtnext_data::{List, Package, Record};

use crate::retro::{RETRO_ROOT_CLASS, RETRO_TABLE};
use crate::RuleError;

const ACTIVITY_TABLE: &str = "activity_table";
const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";
const DETAIL_FIELD: &str = "TypeAct17sideData";
const ACTIVITY_TYPE_ID: i64 = 13;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Activity {
        start: i64,
        end: i64,
        reward_end: i64,
    },
    Retro {
        start: i64,
    },
}

type Records<'a> = BTreeMap<&'a str, Record<'a>>;

pub(super) fn treasure_rows<'a>(package: &'a Package, period: &str) -> Option<Records<'a>> {
    let (_, detail, _) = details(package).find(|(id, _, _)| *id == period)?;
    map(detail, "TreasureNodeDataMap", "NodeId")
}

pub(super) struct Group<'a> {
    pub id: &'a str,
    pub source: Source,
    pub places: Records<'a>,
    pub nodes: Records<'a>,
    pub landmarks: Records<'a>,
    pub stories: Records<'a>,
    pub battles: Records<'a>,
    pub treasures: Records<'a>,
    pub event_nodes: Records<'a>,
    pub tech_nodes: Records<'a>,
    pub choices: Records<'a>,
    pub events: Records<'a>,
    pub tech_trees: Records<'a>,
    pub branches: Records<'a>,
    pub zones: Records<'a>,
    pub archives: Records<'a>,
    pub mainline: Records<'a>,
    pub tech_tree_unlock_event: &'a str,
    stage_nodes: BTreeMap<&'a str, &'a str>,
    missions: Records<'a>,
}

impl<'a> Group<'a> {
    pub fn load(package: &'a Package, id: &str) -> Result<Option<Self>, RuleError> {
        let invalid = || RuleError::internal(format!("愚人号内容配置无效：{id}"));
        let Some((id, detail, retro)) = details(package).find(|(key, _, _)| *key == id) else {
            return Ok(None);
        };
        let (source, mission_group_id) = if retro {
            let row = package
                .record(RETRO_TABLE, "RetroActList", id)
                .filter(|row| row.i64("CustomActType") == Some(ACTIVITY_TYPE_ID))
                .ok_or_else(invalid)?;
            let start = row
                .i64("StartTime")
                .filter(|&start| start > 0)
                .ok_or_else(invalid)?;
            (
                Source::Retro { start },
                row.str("CustomActId").ok_or_else(invalid)?,
            )
        } else {
            let row = package
                .record(ACTIVITY_TABLE, "BasicInfo", id)
                .filter(|row| row.i64("Type") == Some(ACTIVITY_TYPE_ID))
                .ok_or_else(invalid)?;
            let start = row.i64("StartTime").ok_or_else(invalid)?;
            let end = row.i64("EndTime").ok_or_else(invalid)?;
            let reward_end = row.i64("RewardEndTime").ok_or_else(invalid)?;
            if start <= 0 || start > end || end > reward_end {
                return Err(invalid());
            }
            (
                Source::Activity {
                    start,
                    end,
                    reward_end,
                },
                id,
            )
        };
        read_group(id, source, detail, package, mission_group_id)
            .map(Some)
            .ok_or_else(invalid)
    }

    pub fn stage_node(&self, stage_id: &str) -> Option<&'a str> {
        self.stage_nodes.get(stage_id).copied()
    }

    pub fn mission(&self, mission_id: &str) -> Option<Record<'a>> {
        self.missions.get(mission_id).copied()
    }

    pub fn zone_open(&self, package: &Package, zone_id: &str, now: i64) -> bool {
        self.zones.contains_key(zone_id)
            && match self.source {
                Source::Activity { start, end, .. } => {
                    (start..=end).contains(&now)
                        && package
                            .record("zone_table", "ZoneValidInfo", zone_id)
                            .is_some_and(|row| window_open(row, now))
                }
                Source::Retro { start } => now >= start,
            }
    }

    pub fn is_stage_open(&self, package: &Package, stage_id: &str, now: i64) -> bool {
        let zone_id = self
            .stage_node(stage_id)
            .and_then(|node| self.nodes.get(node)?.str("PlaceId"))
            .and_then(|place| self.places.get(place)?.str("ZoneId"));
        let Some(zone_id) = zone_id else {
            return false;
        };
        if !self.zone_open(package, zone_id, now) {
            return false;
        }
        let (table, stages) = stage_container(self.source);
        let Some(stage_zone) = package
            .record(table, stages, stage_id)
            .and_then(|row| row.str("ZoneId"))
        else {
            return false;
        };
        // 原版和复刻共用 stageId。现行关卡表只保留复刻区及其日程，原版使用自身区的日期。
        if matches!(self.source, Source::Activity { .. }) && stage_zone != zone_id {
            return true;
        }
        package
            .record(table, "StageValidInfo", stage_id)
            .is_some_and(|row| window_open(row, now))
    }
}

fn details(package: &Package) -> impl Iterator<Item = (&str, Record<'_>, bool)> {
    let activity = activity_root(package).and_then(|row| row.table("Activity"));
    let retro = package
        .root_record(RETRO_TABLE, RETRO_ROOT_CLASS)
        .and_then(|row| row.table("CustomData"));
    [(activity, false), (retro, true)]
        .into_iter()
        .flat_map(|(row, retro)| {
            row.and_then(|row| row.list(DETAIL_FIELD))
                .into_iter()
                .flat_map(rows)
                .filter_map(move |row| Some((row.str("Key")?, row.table("Value")?, retro)))
        })
}

fn activity_root(package: &Package) -> Option<Record<'_>> {
    package.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
}

fn rows(list: List<'_>) -> impl Iterator<Item = Record<'_>> {
    (0..list.len()).filter_map(move |index| list.table(index))
}

fn map<'a>(detail: Record<'a>, field: &str, id_field: &str) -> Option<Records<'a>> {
    let list = detail.list(field)?;
    let mut out = BTreeMap::new();
    for index in 0..list.len() {
        let entry = list.table(index)?;
        let id = entry.str("Key")?;
        let value = entry.table("Value")?;
        if id.is_empty() || value.str(id_field) != Some(id) || out.insert(id, value).is_some() {
            return None;
        }
    }
    Some(out)
}

fn read_group<'a>(
    id: &'a str,
    source: Source,
    detail: Record<'a>,
    package: &'a Package,
    mission_group_id: &str,
) -> Option<Group<'a>> {
    let zone_rows = detail.list("ZoneDataList")?;
    let mut zones = BTreeMap::new();
    for index in 0..zone_rows.len() {
        let zone = zone_rows.table(index)?;
        let zone_id = zone.str("ZoneId")?;
        if zone_id.is_empty() || zones.insert(zone_id, zone).is_some() {
            return None;
        }
    }

    let places = map(detail, "PlaceDataMap", "PlaceId")?;
    let nodes = map(detail, "NodeInfoDataMap", "NodeId")?;
    let battles = map(detail, "BattleNodeDataMap", "NodeId")?;
    let (stage_table, stage_field) = stage_container(source);
    let mut stage_nodes = BTreeMap::new();
    for (&node_id, row) in &battles {
        let place = nodes.get(node_id)?.str("PlaceId")?;
        zones.get(places.get(place)?.str("ZoneId")?)?;
        let stage = row.str("StageId")?;
        if stage.is_empty() || stage_nodes.insert(stage, node_id).is_some() {
            return None;
        }
        if let Some(hard) = package
            .record(stage_table, stage_field, stage)
            .and_then(|row| row.str("HardStagedId"))
            .filter(|hard| !hard.is_empty())
        {
            let hard_row = package.record(stage_table, stage_field, hard)?;
            if hard_row.str("StageId") != Some(hard) || stage_nodes.insert(hard, node_id).is_some()
            {
                return None;
            }
        }
    }

    Some(Group {
        id,
        source,
        places,
        nodes,
        landmarks: map(detail, "LandmarkNodeDataMap", "NodeId")?,
        stories: map(detail, "StoryNodeDataMap", "NodeId")?,
        battles,
        treasures: map(detail, "TreasureNodeDataMap", "NodeId")?,
        event_nodes: map(detail, "EventNodeDataMap", "NodeId")?,
        tech_nodes: map(detail, "TechNodeDataMap", "NodeId")?,
        choices: map(detail, "ChoiceNodeDataMap", "NodeId")?,
        events: map(detail, "EventDataMap", "EventId")?,
        tech_trees: map(detail, "TechTreeDataMap", "TechTreeId")?,
        branches: map(detail, "TechTreeBranchDataMap", "TechTreeBranchId")?,
        zones,
        archives: map(detail, "ArchiveItemUnlockDataMap", "ItemId")?,
        mainline: map(detail, "MainlineDataMap", "MainlineId")?,
        tech_tree_unlock_event: detail.table("ConstData")?.str("TechTreeUnlockEventId")?,
        stage_nodes,
        missions: mission_rows(package, mission_group_id)?,
    })
}

fn stage_container(source: Source) -> (&'static str, &'static str) {
    match source {
        Source::Activity { .. } => ("stage_table", "Stages"),
        Source::Retro { .. } => (RETRO_TABLE, "StageList"),
    }
}

fn mission_rows<'a>(package: &'a Package, group_id: &str) -> Option<Records<'a>> {
    let group = package.record(ACTIVITY_TABLE, "MissionGroup", group_id)?;
    let ids = group.list("MissionIds")?;
    let mut missions = BTreeMap::new();
    for index in 0..ids.len() {
        let id = ids.str(index)?;
        let mission = package.record(ACTIVITY_TABLE, "MissionData", id)?;
        if mission.str("MissionGroup") != Some(group_id) || missions.insert(id, mission).is_some() {
            return None;
        }
    }
    Some(missions)
}

fn window_open(row: Record<'_>, now: i64) -> bool {
    let start = row.i64("StartTs").unwrap_or(0);
    let end = row.i64("EndTs").unwrap_or(0);
    start > 0 && now >= start && (end <= 0 || now <= end)
}
