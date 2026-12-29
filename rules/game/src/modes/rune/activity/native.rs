use std::collections::{BTreeMap, BTreeSet};
use anyhow::{Context, Result, ensure};
use dtnext_data::{enums::ITEM_TYPE, record::JsonFormat};
use dtnext_rules_core::activity::window::ActivityWindow;
use dtnext_rules_core::prelude::*;

use super::{
    ACTIVITY_ID, CN_RESET_UTC, COIN_ID, DAY_SECONDS, Economy, LAST_BATTLE_DAY, PT_ID,
    Rune, Stage, StageKind, Tables, missions, shop,
};
use crate::rune::LAST_SHOP_DAY;

#[derive(Debug, Clone, Copy)]
pub(in crate::modes::rune) struct Window {
    pub first: i64,
    start: i64,
    pub play_end: i64,
    shop_end: i64,
}

impl Window {
    pub fn day_at(self, ts: i64) -> Option<u8> {
        if !(self.start..=self.shop_end).contains(&ts) {
            return None;
        }
        u8::try_from((ts - self.first) / DAY_SECONDS + 1).ok()
            .filter(|day| *day <= LAST_SHOP_DAY)
    }

    pub(super) fn days(self, start: i64, end: i64) -> Result<(u8, u8)> {
        // BasicInfo 以 03:59:59 结束，轮换表还可能写下一周期的 04:00 边界。
        let last = end - i64::from(end.rem_euclid(DAY_SECONDS) == CN_RESET_UTC);
        let first = self.day_at(start).context("初代合约日程开始时间越界")?;
        let through = self.day_at(last).context("初代合约日程结束时间越界")?;
        ensure!(start <= last && last <= self.play_end, "初代合约日程超出作战期");
        Ok((first, through))
    }
}

impl Tables {
    pub fn load(package: Option<&Package>, day: Option<u8>) -> Result<Option<Self>> {
        ensure!(day.is_none_or(|n| (1..=LAST_SHOP_DAY).contains(&n)), "初代合约归档日必须为 1..={LAST_SHOP_DAY}");
        let Some(package) = package else { return Ok(None) };
        let Some(basic) = ActivityWindow::for_activity(package, ACTIVITY_ID, "TYPE_ACT5D1") else {
            return Ok(None);
        };
        let (start, play_end, shop_end) = basic.bounds();
        let window = Window {
            first: start - (start - CN_RESET_UTC).rem_euclid(DAY_SECONDS),
            start, play_end, shop_end,
        };
        if let Some(row) = package.activity_data()
            .and_then(|data| data.list("TypeAct5d1Data"))
            .and_then(|rows| rows.find_by_str("Key", ACTIVITY_ID))
        {
            let detail = row.table("Value").context("初代合约原生目录缺少 Value")?;
            return Self::native(package, detail, window, day).map(Some);
        }
        // 国服已清空服务端下发的活动详情。仅在原活动和两种旧货币同时存在时
        // 启用独立历史目录，绝不向不完整的原生表填入 archive: 别名。
        if ![COIN_ID, PT_ID].iter().all(|id| package.item(id)
            .is_some_and(|item| item.enum_name("ItemType", ITEM_TYPE) == Some("ACTIVITY_ITEM")))
        {
            return Ok(None);
        }
        let mut tables = Self::from_catalog(
            include_bytes!("../../../../../../data/rune/act5d1.json"), day, "prtsSemantic",
        )?;
        tables.window = Some(window);
        Ok(Some(tables))
    }

