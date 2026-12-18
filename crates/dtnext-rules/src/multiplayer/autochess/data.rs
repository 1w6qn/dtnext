use std::collections::BTreeMap;

use dtnext_data::schema::SchemaField;
use dtnext_data::{Kind, Package, Record};
use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
use serde_json::{Map, Value};

pub const ACTIVITY_ID: &str = "act3autochess";
pub const VERSION_ID: &str = "V3_1";
pub(super) const REGULATION_EXPANSION_ID: &str = "V3_1_1";
const LEGACY_TYPE: &str = "AUTOCHESS_SEASON";
pub(super) const MODE_TYPE_ENUM: &str = "enum__Torappu_ActAutoChessModeType";
const MODE_DIFFICULTY_ENUM: &str = "enum__Torappu_ActAutoChessModeDifficultyType";

pub(super) fn is_regulation_version(version_id: &str) -> bool {
    matches!(version_id, VERSION_ID | REGULATION_EXPANSION_ID)
}

pub fn is_legacy_activity(activity_id: &str) -> bool {
    matches!(activity_id, "act1autochess" | "act2autochess")
}

pub fn is_legacy_team_id(id: &str) -> bool {
    id.len() == 14 && id.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'n').contains(&byte))
}

#[derive(Debug)]
pub struct AutoChessData {
    pub content_hash: String,
    pub shared: Value,
    pub versions: Value,
    pub seasons: Value,
    pub hidden_boss_gate: super::hidden_boss::HiddenBossGate,
    pub(super) devices: super::device::DeviceCatalog,
    legacy_reward_ends: Option<BTreeMap<String, i64>>,
}

impl AutoChessData {
    /// Dictionary keys and field names follow the official JSON layout. Enum values
    /// remain integers because the package schema does not retain their enum types.
    pub fn load(package: &Package) -> Option<Self> {
        if let Some(bytes) = package.tables.get(TABLE)?.json.as_deref() {
            return Self::load_regulation_json(package, package.content_hash.clone(), bytes)
                .or_else(|| Self::load_legacy_json(package.content_hash.clone(), bytes));
        }
        let root = package.root_record(TABLE, "clz_Torappu_ActivityTable")?;
        let shared = record_value(package, root.table("AutoChessData")?, 0)?;
        let activity = root.table("Activity")?;
        let field = package
            .class(activity.class_name())?
            .field("DefaultAutoChessData")?;
        let seasons = field_value(package, activity, field, 0)?;
        if seasons
            .as_object()?
            .iter()
            .any(|(id, row)| is_legacy_activity(id) && row.get("modeDataDict").is_some())
        {
            return Self::from_legacy(
                package.content_hash.clone(),
                shared,
                seasons,
                Some(package),
                |id| {
                    let row = package.record(TABLE, "BasicInfo", id)?;
                    Some((
                        row.i64("StartTime")?,
                        row.i64("EndTime")?,
                        row.i64("RewardEndTime")?,
                    ))
                },
            );
        }
        Self::from_current(package, package.content_hash.clone(), shared, seasons)
    }

    pub fn load_regulation_json(package: &Package, content_hash: String, bytes: &[u8]) -> Option<Self> {
        let mut table: Value = dtnext_json::from_slice(bytes).ok()?;
        let shared = table.get_mut("autoChessData")?.take();
        let seasons = table.get_mut("activity")?.get_mut("AUTOCHESS")?.take();
        Self::from_current(package, content_hash, shared, seasons)
    }

    pub fn load_legacy_json(content_hash: String, bytes: &[u8]) -> Option<Self> {
        let mut table: Value = dtnext_json::from_slice(bytes).ok()?;
        let shared = table.get_mut("autoChessData")?.take();
        let seasons = table.get_mut("activity")?.get_mut(LEGACY_TYPE)?.take();
        let basic = table.get("basicInfo")?;
        Self::from_legacy(content_hash, shared, seasons, None, |id| {
            let row = basic.get(id)?;
            if row.get("type")?.as_str()? != LEGACY_TYPE {
                return None;
            }
            Some((
                row.get("startTime")?.as_i64()?,
                row.get("endTime")?.as_i64()?,
                row.get("rewardEndTime")?.as_i64()?,
            ))
        })
    }

    fn from_current(package: &Package, content_hash: String, shared: Value, seasons: Value) -> Option<Self> {
        let versions = shared.get("versionInfoDict")?.clone();
        let devices = super::device::DeviceCatalog::load(package, &shared);
        let data = Self {
            content_hash,
            shared,
            versions,
            seasons,
            hidden_boss_gate: super::hidden_boss::HiddenBossGate::regulation_default(),
            devices,
            legacy_reward_ends: None,
        };
        for id in [VERSION_ID, REGULATION_EXPANSION_ID] {
            if id == VERSION_ID || data.version(id).is_some() || data.season(ACTIVITY_ID, id).is_some() {
                data.validate_regulation_version(id)?;
            }
        }
        Some(data)
    }

