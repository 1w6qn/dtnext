use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::battle::default_stage_state;
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::mission::{record_act20side, Act20sideEvent};
use crate::RuleError;

use super::{
    content, installed, is_competition_stage, require_retro_workshop, require_workshop, stage_open,
    validate_car, Act20SideScope, EXT, PERMANENT, TYPE,
};

#[derive(Deserialize, Serialize)]
struct Race {
    id: String,
    stage: String,
    login_time: i64,
    started_at: i64,
    parts: Vec<String>,
}

pub(super) fn start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    scope: &Act20SideScope,
    stage: &str,
    car: &Value,
    nonce: u128,
) -> Result<Value, RuleError> {
    if !is_competition_stage(package, stage) || stage_open(package, stage, now) != Some(true) {
        return Err(RuleError::bad_request("自走车赛道尚未开放"));
    }
    let id = match scope {
        Act20SideScope::Activity(id) => {
            require_workshop(state, package, now, id, false)?;
            id
        }
        Act20SideScope::Retro(id) if id == PERMANENT => {
            require_retro_workshop(state, package, now)?;
            id
        }
        _ => return Err(RuleError::bad_request("未知的理想城别传")),
    };
    let goal = content::car_constants(package)
        .and_then(|v| v.i64("SpLevelUnlockItemCnt"))
        .filter(|n| *n > 0)
        .ok_or_else(|| RuleError::internal("缺少自走车赛道解锁配置"))?;
    let count = content::equipment(package)
        .filter(|(id, _)| super::owned(state, id) > 0)
        .count();
    if count < goal as usize {
        return Err(RuleError::bad_request("自走车赛道所需的装备数量不足"));
    }
    let car = validate_car(state, package, car)?;
    let digits = format!("{nonce:032x}");
    let race = Race {
        id: format!(
            "{}-{}-{}-{}-{}",
            &digits[..8],
            &digits[8..12],
            &digits[12..16],
            &digits[16..20],
            &digits[20..]
        ),
        stage: stage.to_string(),
        login_time: crate::battle::report::login_time_of(state),
        started_at: now,
        parts: installed(&car),
    };
    ext_set(state, &[EXT, id, "pendingRace"], json!(race))?;
    ext_remove(state, &[EXT, id, "lastRace"])?;
    let stage_path = ["dungeon", "stages", stage];
    if !state.contains(&stage_path) {
        state.set_value(&stage_path, default_stage_state(stage))?;
    }
    let starts = state
        .get_i64(&["dungeon", "stages", stage, "startTimes"])
        .unwrap_or_default();
    state.set_i64(
        &["dungeon", "stages", stage, "startTimes"],
        starts.saturating_add(1),
    )?;
    Ok(json!({"battleId": race.id}))
}

pub(super) fn finish(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    scope: &Act20SideScope,
    data: &str,
    battle_data: &Value,
) -> Result<Value, RuleError> {
    let id = match scope {
        Act20SideScope::Activity(id) if matches!(id.as_str(), super::ORIGINAL | super::RERUN) => id,
        Act20SideScope::Retro(id) if id == PERMANENT => id,
        _ => return Err(RuleError::bad_request("未知的理想城活动")),
    };
    let pending = [EXT, id, "pendingRace"];
    let Some(race) =
        ext_get(state, &pending).and_then(|value| serde_json::from_value::<Race>(value).ok())
    else {
        if let Some(last) = ext_get(state, &[EXT, id, "lastRace"]) {
            if let Some(login_time) = last["loginTime"].as_i64() {
                if let Ok(report) = crate::battle::report::decrypt_battle_data(data, login_time) {
                    if report["battleId"].as_str() == last["battleId"].as_str()
                        && report["battleId"].is_string()
                    {
                        return Ok(last["response"].clone());
                    }
                }
            }
        }
        return Err(RuleError::bad_request("自走车赛道缺少开战凭证"));
    };
    let report = crate::battle::report::decrypt_battle_data(data, race.login_time)
        .map_err(|_| RuleError::bad_request("自走车赛道战报格式非法"))?;
    let stars = report["completeState"]
        .as_i64()
        .filter(|n| (1..=3).contains(n))
        .ok_or_else(|| RuleError::bad_request("自走车赛道战报缺少结束状态"))?;
    if report["battleId"].as_str() != Some(&race.id)
        || report["stageId"]
            .as_str()
            .is_some_and(|id| id != race.stage)
        || now < race.started_at
    {
        return Err(RuleError::bad_request("自走车赛道战报与本次开战不符"));
    }
    let score = score(package, &race, &report, battle_data);
    let previous = match scope {
        Act20SideScope::Activity(_) => state.get(&[
            "activity",
            TYPE,
            id,
            "entertainmentCompetition",
            &race.stage,
        ]),
        Act20SideScope::Retro(_) => ext_get(state, &[EXT, id, "records", &race.stage]),
    };
    let is_new = previous
        .as_ref()
        .is_none_or(|record| score.total() > total(record));
    if is_new {
        let record = score.record();
        match scope {
            Act20SideScope::Activity(_) => {
                state.set_value(
                    &[
                        "activity",
                        TYPE,
                        id,
                        "entertainmentCompetition",
                        &race.stage,
                    ],
                    record,
                )?;
            }
            Act20SideScope::Retro(_) => {
                ext_set(state, &[EXT, id, "records", &race.stage], record)?;
            }
        }
    }
    if stars >= 2 {
        let path = ["dungeon", "stages", &race.stage];
        let rank = state
            .get_i64(&[path[0], path[1], path[2], "state"])
            .unwrap_or_default()
            .max(stars);
        let count = state
            .get_i64(&[path[0], path[1], path[2], "completeTimes"])
            .unwrap_or_default();
        state.set_i64(&[path[0], path[1], path[2], "state"], rank)?;
        state.set_i64(
            &[path[0], path[1], path[2], "completeTimes"],
            count.saturating_add(1),
        )?;
    }
    if matches!(scope, Act20SideScope::Activity(_)) {
        record_act20side(
            state,
            package,
            race.started_at,
            id,
            Act20sideEvent::PassStageWithCar {
                stage_id: &race.stage,
                stars,
                accessories: &race.parts,
            },
        )?;
    }
    let response = json!({
        "performance": score.performance, "expression": score.expression, "operation": score.operation,
        "total": score.total(), "level": score.level(), "isNew": is_new,
    });
    ext_remove(state, &pending)?;
    ext_set(
        state,
        &[EXT, id, "lastRace"],
        json!({"battleId": race.id, "loginTime": race.login_time, "response": response}),
    )?;
    Ok(response)
}

