use std::collections::BTreeSet;

use anyhow::{ensure, Context as _, Result};
use serde_json::{json, Value};

use super::{current, map, num, pairs, rows, run, table, text, Context, Run};

pub(super) fn approve(
    ctx: &mut Context,
    run: &Run,
    stage: &str,
    index: i64,
    max_runs: i64,
) -> Result<bool> {
    if run.cfg["battleApproval"] != true {
        return Ok(true);
    }
    let timeout = std::env::var("WEBUI_LIVE_ROGUELIKE_APPROVAL_TIMEOUT_SECONDS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(300)
        .clamp(30, 3600);
    let game = current(&ctx.data);
    let battle = run.stats.battles + 1;
    let request = json!({
        "runIndex":index, "maxRuns":max_runs, "battleIndex":battle, "stageId":stage,
        "themeId":run.theme["id"], "themeName":run.theme["name"],
        "mode":game["game"]["mode"], "modeGrade":game["game"]["modeGrade"],
        "zone":map::layer(game), "label":format!("第 {index} 局 · 第 {battle} 场 · 关卡 {stage}"),
        "detail":run::snapshot(&ctx.data)
    });
    ctx.approve(request, timeout)
}

#[derive(Default)]
pub(super) struct Battle {
    stage: String,
    content: Value,
}

fn pending(game: &Value) -> Option<&Value> {
    rows(&game["player"]["pending"])
        .iter()
        .find(|event| event["type"] == "BATTLE")
        .and_then(|event| event.get("content"))
        .filter(|c| c.is_object())
}

impl Battle {
    pub(super) fn capture(ctx: &Context, stage: &str) -> Self {
        Self {
            stage: stage.to_owned(),
            content: pending(current(&ctx.data)).cloned().unwrap_or_default(),
        }
    }

    pub(super) fn finish(&mut self, ctx: &mut Context) -> Result<()> {
        let game = current(&ctx.data);
        let content = pending(game).unwrap_or(&self.content);
        let stage = [
            text(&content["battle"]["stageId"]),
            text(&content["stageId"]),
            &self.stage,
        ]
        .into_iter()
        .find(|id| !id.is_empty())
        .or_else(|| map::current_stage(game))
        .context("当前战斗缺少关卡 ID，停止结算")?
        .to_owned();
        ensure!(
            self.stage.is_empty() || self.stage == stage,
            "待结算关卡与开战关卡不一致"
        );
        let squad = game["troop"]["chars"].clone();
        ensure!(
            pairs(&squad).next().is_some() || !rows(&squad).is_empty(),
            "当前对局缺少战斗编队"
        );
        let (buffs, unknown) = normalize(content, &squad)?;
        if !unknown.is_empty() {
            ctx.detail(format!(
                "关卡 {stage} 未纳入模拟的效果或近似计算项包括 {}",
                unknown.into_iter().take(10).collect::<Vec<_>>().join("、")
            ));
        }
        let payload = crate::tasks::battle::simulate(ctx, "roguelike", &stage, &squad, &buffs)?;
        ensure!(
            payload.is_object() && !text(&payload["data"]).is_empty(),
            "模拟没有生成完整战报"
        );
        ctx.post("/rlv2/battleFinish", payload)?;
        *self = Self::default();
        Ok(())
    }
}

fn factor(value: f64) -> f64 {
    if value > 1.0 {
        value
    } else {
        value + 1.0
    }
}

fn combine(target: &mut Value, field: &str, value: f64) {
    let old = target[field].as_f64();
    let value = if field.ends_with("Scale") {
        old.unwrap_or(1.0) * value
    } else {
        old.unwrap_or_default() + value
    };
    target[field] = json!(value);
}

fn attribute(name: &str, mul: bool, enemy: bool) -> Option<&'static str> {
    let (add, scale) = match name {
        "atk" => ("atkAdd", "atkScale"),
        "def" => ("defAdd", "defScale"),
        "max_hp" => ("hpAdd", "maxHpScale"),
        "magic_resistance" | "res" => ("resAdd", "resScale"),
        "attack_speed" => ("attackSpeedAdd", "attackSpeedScale"),
        "cost" if !enemy => ("costAdd", "costScale"),
        "block_cnt" if !enemy => ("blockAdd", "blockScale"),
        "move_speed" if enemy => ("moveSpeedAdd", "moveSpeedScale"),
        _ => return None,
    };
    Some(if mul { scale } else { add })
}

