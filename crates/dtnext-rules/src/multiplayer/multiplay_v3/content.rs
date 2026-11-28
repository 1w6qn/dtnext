use std::collections::BTreeMap;

use dtnext_data::schema::SchemaField;
use dtnext_data::{Kind, Package, Record};
use serde_json::{json, Map, Value};

use crate::grant::RewardBundle;
use crate::RuleError;

pub(super) const ACTIVITY_TYPE: &str = "MULTIPLAY_V3";
const TABLE: &str = "activity_table";
const ROOT: &str = "clz_Torappu_ActivityTable";

pub(super) struct Season {
    pub id: String,
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
    pub medal_group: Option<String>,
    pub data: Value,
    stage_release: BTreeMap<String, i64>,
}

impl Season {
    pub(super) fn mode_open(&self, mode_id: &str, now: i64) -> bool {
        let Some(mode) = self.data["MapTypeDataDict"][mode_id]["Mode"].as_str() else {
            return false;
        };
        (self.start..=self.end).contains(&now)
            && self.data["MapModeDataDict"][mode]["UnlockTs"]
                .as_i64()
                .is_some_and(|start| start <= now)
    }

    pub(super) fn stage_open(&self, stage_id: &str, now: i64) -> bool {
        self.data["MapDataDict"][stage_id]["ModeId"]
            .as_str()
            .is_some_and(|mode_id| self.mode_open(mode_id, now))
            && self
                .stage_release
                .get(stage_id)
                .is_none_or(|&start| start <= now)
    }
}

fn detail_rows(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
    package
        .root_record(TABLE, ROOT)
        .and_then(|root| root.table("Activity"))
        .into_iter()
        .flat_map(|row| dict_rows(row, "TypeActMultiV3Data"))
}

fn dict_rows<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    record.list(field).into_iter().flat_map(|list| {
        (0..list.len()).filter_map(move |index| {
            let item = list.table(index)?;
            Some((item.str("Key")?, item.table("Value")?))
        })
    })
}

fn schedule<'a>(package: &'a Package, id: &str) -> Option<(i64, i64, i64, Option<&'a str>)> {
    let basic = package.record(TABLE, "BasicInfo", id)?;
    let activity_type = package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?)?;
    if activity_type != ACTIVITY_TYPE {
        return None;
    }
    let start = basic.i64("StartTime")?;
    let end = basic.i64("EndTime")?;
    let reward_end = basic.i64("RewardEndTime").unwrap_or(end);
    (start < end && end <= reward_end).then_some((
        start,
        end,
        reward_end,
        basic.str("MedalGroupId").filter(|id| !id.is_empty()),
    ))
}

pub(super) fn rewarding_seasons(package: &Package, now: i64) -> impl Iterator<Item = &str> {
    detail_rows(package).filter_map(move |(id, _)| {
        let (start, _, reward_end, _) = schedule(package, id)?;
        (start..=reward_end).contains(&now).then_some(id)
    })
}

pub(super) fn load(package: &Package, id: &str) -> Result<Season, RuleError> {
    let (start, end, reward_end, medal_group) =
        schedule(package, id).ok_or_else(|| RuleError::bad_request("共竞赛季不存在"))?;
    let row = detail_rows(package)
        .find_map(|(key, row)| (key == id).then_some(row))
        .ok_or_else(|| RuleError::internal(format!("缺少共竞赛季内容 {id}")))?;
    let mut data = record_value(package, row, 0);
    for key in [
        "ConstData",
        "MapDataDict",
        "MapModeDataDict",
        "MapTypeDataDict",
        "TitleDataDict",
    ] {
        if data[key].as_object().is_none_or(Map::is_empty) {
            return Err(RuleError::internal(format!("共竞赛季 {id} 缺少 {key}")));
        }
    }
    // 一期沿用二期的常量引用，实际关卡和代币仍取各赛季的关卡与奖励记录。
    if let Some((_, stage)) = dict_rows(row, "MapDataDict")
        .find(|(_, stage)| stage.str("ModeId") == Some("mode_normal_training"))
    {
        if let Some(stage_id) = stage.str("StageId") {
            let existing = data["ConstData"]["TeamUnlockStageId"]
                .as_str()
                .unwrap_or("");
            if data["MapDataDict"].get(existing).is_none() {
                data["ConstData"]["TeamUnlockStageId"] = json!(stage_id);
            }
        }
    }
    let token = data["DiffStarRewardDict"]
        .as_object()
        .into_iter()
        .flat_map(Map::values)
        .flat_map(|row| row["StarRewardDatas"].as_array().into_iter().flatten())
        .flat_map(|row| row["Rewards"].as_array().into_iter().flatten())
        .find(|reward| reward["type"] == "ACTIVITY_ITEM")
        .and_then(|reward| reward["id"].as_str())
        .map(ToOwned::to_owned);
    if let Some(token) = token {
        let constants = &mut data["ConstData"];
        constants["MilestoneId"] = json!(token);
        if let Some(reward) = constants["DailyMissionRewardItem"].as_object_mut() {
            reward.insert("id".to_owned(), json!(token));
        }
    }
    let mut stage_release = BTreeMap::new();
    let track_id = format!("{id}_stage_unlock_track");
    if let Some(track) = package.record(TABLE, "ActivityCrossDayTrackTypeDataDict", &track_id) {
        if let Some(start) = track.i64("StartTs") {
            stage_release.extend(
                dict_rows(track, "DataDict")
                    .map(|(stage_id, _)| (stage_id.to_owned(), start.saturating_add(1))),
            );
        }
    }
    Ok(Season {
        id: id.to_owned(),
        start,
        end,
        reward_end,
        medal_group: medal_group.map(ToOwned::to_owned),
        data,
        stage_release,
    })
}

