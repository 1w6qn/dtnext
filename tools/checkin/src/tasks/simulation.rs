use super::Context;
use crate::data::table;
use anyhow::{ensure, Context as _, Result};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

mod combat;
mod plan;
mod result;
mod roster;
mod stage;

use combat::Battle;
use plan::{Action, Deployment};
use roster::Member;
use stage::{Cell, Stage};

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn rows(value: &Value) -> impl Iterator<Item = (&str, &Value)> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, row)| (key.as_str(), row))
}

fn s(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn n(value: &Value) -> f64 {
    value.as_f64().unwrap_or_default()
}

fn int(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|v| v as i64))
        .or_else(|| value.as_str()?.parse().ok())
        .unwrap_or_default()
}

fn scale(value: &Value) -> f64 {
    value.as_f64().unwrap_or(1.0)
}

fn first_str<'a>(values: &[&'a Value]) -> &'a str {
    values
        .iter()
        .filter_map(|v| v.as_str())
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

fn first_number(values: &[&Value], otherwise: f64) -> f64 {
    values
        .iter()
        .find_map(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok()))
        .unwrap_or(otherwise)
}

#[derive(Clone, Copy, Default)]
struct Attributes {
    hp: f64,
    atk: f64,
    def: f64,
    res: f64,
    speed: f64,
    interval: f64,
}

impl Attributes {
    fn modify(&mut self, buff: &Value) {
        self.hp = ((self.hp + n(&buff["hpAdd"])) * scale(&buff["maxHpScale"])).max(1.0);
        self.atk = ((self.atk + n(&buff["atkAdd"])) * scale(&buff["atkScale"])).max(0.0);
        self.def = ((self.def + n(&buff["defAdd"])) * scale(&buff["defScale"])).max(0.0);
        self.res = (self.res + n(&buff["resAdd"])) * scale(&buff["resScale"]);
        self.speed = (self.speed + n(&buff["attackSpeedAdd"])) * scale(&buff["attackSpeedScale"]);
    }

    fn period(&self, speed_bonus: f64) -> f64 {
        self.interval * 100.0 / (self.speed + speed_bonus).clamp(20.0, 600.0)
    }
}

pub(crate) fn solve(
    ctx: &mut Context,
    mode: &str,
    stage_id: &str,
    squad: &Value,
    buffs: &Value,
) -> Result<Value> {
    let start = Instant::now();
    let timeout = buffs["timeoutSeconds"]
        .as_f64()
        .filter(|&v| v > 0.0)
        .and_then(|v| Duration::try_from_secs_f64(v).ok())
        .and_then(|d| start.checked_add(d));
    ctx.checkpoint()?;
    let journal = if squad["journal"].is_object() {
        &squad["journal"]
    } else {
        squad
    };
    let recorded = if journal["logs"].is_array() {
        &journal["logs"]
    } else {
        &journal["log"]
    };
    let replay = !array(recorded).is_empty();
    let strict = buffs["strictReplay"] == true;
    ensure!(replay || !strict, "严格推演需要完整的录像动作");
    let mut notes = Vec::new();
    let mut stage = Stage::load(mode, stage_id, buffs, journal, &mut notes)?;
    if let Some(ticks) = buffs["maxTicks"].as_u64().filter(|&v| v > 0) {
        stage.horizon = stage.horizon.min(ticks as f64 / 30.0);
    }
    let mut roster = roster::load(&ctx.data, journal, mode, buffs, &mut notes)?;
    stage.limit = stage.limit.min(roster.len());
    let seed = first_number(&[&journal["randomSeed"], &buffs["seed"]], 0.0) as i64 as u32;
    let scripted = if replay {
        recorded
    } else if journal["ops"].is_array() {
        &journal["ops"]
    } else {
        &buffs["ops"]
    };
    let attempts = if !array(scripted).is_empty() {
        vec![plan::script(
            &stage,
            &mut roster,
            scripted,
            replay,
            strict,
            &mut notes,
        )?]
    } else {
        plan::candidates(&stage, &roster, mode, buffs)?
    };
    ensure!(!attempts.is_empty(), "{stage_id} 没有可用部署方案");
    roster::prepare_summons(&mut roster, strict, &mut notes)?;
    let mut best = None;
    let mut best_score = i64::MIN;
    let mut evaluations = 0;
    for deployment in &attempts {
        ctx.checkpoint()?;
        let mut battle = Battle::new(&stage, &roster, deployment, seed);
        battle.run(ctx, timeout)?;
        if strict {
            ensure!(
                battle.skipped == 0 && battle.action_cursor == deployment.actions.len(),
                "严格推演中有 {} 个动作跳过，{} 个未执行",
                battle.skipped,
                deployment.actions.len() - battle.action_cursor
            );
        }
        if battle
            .stats
            .iter()
            .zip(&roster)
            .all(|(stat, member)| stat.spawns == 0 || member.token.is_some())
        {
            continue;
        }
        evaluations += 1;
        let score = battle.score();
        if score > best_score {
            best_score = score;
            let perfect = battle.perfect();
            best = Some(battle);
            if perfect {
                break;
            }
        }
    }
    let best = best.context("没有干员成功入场，无法进行战斗模拟")?;
    if replay {
        let recorded = &journal["metadata"];
        if recorded["killedEnemiesCnt"]
            .as_i64()
            .is_some_and(|k| k != best.kills)
            || recorded["missedEnemiesCnt"]
                .as_i64()
                .is_some_and(|m| m != best.missed)
        {
            notes.push(format!(
                "模拟与录像战果有差异，模拟击杀 {}、漏怪 {}，未改写模拟结果",
                best.kills, best.missed
            ));
        }
    }
    if best.unfinished() > 0 {
        notes.push(format!("战斗结束时仍有 {} 名敌人未结算", best.unfinished()));
    }
    let pending = best.deployment.actions.len() - best.action_cursor;
    if best.skipped > 0 || pending > 0 {
        notes.push(format!(
            "跳过 {} 个动作，另有 {pending} 个未执行",
            best.skipped
        ));
    }
    ctx.detail(format!(
        "{stage_id} 已推演 {evaluations} 个方案，{}，击杀 {}、漏怪 {}、剩余生命 {}",
        best.deployment.label, best.kills, best.missed, best.life
    ));
    for note in notes.iter().take(6) {
        ctx.detail(note.clone());
    }
    let mut result = best.report(int(&buffs["beginTs"]), notes);
    result["evaluations"] = json!(evaluations);
    Ok(result)
}