    fn validate_regulation_version(&self, id: &str) -> Option<()> {
        let version = self.version(id)?;
        if version.get("activityId")?.as_str()? != ACTIVITY_ID {
            return None;
        }
        let season = self.season(ACTIVITY_ID, id)?;
        for name in [
            "modeDataDict",
            "chessNormalIdLookupDict",
            "diyChessDict",
            "charChessDataDict",
            "charShopChessDatas",
            "trapChessDataDict",
            "trapShopChessDatas",
            "bandDataListDict",
            "bondInfoDict",
            "garrisonDataDict",
            "effectInfoDataDict",
            "effectBuffInfoDataDict",
            "shopLevelDataDict",
            "periodicalRewards",
            "constData",
            "seasonShop",
        ] {
            season.get(name)?.as_object()?;
        }
        Some(())
    }

    fn from_legacy(
        content_hash: String,
        mut shared: Value,
        mut seasons: Value,
        package: Option<&Package>,
        window: impl Fn(&str) -> Option<(i64, i64, i64)>,
    ) -> Option<Self> {
        let constants = shared.get_mut("constData")?.as_object_mut()?;
        // The legacy local enemy generator reads the shared count.
        let special_enemy_count = constants.get("specialEnemyNum")?.as_i64()?;
        constants
            .entry("specialEnemyNumSingle")
            .or_insert(Value::from(special_enemy_count));
        let mut versions = Map::new();
        let mut reward_ends = BTreeMap::new();
        let season_rows = seasons.as_object_mut()?;
        season_rows.retain(|id, _| is_legacy_activity(id));
        for (activity_id, season) in season_rows {
            let (start, end, reward_end) = window(activity_id)?;
            if start <= 0 || start > end || end > reward_end {
                return None;
            }
            normalize_legacy_season(season, package, start)?;
            let mut activity_versions = shared
                .get("versionInfoDict")?
                .as_object()?
                .iter()
                .filter_map(|(id, row)| {
                    if row.get("activityId")?.as_str()? != activity_id {
                        return None;
                    }
                    let version_start = row
                        .get("startTime")
                        .and_then(Value::as_i64)
                        .filter(|time| *time > 0)
                        .or_else(|| row.get("appearTimeOnMainScreen").and_then(Value::as_i64))?;
                    (start <= version_start && version_start <= end).then_some((
                        version_start,
                        id,
                        row,
                    ))
                })
                .collect::<Vec<_>>();
            activity_versions.sort_unstable_by_key(|(time, id, _)| (*time, *id));
            if activity_versions.is_empty() {
                return None;
            }
            for (index, (start, id, row)) in activity_versions.iter().enumerate() {
                let next = activity_versions.get(index + 1).map(|(time, _, _)| *time);
                let mut row = row.as_object()?.clone();
                row.insert("versionId".into(), Value::from(id.as_str()));
                row.insert("startTime".into(), Value::from(*start));
                row.insert(
                    "endTime".into(),
                    Value::from(next.unwrap_or_else(|| end.saturating_add(1))),
                );
                row.insert("periodType".into(), Value::from("SEASON"));
                versions.insert((*id).clone(), Value::Object(row));
            }
            reward_ends.insert(activity_id.clone(), reward_end);
        }
        if versions.is_empty() {
            return None;
        }
        Some(Self {
            content_hash,
            shared,
            versions: Value::Object(versions),
            seasons,
            hidden_boss_gate: super::hidden_boss::HiddenBossGate::default(),
            devices: Default::default(),
            legacy_reward_ends: Some(reward_ends),
        })
    }

    pub fn is_legacy(&self) -> bool {
        self.legacy_reward_ends.is_some()
    }

    pub fn version(&self, version_id: &str) -> Option<&Value> {
        self.versions.get(version_id)
    }

    pub fn season(&self, activity_id: &str, version_id: &str) -> Option<&Value> {
        let season = self.seasons.get(activity_id)?;
        if self.is_legacy() {
            let version = self.version(version_id)?;
            (version.get("activityId")?.as_str()? == activity_id).then_some(season)
        } else {
            season.get(version_id)
        }
    }

    pub(super) fn regulation_open(&self, package: &Package, now: i64) -> bool {
        let Some((ACTIVITY_ID, version)) = self.active_version(now) else { return false };
        let period = &self.versions[version]["periodType"];
        is_regulation_version(version) && period.as_str().or_else(|| {
            package.enum_name("enum__Torappu_AutoChessPeriodType", period.as_i64()?)
        }) == Some("SEASON")
    }