fn record_value(package: &Package, record: Record<'_>, depth: usize) -> Value {
    if depth > 32 {
        return Value::Null;
    }
    if record.class_name() == "clz_Torappu_ItemBundle" {
        let reward = RewardBundle::from_record(package, record);
        return json!({"id": reward.id, "count": reward.count, "type": reward.item_type});
    }
    let Some(class) = package.class(record.class_name()) else {
        return Value::Null;
    };
    Value::Object(
        class
            .fields
            .iter()
            .map(|field| {
                (
                    field.name.clone(),
                    field_value(package, record, field, depth + 1),
                )
            })
            .collect(),
    )
}

fn field_value(package: &Package, record: Record<'_>, field: &SchemaField, depth: usize) -> Value {
    let name = field.name.as_str();
    match field.kind {
        Kind::Str => json!(record.str(name)),
        Kind::Bool => json!(record.bool(name).unwrap_or(false)),
        Kind::Int(_) => {
            let value = record.i64(name).unwrap_or(0);
            enum_name(package, record, name, value).map_or_else(|| json!(value), Value::from)
        }
        Kind::F32 => json!(record.f32(name).unwrap_or(0.0)),
        Kind::Table => record
            .table(name)
            .map_or(Value::Null, |row| record_value(package, row, depth)),
        Kind::VecTable
            if field
                .class
                .as_deref()
                .is_some_and(|name| name.starts_with("dict__")) =>
        {
            let mut entries = Map::new();
            if let Some(list) = record.list(name) {
                for index in 0..list.len() {
                    let Some(row) = list.table(index) else {
                        continue;
                    };
                    let Some(key) = row.str("Key") else { continue };
                    let Some(class) = package.class(row.class_name()) else {
                        continue;
                    };
                    let Some(value) = class.field("Value") else {
                        continue;
                    };
                    if depth <= 32 {
                        entries.insert(key.to_owned(), field_value(package, row, value, depth + 1));
                    }
                }
            }
            Value::Object(entries)
        }
        Kind::VecTable | Kind::VecStr | Kind::VecBool | Kind::VecInt(_) | Kind::VecF32 | Kind::VecF64 => {
            Value::Array(
                record
                    .list(name)
                    .into_iter()
                    .flat_map(|list| {
                        (0..list.len()).filter_map(move |index| match field.kind {
                            Kind::VecTable => list
                                .table(index)
                                .map(|row| record_value(package, row, depth)),
                            Kind::VecStr => list.str(index).map(Value::from),
                            Kind::VecBool => list.bool(index).map(Value::from),
                            Kind::VecInt(_) => list.i64(index).map(Value::from),
                            Kind::VecF32 => list.f32(index).map(Value::from),
                            Kind::VecF64 => list.f64(index).map(Value::from),
                            _ => None,
                        })
                    })
                    .collect(),
            )
        }
        Kind::F64 | Kind::Unknown => Value::Null,
    }
}

fn enum_name<'a>(
    package: &'a Package,
    record: Record<'_>,
    name: &str,
    value: i64,
) -> Option<&'a str> {
    let enum_name = match (record.class_name(), name) {
        ("clz_Torappu_ActMultiV3MapTypeData", "Mode")
        | (
            "clz_Torappu_ActMultiV3MapModeData" | "clz_Torappu_ActMultiV3SquadInfoData",
            "ModeType",
        ) => "enum__Torappu_ActMultiV3MapModeType",
        ("clz_Torappu_ActMultiV3MapTypeData", "Difficulty")
        | (
            "clz_Torappu_ActMultiV3MapDiffData" | "clz_Torappu_ActMultiV3DiffStarRewardData",
            "DiffType",
        )
        | (
            "clz_Torappu_ActMultiV3MatchPosUnlockCond" | "clz_Torappu_ActMultiV3InverseUnlockCond",
            "Diff",
        ) => "enum__Torappu_ActMultiV3MapDiffType",
        ("clz_Torappu_ActMultiV3SelectStepData", "StepType") => {
            "enum__Torappu_ActMultiV3PrepareStepType"
        }
        ("clz_Torappu_ActMultiV3MatchPosData", "MatchPos") => {
            "enum__Torappu_ActMultiV3MatchPosType"
        }
        ("clz_Torappu_ActMultiV3IdentityData", "Type") => "enum__Torappu_ActMultiV3IdentityType",
        (
            "clz_Torappu_ActMultiV3SailBoatBlockInfoData"
            | "clz_Torappu_ActMultiV3SailBoatBlockPoolData",
            "StartDirType" | "EndDirType",
        ) => "enum__Torappu_ActMultiV3BlockDirType",
        ("clz_Torappu_ActMultiV3SailBoatBlockInfoData", "BlockType") => {
            "enum__Torappu_ActMultiV3BlockType"
        }
        _ => return None,
    };
    package.enum_name(enum_name, value)
}