struct Score {
    performance: i64,
    expression: i64,
    operation: i64,
}

impl Score {
    fn total(&self) -> i64 {
        (self.performance + self.expression + self.operation).clamp(0, i32::MAX.into())
    }

    fn level(&self) -> &'static str {
        // 当前内容包仅保留评级枚举。这里使用服务端暂定阈值。
        match self.total() {
            150_000.. => "SS",
            100_000.. => "S",
            50_000.. => "A",
            _ => "B",
        }
    }

    fn record(&self) -> Value {
        json!({"performance": self.performance, "expression": self.expression,
            "operation": self.operation, "level": self.level()})
    }
}

fn number(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

fn total(value: &Value) -> i64 {
    ["performance", "expression", "operation"]
        .into_iter()
        .filter_map(|key| number(&value[key]))
        .fold(0, i64::saturating_add)
}

fn score(package: &Package, race: &Race, report: &Value, battle_data: &Value) -> Score {
    let stats = &report["battleData"]["stats"];
    let extra = &stats["extraBattleInfo"];
    let read = |key: &str| number(&extra[key]).or_else(|| number(&stats[key]));
    let packed = &extra["cartCompetition"];
    let score_field = |key: &str| {
        number(&packed[key])
            .or_else(|| read(key))
            .map(|value| value.clamp(i32::MIN.into(), i32::MAX.into()))
    };
    let bounded = |value: Option<i64>| value.unwrap_or_default().clamp(0, i32::MAX.into());
    let component = |key: &str| bounded(read(key));
    let coach_hits = bounded(
        read("SIMPLE,enemy_1263_durbus_2,take").or_else(|| read("enemy_1263_durbus_2_take")),
    );
    let kills = bounded(
        read("SIMPLE,enemy_1265_durcar,kill_others").or_else(|| number(&report["killCnt"])),
    );
    let collisions = bounded(read("enemy_1265_durcar_hit")).max(kills);
    let damage = bounded(read("enemy_1265_durcar_damage").or(Some(kills * 500)));
    let rarity: i64 = race
        .parts
        .iter()
        .filter_map(|id| {
            content::equipment(package)
                .find_map(|(key, part)| (key == id).then(|| part.i64("Rarity")).flatten())
        })
        .sum();
    // 缺少分项时按战报可用统计和开战时的装配估算。
    let elapsed = number(&report["battleData"]["completeTime"])
        .or_else(|| number(&battle_data["completeTime"]))
        .unwrap_or_default()
        .clamp(0, 120_000)
        / 1000;
    let last_launch = component("enemy_1265_durcar_last_launch").min(elapsed);
    Score {
        performance: score_field("performance")
            .unwrap_or_else(|| (3_000 + damage - coach_hits * 500).clamp(0, i32::MAX.into())),
        expression: score_field("expression").unwrap_or_else(|| {
            (3_000 + 1_600 * rarity + collisions * 300).clamp(0, i32::MAX.into())
        }),
        operation: score_field("operation").unwrap_or_else(|| {
            (21_000 + last_launch * 1_000 - (elapsed - last_launch) * 300
                + component("enemy_1265_durcar_drive_time") * 1_000)
                .clamp(0, i32::MAX.into())
        }),
    }
}