    pub fn active_version(&self, now: i64) -> Option<(&str, &str)> {
        self.select_version(now, |_, version| {
            version["endTime"].as_i64().is_some_and(|end| {
                // V080 ends V3_1 one second before V3_1_1 starts; the
                // Regulation data stores the last active second, not a boundary.
                if self.is_legacy() { now < end } else { now <= end }
            })
        })
    }

    pub fn reward_version(&self, now: i64) -> Option<(&str, &str)> {
        let Some(reward_ends) = &self.legacy_reward_ends else {
            return self.active_version(now);
        };
        self.select_version(now, |activity_id, _| {
            reward_ends.get(activity_id).is_some_and(|end| now <= *end)
        })
    }

    fn select_version(
        &self,
        now: i64,
        available: impl Fn(&str, &Value) -> bool,
    ) -> Option<(&str, &str)> {
        self.versions
            .as_object()?
            .iter()
            .filter_map(|(id, row)| {
                let activity = row.get("activityId")?.as_str()?;
                let start = row.get("startTime")?.as_i64()?;
                let sort_id = row.get("sortId").and_then(Value::as_i64).unwrap_or(0);
                (start <= now && available(activity, row) && self.season(activity, id).is_some())
                    .then_some((start, sort_id, activity, id.as_str()))
            })
            .max_by_key(|&(start, sort_id, _, id)| (start, sort_id, id))
            .map(|(_, _, activity, id)| (activity, id))
    }

    pub fn latest_version(&self) -> Option<&str> {
        self.versions
            .as_object()?
            .iter()
            .filter(|(id, version)| {
                version
                    .get("activityId")
                    .and_then(Value::as_str)
                    .and_then(|activity| self.season(activity, id))
                    .is_some()
            })
            .max_by_key(|(id, version)| {
                (
                    version
                        .get("startTime")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                    version.get("sortId").and_then(Value::as_i64).unwrap_or(0),
                    id.as_str(),
                )
            })
            .map(|(id, _)| id.as_str())
    }

    pub fn current_season(&self) -> Option<&Value> {
        let version_id = self.latest_version()?;
        let activity_id = self.version(version_id)?.get("activityId")?.as_str()?;
        self.season(activity_id, version_id)
    }
}

fn normalize_legacy_season(
    season: &mut Value,
    package: Option<&Package>,
    start: i64,
) -> Option<()> {
    let modes = season.get_mut("modeDataDict")?.as_object_mut()?;
    if modes.is_empty() {
        return None;
    }
    let mut mode_fields = Vec::with_capacity(modes.len());
    for (id, mode) in modes {
        let mode = mode.as_object_mut()?;
        if mode.get("startTime").and_then(Value::as_i64).unwrap_or(0) <= 0 {
            mode.insert("startTime".into(), Value::from(start));
        }
        let mode_type =
            legacy_enum_name(mode.get("modeType")?, package, MODE_TYPE_ENUM)?.to_owned();
        let difficulty =
            legacy_enum_name(mode.get("modeDifficulty")?, package, MODE_DIFFICULTY_ENUM)?
                .to_owned();
        let boss_hp_field = match difficulty.as_str() {
            "FUNNY" => Some("bloodPoint"),
            "NORMAL" => Some("bloodPointNormal"),
            "HARD" => Some("bloodPointHard"),
            "ABYSS" => Some("bloodPointAbyss"),
            _ => None,
        };
        if package.is_some() {
            mode.insert("modeType".into(), Value::from(mode_type.as_str()));
            mode.insert("modeDifficulty".into(), Value::from(difficulty));
        }
        mode_fields.push((id.clone(), mode_type, boss_hp_field));
    }
    if let Some(package) = package {
        for (field, enum_id) in [
            ("modeFactorInfo", MODE_TYPE_ENUM),
            ("difficultyFactorInfo", MODE_DIFFICULTY_ENUM),
        ] {
            let rows = season.get_mut(field)?.as_object_mut()?;
            for (key, value) in std::mem::take(rows) {
                let name = match key.parse::<i64>() {
                    Ok(value) => package.enum_name(enum_id, value)?.to_owned(),
                    Err(_) => key,
                };
                rows.insert(name, value);
            }
        }
    }
    for boss in season
        .get_mut("bossInfoDict")?
        .as_object_mut()?
        .values_mut()
    {
        let boss = boss.as_object_mut()?;
        if !boss.contains_key("bloodDataDict") {
            let hp_by_mode = mode_fields
                .iter()
                .filter_map(|(id, _, field)| {
                    let hp = boss.get((*field)?)?.as_i64()?;
                    (hp > 0).then(|| (id.clone(), Value::from(hp)))
                })
                .collect::<Map<_, _>>();
            boss.insert("bloodDataDict".into(), Value::Object(hp_by_mode));
        }
    }
    for band in season
        .get_mut("bandDataListDict")?
        .as_object_mut()?
        .values_mut()
    {
        let band = band.as_object_mut()?;
        if !band.contains_key("inactiveModeIdList") {
            let allowed = band.get("modeTypeList")?.as_array()?;
            let inactive = mode_fields
                .iter()
                .filter(|(_, mode_type, _)| {
                    !allowed
                        .iter()
                        .any(|value| value.as_str() == Some(mode_type))
                })
                .map(|(id, _, _)| Value::from(id.as_str()))
                .collect();
            band.insert("inactiveModeIdList".into(), Value::Array(inactive));
        }
    }
    // Legacy clients enforce the two-item limit in the local battle bridge.
    for chess in season
        .get_mut("charChessDataDict")?
        .as_object_mut()?
        .values_mut()
    {
        chess
            .as_object_mut()?
            .entry("equipSlotNum")
            .or_insert(Value::from(2));
    }
    Some(())
}