fn parts(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(['|', ','])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

struct Board<'a>(&'a [Value]);

impl<'a> Board<'a> {
    fn string(&self, key: &str) -> &'a str {
        self.0
            .iter()
            .find(|e| e["key"] == key)
            .map(|e| text(&e["valueStr"]))
            .unwrap_or("")
    }

    fn number(&self, key: &str) -> Option<f64> {
        self.0
            .iter()
            .find(|e| e["key"] == key)?
            .get("value")?
            .as_f64()
    }

    fn enemies(&self, buffs: &mut Value, field: &str, value: f64) -> Result<()> {
        let types = self
            .string("selector.enemy_level_type")
            .to_ascii_uppercase();
        let ids = self.string("selector.enemy");
        if !ids.is_empty() {
            for id in parts(ids) {
                if !types.is_empty() {
                    let enemy = &table("enemies")?[id][0];
                    let level = enemy["levelType"].as_str().unwrap_or("NORMAL");
                    if !parts(&types).any(|s| s == level) {
                        continue;
                    }
                }
                combine(&mut buffs["enemies"][id], field, value);
            }
        } else if !types.is_empty() {
            for level in parts(&types) {
                combine(&mut buffs["enemyLevels"][level], field, value);
            }
        } else {
            combine(&mut buffs["enemy"], field, value);
        }
        Ok(())
    }
}