    fn native(package: &Package, row: Record<'_>, window: Window, day: Option<u8>) -> Result<Self> {
        let mut data = JsonFormat::Strict.record(row).context("读取 Activity.TypeAct5d1Data 失败")?;
        ensure!(data["coinItemId"] == COIN_ID && data["ptItemId"] == PT_ID, "初代合约货币与活动不符");
        let mut stages = BTreeMap::new();
        let mut periods = BTreeMap::new();
        for common in rows(&data, "stageCommonData")? {
            let id = text(common, "stageId")?;
            let unlocks = data["runeUnlockDict"][id].as_array().map(Vec::as_slice).unwrap_or_default();
            let kind = if unlocks.is_empty() { StageKind::Daily } else { StageKind::Permanent };
            let mut stage_periods = BTreeMap::new();
            let mut selections = BTreeMap::<&str, Vec<u8>>::new();
            for schedule in rows(&data, "runeStageData")?.iter().filter(|s| s["stageId"] == id) {
                let period = text(schedule, "runeReId")?;
                let (first, last) = window.days(
                    number(schedule, "startTime")?, number(schedule, "endTime")?,
                )?;
                for day in first..=last {
                    ensure!(stage_periods.insert(day, period.to_owned()).is_none(), "初代合约轮换重叠 {id}");
                }
                for key in schedule["runeList"].as_array().into_iter().flatten() {
                    let key = key.as_str().context("初代合约轮换标识缺失")?;
                    selections.entry(key).or_default().extend(first..=last);
                }
            }
            ensure!(!stage_periods.is_empty(), "初代合约缺少关卡日程 {id}");
            let days: Vec<_> = stage_periods.keys().copied().collect();
            let extra = rows(&data, "stageRune")?.iter().find(|s| s["stageId"] == id)
                .with_context(|| format!("初代合约缺少关卡效果 {id}"))?;
            let mut runes = Vec::new();
            let mut ids = BTreeSet::new();
            for packed in rows(extra, "runes")? {
                let key = text(packed, "id")?;
                ensure!(ids.insert(key), "初代合约标识重复 {key}");
                let score = packed["points"].as_f64()
                    .filter(|p| (0.0..=3.0).contains(p) && p.fract() == 0.0)
                    .with_context(|| format!("初代合约分数非法 {key}"))? as i64;
                let unlock = unlocks.iter().find(|r| r["runeId"] == key);
                let price = match unlock.map(|r| &r["priceItem"]) {
                    Some(bundle) if !bundle.is_null() => {
                        let price = number(bundle, "count")?;
                        ensure!(price >= 0 && (price == 0 || (bundle["id"] == PT_ID && score > 0)),
                            "初代合约解锁费用非法 {key}");
                        price
                    }
                    _ => 0,
                };
                let mut open_days = selections.remove(key).unwrap_or_default();
                if kind == StageKind::Permanent && open_days.is_empty() {
                    open_days.clone_from(&days);
                }
                let release = data["runeReleaseData"].as_array().into_iter().flatten()
                    .find(|r| r["stageId"] == id && r["runeId"] == key);
                let unlock_day = match release {
                    Some(release) => window.day_at(number(release, "releaseTime")?)
                        .filter(|n| *n <= LAST_BATTLE_DAY).context("初代合约开放时间越界")?,
                    None => *open_days.first().context("初代合约未编入任何轮换")?,
                };
                runes.push(Rune {
                    id: key.into(), key: key.into(),
                    label: unlock.and_then(|r| r.field_str("runeName")).unwrap_or_default().into(),
                    description: packed.field_str("description").unwrap_or_default().into(),
                    score, group: packed.field_str("mutexGroupKey").filter(|s| !s.is_empty()).unwrap_or(key).into(),
                    unlock_day, days: open_days, assist: score == 0, needs_purchase: price > 0, price,
                });
            }
            ensure!(!runes.is_empty() && selections.is_empty(), "初代合约轮换与关卡效果不匹配 {id}");
            let stage = Stage {
                stage_id: id.into(), level_id: text(common, "levelId")?.into(),
                name: text(common, "name")?.into(), zone: common.field_str("description").unwrap_or_default().into(),
                enemy_ids: Vec::new(), kind, days, runes,
            };
            ensure!(stages.insert(id.to_owned(), stage).is_none(), "初代合约关卡重复 {id}");
            periods.insert(id.to_owned(), stage_periods);
        }
        ensure!(!stages.is_empty(), "初代合约原生目录没有关卡");
        let missions = missions::native(&data, window, &stages)?;
        let goods = shop::native(package, &mut data)?;
        for list in ["missionData", "missionGroup"] {
            for row in data[list].as_array_mut().into_iter().flatten() {
                project_enum(package, row, "type", dtnext_data::enums::MISSION_TYPE)?;
                if list == "missionData" {
                    project_enum(package, row, "itemBgType", "enum__Torappu_MissionItemBgType")?;
                }
                for reward in row["rewards"].as_array_mut().into_iter().flatten() {
                    project_enum(package, reward, "type", ITEM_TYPE)?;
                }
            }
        }
        for unlocks in data["runeUnlockDict"].as_object_mut().into_iter().flat_map(|map| map.values_mut()) {
            for row in unlocks.as_array_mut().into_iter().flatten() {
                if !row["priceItem"].is_null() {
                    project_enum(package, &mut row["priceItem"], "type", ITEM_TYPE)?;
                }
            }
        }
        Ok(Self {
            day, window: Some(window), native: Some(data), stages, periods,
            rotations: Vec::new(), economy: Economy { goods, missions },
        })
    }
}

fn project_enum(package: &Package, row: &mut Value, field: &str, kind: &str) -> Result<()> {
    let id = number(row, field)?;
    let label = package.enum_name(kind, id).with_context(|| format!("初代合约未知枚举 {kind}={id}"))?;
    row[field] = json!(label);
    Ok(())
}

pub(super) fn rows<'a>(value: &'a Value, name: &str) -> Result<&'a [Value]> {
    value.field_array(name).map(Vec::as_slice).with_context(|| format!("初代合约缺少列表 {name}"))
}

pub(super) fn text<'a>(value: &'a Value, name: &str) -> Result<&'a str> {
    value.field_str(name).filter(|s| !s.is_empty()).with_context(|| format!("初代合约缺少标识 {name}"))
}

pub(super) fn number(value: &Value, name: &str) -> Result<i64> {
    value.field_i64(name).with_context(|| format!("初代合约缺少数值 {name}"))
}

pub(super) fn detail(data: &Value, shift: i64) -> Value {
    let mut detail = data.clone();
    if shift != 0 {
        for (list, fields) in [
            ("runeStageData", &["startTime", "endTime"][..]),
            ("runeReleaseData", &["releaseTime"][..]),
            ("missionData", &["countEndTs"][..]),
            ("missionGroup", &["startTs", "endTs"][..]),
        ] {
            for row in detail[list].as_array_mut().into_iter().flatten() {
                for field in fields {
                    if let Some(time) = row[*field].as_i64().filter(|t| *t > 0) {
                        row[*field] = json!(time + shift);
                    }
                }
            }
        }
    }
    detail
}