fn legacy_enum_name<'a>(
    value: &'a Value,
    package: Option<&'a Package>,
    enum_id: &str,
) -> Option<&'a str> {
    value
        .as_str()
        .or_else(|| package?.enum_name(enum_id, value.as_i64()?))
}

fn record_value(package: &Package, record: Record<'_>, depth: usize) -> Option<Value> {
    if depth > 64 {
        return None;
    }
    let class = package.class(record.class_name())?;
    let mut value = Map::new();
    for field in &class.fields {
        value.insert(
            camel_case(&field.name),
            field_value(package, record, field, depth + 1)?,
        );
    }
    Some(Value::Object(value))
}

fn field_value(
    package: &Package,
    record: Record<'_>,
    field: &SchemaField,
    depth: usize,
) -> Option<Value> {
    if depth > 64 {
        return None;
    }
    let name = field.name.as_str();
    match field.kind {
        Kind::Str => Some(record.str(name).map(Value::from).unwrap_or(Value::Null)),
        Kind::Bool => Some(Value::from(record.bool(name).unwrap_or(false))),
        Kind::Int(_) => Some(Value::from(record.i64(name).unwrap_or(0))),
        Kind::F32 => Some(Value::from(record.f32(name).unwrap_or(0.0))),
        Kind::Table => match record.table(name) {
            Some(child) => record_value(package, child, depth + 1),
            None if !record.has(name) => Some(Value::Null),
            None => None,
        },
        Kind::VecTable => {
            let is_dict = field.class.as_deref()?.starts_with("dict__");
            let Some(list) = record.list(name) else {
                return (!record.has(name)).then(|| {
                    if is_dict {
                        Value::Object(Map::new())
                    } else {
                        Value::Null
                    }
                });
            };
            if is_dict {
                let mut values = Map::new();
                for index in 0..list.len() {
                    let pair = list.table(index)?;
                    let class = package.class(pair.class_name())?;
                    let key = match class.field("Key")?.kind {
                        Kind::Str => pair.str("Key")?.to_owned(),
                        Kind::Int(_) => pair.i64("Key").unwrap_or(0).to_string(),
                        _ => return None,
                    };
                    let value = field_value(package, pair, class.field("Value")?, depth + 1)?;
                    if values.insert(key, value).is_some() {
                        return None;
                    }
                }
                Some(Value::Object(values))
            } else {
                let values = (0..list.len())
                    .map(|index| record_value(package, list.table(index)?, depth + 1))
                    .collect::<Option<Vec<_>>>()?;
                Some(Value::Array(values))
            }
        }
        Kind::VecStr | Kind::VecBool | Kind::VecInt(_) | Kind::VecF32 | Kind::VecF64 => {
            let Some(list) = record.list(name) else {
                return (!record.has(name)).then_some(Value::Null);
            };
            let values = (0..list.len())
                .map(|index| match field.kind {
                    Kind::VecStr => list.str(index).map(Value::from),
                    Kind::VecBool => list.bool(index).map(Value::from),
                    Kind::VecInt(_) => list.i64(index).map(Value::from),
                    Kind::VecF32 => list.f32(index).map(Value::from),
                    Kind::VecF64 => list.f64(index).map(Value::from),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Value::Array(values))
        }
        Kind::Unknown if field.ty.starts_with("vec:list_") => {
            if !record.has(name) {
                return Some(Value::Null);
            }
            Some(Value::from(record.int_lists(name)?))
        }
        Kind::F64 | Kind::Unknown => None,
    }
}

fn camel_case(name: &str) -> String {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return String::new();
    };
    first.to_lowercase().chain(characters).collect()
}