fn normalize<'a>(content: &'a Value, squad: &Value) -> Result<(Value, BTreeSet<&'a str>)> {
    let mut buffs = json!({"maxDeploy":8, "horizonSeconds":300, "battle":content["battle"], "battleId":content["battleId"]});
    let mut unknown = BTreeSet::new();
    let raw = content["battle"]["unKeepBuff"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| rows(&content["unKeepBuff"]));
    let operators = table("character_table")?;
    let roster: Vec<_> = pairs(squad)
        .chain(rows(squad).iter().map(|c| ("", c)))
        .filter_map(|(key, c)| {
            let id = [
                text(&c["charId"]),
                text(&c["tmplId"]),
                text(&c["characterKey"]),
                key,
            ]
            .into_iter()
            .find(|s| s.starts_with("char_"))?;
            Some((id, text(&operators[id]["profession"])))
        })
        .collect();
    for buff in raw {
        let key = text(&buff["key"]);
        let board = Board(rows(&buff["blackboard"]));
        let selector = board.string("selector.profession");
        let profession = if selector.is_empty() {
            board.string("profession")
        } else {
            selector
        };
        let apply = |buffs: &mut Value, field: &str, value: f64, jobs: &str, limit: usize| {
            if jobs.is_empty() && limit == usize::MAX {
                combine(&mut buffs["operator"], field, value);
            } else {
                let mut seen = BTreeSet::new();
                for &(id, _) in roster
                    .iter()
                    .filter(|(_, job)| {
                        jobs.is_empty()
                            || parts(jobs).any(|job_id| job_id.eq_ignore_ascii_case(job))
                    })
                    .take(limit)
                {
                    if seen.insert(id) {
                        combine(&mut buffs["operators"][id], field, value);
                    }
                }
            }
        };
        match key {
            "char_attribute_add"
            | "char_squad_attribute_add"
            | "layer_char_attribute_add"
            | "char_attribute_mul"
            | "char_squad_attribute_mul"
            | "char_squad_attribute_mul_ex"
            | "layer_char_attribute_mul"
            | "char_random_target_attribute"
            | "zone_into_buff"
            | "global_buff_layer"
            | "enemy_attribute_add"
            | "enemy_attribute_mul" => {
                if key == "zone_into_buff" && board.string("buff") != "char_attribute_mul" {
                    unknown.insert(key);
                    continue;
                }
                let enemy = key.starts_with("enemy_");
                let mul = !key.ends_with("_add");
                let limit = if key == "char_random_target_attribute" {
                    unknown.insert(key);
                    board.number("cnt").unwrap_or(1.0).max(1.0) as usize
                } else {
                    usize::MAX
                };
                if key == "global_buff_layer" {
                    unknown.insert(key);
                }
                for entry in board.0 {
                    let Some(n) = entry["value"].as_f64() else {
                        continue;
                    };
                    let mut name = text(&entry["key"]);
                    if key == "char_random_target_attribute" {
                        let Some(attr) = name.strip_prefix("multiplier@") else {
                            continue;
                        };
                        name = attr;
                    }
                    if key == "global_buff_layer"
                        && !matches!(name, "atk" | "def" | "max_hp" | "attack_speed")
                    {
                        continue;
                    }
                    let Some(field) = attribute(name, mul, enemy) else {
                        if !name.starts_with("selector.")
                            && !matches!(name, "buff" | "profession" | "cnt")
                        {
                            unknown.insert(name);
                        }
                        continue;
                    };
                    let n = if mul { factor(n) } else { n };
                    if enemy {
                        board.enemies(&mut buffs, field, n)?;
                    } else {
                        apply(&mut buffs, field, n, profession, limit);
                    }
                }
            }
            "char_skill_cost_mul" => {
                if let Some(n) = board.number("scale") {
                    apply(&mut buffs, "spCostScale", n, profession, usize::MAX);
                }
            }
            "global_buff_stack" => {
                let jobs = board
                    .string("key")
                    .strip_prefix("modify_sp[")
                    .and_then(|s| s.strip_suffix(']'));
                if let (Some(jobs), Some(n)) = (jobs, board.number("sp")) {
                    let jobs = if parts(jobs).any(|s| s.eq_ignore_ascii_case("born")) {
                        ""
                    } else {
                        jobs
                    };
                    apply(&mut buffs, "initialSpAdd", n, jobs, usize::MAX);
                } else {
                    unknown.insert(key);
                }
            }
            "global_buff_normal" | "global_buff_with_condition" | "global_buff_stack_base_one" => {
                let effect = board.string("key");
                if effect == "heal_scale" {
                    if let Some(n) = board.number("heal_scale") {
                        apply(
                            &mut buffs,
                            "atkScale",
                            if n >= 1.0 { n } else { 1.0 + n },
                            "MEDIC",
                            usize::MAX,
                        );
                    }
                    unknown.insert(effect);
                } else if let Some(enemy) = effect.strip_prefix("enemy_") {
                    let raw = enemy.split('[').next().unwrap_or_default();
                    let attr = raw
                        .strip_suffix("_down")
                        .or_else(|| raw.strip_suffix("_up"));
                    if let Some((name, field)) =
                        attr.and_then(|s| attribute(s, true, true).map(|f| (s, f)))
                    {
                        if let Some(n) = board.number(name).or_else(|| board.number("damage_scale"))
                        {
                            board.enemies(&mut buffs, field, factor(n))?;
                        }
                    } else if raw == "damage_scale" {
                        if let Some(n) = board.number("damage_scale") {
                            board.enemies(&mut buffs, "atkScale", factor(n))?;
                        }
                        unknown.insert(effect);
                    } else {
                        unknown.insert(effect);
                    }
                } else {
                    unknown.insert(key);
                }
            }
            "level_char_limit_add" => {
                let extra = board.number("value").unwrap_or_default().round().max(0.0) as i64;
                buffs["maxDeployBonus"] = json!(num(&buffs["maxDeployBonus"]) + extra);
            }
            _ => {
                let (field, first, second) = match key {
                    "level_life_point_add" => ("lifePointAdd", "value", "count"),
                    "level_life_point_modify_scale" => ("lifePointScale", "value", "scale"),
                    "level_init_cost_add" => ("initialCostAdd", "value", "count"),
                    "level_max_cost_add" => ("maxCostAdd", "max_cost", "value"),
                    "level_cost_increase_time_mul" => ("costIncreaseTimeScale", "scale", "value"),
                    _ => {
                        unknown.insert(key);
                        continue;
                    }
                };
                if let Some(n) = board.number(first).or_else(|| board.number(second)) {
                    combine(
                        &mut buffs,
                        field,
                        if field.ends_with("Scale") {
                            factor(n)
                        } else {
                            n
                        },
                    );
                }
            }
        }
    }
    Ok((buffs, unknown))
}
