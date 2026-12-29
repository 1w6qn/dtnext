use std::collections::BTreeMap;
use dtnext_data::record::JsonFormat;
use dtnext_rules_core::activity::window::ActivityWindow;
use dtnext_rules_core::prelude::*;
pub use dtnext_rules_core::activity::is_legacy_autochess as is_legacy_activity;
use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;

pub const ACTIVITY_ID: &str = "act3autochess";
pub const VERSION_ID: &str = "V3_1";
pub(super) const REGULATION_EXPANSION_ID: &str = "V3_1_1";
pub(super) const LEGACY_TYPE: &str = "AUTOCHESS_SEASON";
pub(super) const MODE_TYPE_ENUM: &str = dtnext_data::enums::AUTOCHESS_MODE;
const MODE_DIFFICULTY_ENUM: &str = dtnext_data::enums::AUTOCHESS_DIFFICULTY;

pub fn is_regulation_version(version_id: &str) -> bool {
    matches!(version_id, VERSION_ID | REGULATION_EXPANSION_ID)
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
    legacy_reward_ends: Option<BTreeMap<String, i64>>,
}

impl AutoChessData {
    // 包内 schema 缺少枚举类型信息，沿用原生 JSON 的整数表示。
    pub fn load(package: &Package) -> Option<Self> {
        if let Some(bytes) = package.table(TABLE)?.json() {
            return Self::load_regulation_json(package, package.content_hash.clone(), bytes)
                .or_else(|| Self::load_legacy_json(package.content_hash.clone(), bytes));
        }
        let root = package.root(TABLE)?;
        let shared = JsonFormat::Strict.record(root.table("AutoChessData")?)?;
        let activity = root.table("Activity")?;
        let field = if activity.class().field(LEGACY_TYPE).is_some() {
            LEGACY_TYPE
        } else {
            "DefaultAutoChessData"
        };
        let seasons = JsonFormat::Strict.field(activity, field)?;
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
                |id| Some(ActivityWindow::for_activity(package, id, LEGACY_TYPE)?.bounds()),
            );
        }
        Self::from_current(package.content_hash.clone(), shared, seasons)
    }

    pub fn load_regulation_json(_package: &Package, content_hash: String, bytes: &[u8]) -> Option<Self> {
        let mut table: Value = dtnext_json::from_slice(bytes).ok()?;
        let shared = table.get_mut("autoChessData")?.take();
        let seasons = table.get_mut("activity")?.get_mut("AUTOCHESS")?.take();
        Self::from_current(content_hash, shared, seasons)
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

    fn from_current(content_hash: String, shared: Value, seasons: Value) -> Option<Self> {
        let versions = shared.get("versionInfoDict")?.clone();
        let data = Self {
            content_hash,
            shared,
            versions,
            seasons,
            hidden_boss_gate: super::hidden_boss::HiddenBossGate::regulation_default(),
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
                    let version_start = row.field_i64("startTime")
                        .filter(|time| *time > 0)
                        .or_else(|| row.field_i64("appearTimeOnMainScreen"))?;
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
                let last = activity_versions.get(index + 1).map_or(end, |(time, _, _)| time - 1);
                let mut row = row.as_object()?.clone();
                row.insert("versionId".into(), Value::from(id.as_str()));
                row.insert("startTime".into(), Value::from(*start));
                row.insert("endTime".into(), Value::from(last));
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
            legacy_reward_ends: Some(reward_ends),
        })
    }

    pub fn is_legacy(&self) -> bool {
        self.legacy_reward_ends.is_some()
    }

    pub(super) fn match_seconds(&self) -> i64 {
        self.shared["constData"]["matchTimeMax"]
            .as_f64()
            .map_or(120, |seconds| seconds as i64)
            .max(1)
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
        is_regulation_version(version)
            && package.enum_text(dtnext_data::enums::AUTOCHESS_PERIOD, period) == Some("SEASON")
    }

    pub fn active_version(&self, now: i64) -> Option<(&str, &str)> {
        self.select_version(now, |_, version| {
            version.field_i64("endTime").is_some_and(|end| now <= end)
        })
    }

    pub fn reward_version(&self, now: i64) -> Option<(&str, &str)> {
        let reward_ends = some_or!(&self.legacy_reward_ends, return self.active_version(now));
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
                let sort_id = row.field_i64("sortId").unwrap_or(0);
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
                version.field_str("activityId")
                    .and_then(|activity| self.season(activity, id))
                    .is_some()
            })
            .max_by_key(|(id, version)| {
                (
                    version.field_i64("startTime")
                        .unwrap_or(0),
                    version.field_i64("sortId").unwrap_or(0),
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

pub(super) fn normalize_enum(package: &Package, value: &mut Value, kind: &str) -> Option<()> {
    let name = package.enum_text(kind, value)?;
    if !value.is_string() {
        *value = Value::from(name);
    }
    Some(())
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
        if mode.field_i64("startTime").unwrap_or(0) <= 0 {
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
        for row in season.get_mut("milestoneList")?.as_array_mut()? {
            let kind = row.get_mut("rewardItem")?.get_mut("type")?;
            normalize_enum(package, kind, dtnext_data::enums::ITEM_TYPE)?;
        }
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
            let allowed = band.get("modeTypeList")?.as_array()?.iter()
                .map(|value| legacy_enum_name(value, package, MODE_TYPE_ENUM))
                .collect::<Option<Vec<_>>>()?;
            let inactive = mode_fields
                .iter()
                .filter(|(_, mode_type, _)| !allowed.contains(&mode_type.as_str()))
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
    match package {
        Some(package) => package.enum_text(enum_id, value),
        None => value.as_str(),
    }
}
