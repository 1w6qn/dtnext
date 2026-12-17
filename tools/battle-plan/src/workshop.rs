//! Post-search review and single-step edits. Never mutate the source plan.
use super::{Solved, board_map, load_plan, micros, write_new};
use crate::{Catalog, End, FPS, Facing, Plan, Stage, World, flow::Budget};
use anyhow::{Context, Result, bail, ensure};
use clap::Args;
use serde_json::{Value, json};
use std::{path::PathBuf, time::Instant};

#[derive(Args)]
pub(super) struct Edit {
    #[arg(long)]
    plan: PathBuf,
    /// 第几次部署，从 1 开始（不计已锁定的开局）
    #[arg(long, required_unless_present = "skill", conflicts_with = "skill")]
    deploy: Option<usize>,
    /// 第几次开技，从 1 开始（不计已锁定的开局）
    #[arg(long)]
    skill: Option<usize>,
    #[arg(long, requires_all = ["deploy", "col"])]
    row: Option<i16>,
    #[arg(long, requires_all = ["deploy", "row"])]
    col: Option<i16>,
    #[arg(long, requires = "deploy", value_parser = ["right", "up", "left", "down"])]
    facing: Option<String>,
    /// 替换这一名干员，同时把后续属于他的开技交给新干员复验
    #[arg(long, requires = "deploy")]
    operator: Option<String>,
    #[arg(long)]
    tick: Option<u32>,
    /// 仅新建文件，原报告保持不变
    #[arg(long)]
    out: Option<PathBuf>,
}

fn explain(err: anyhow::Error) -> anyhow::Error {
    let tip = match err.to_string().as_str() {
        "insufficient_dp" => "部署时费用不足，延后部署或换低费干员",
        "illegal_tile" | "invalid_deployment_coordinates" => "此格不可部署、已占用或与干员站位不符",
        "operator_reused_or_disabled" => "干员已上场或被禁用",
        "unknown_or_ineligible_operator" => "干员不在所选档或不符合关卡限制",
        "deployment_limit" => "没有空余部署位，调整前序步骤",
        "conflicting_actions" => "同一帧已有动作，前后错开一帧",
        "non_monotonic_skill" | "non_monotonic_action" => "动作不能跨过已锁定开局或与另一动作同帧",
        "skill_operator_not_deployed" => "干员尚未部署，不能开技能",
        "unplayed_action" => "改动后战斗提前结束，末尾动作无法执行",
        _ => "改动无法完整复演，原方案保留",
    };
    err.context(tip)
}

impl Edit {
    pub(super) fn apply(self, c: &Catalog) -> Result<Solved> {
        let started = Instant::now();
        let b = Budget::unlimited();
        let old = load_plan(&self.plan)?;
        let s = c.verify(&old, &b)?;
        let mut actions = old.actions.clone();
        let mut skills = old.skills.clone();
        if let Some(n) = self.deploy {
            let index = n.checked_sub(1).context("部署从 1 开始")?;
            let action = actions.get_mut(index).context("没有这次部署")?;
            if let (Some(row), Some(col)) = (self.row, self.col) {
                (action.row, action.col) = (row, col);
            }
            if let Some(facing) = self.facing {
                action.facing = match facing.as_str() {
                    "right" => Facing::Right,
                    "up" => Facing::Up,
                    "left" => Facing::Left,
                    "down" => Facing::Down,
                    _ => bail!("仅支持上、下、左、右"),
                };
            }
            if let Some(id) = self.operator {
                for skill in &mut skills {
                    if skill.operator == action.operator {
                        skill.operator.clone_from(&id);
                    }
                }
                action.operator = id;
            }
            if let Some(tick) = self.tick {
                action.tick = tick;
            }
        } else {
            let index = self
                .skill
                .and_then(|n| n.checked_sub(1))
                .context("开技从 1 开始")?;
            skills.get_mut(index).context("没有这次开技")?.tick =
                self.tick.context("请选择开技时间")?;
        }
        actions.sort_by_key(|a| a.tick);
        skills.sort_by_key(|k| k.tick);
        ensure!(
            actions != old.actions || skills != old.skills,
            "这一步没有变化"
        );
        let mut world = World::observe(&s, &old.observation, &b)?;
        let outcome = world.replay(&s, &actions, &skills, &b).map_err(explain)?;
        let mut result = Solved::empty(c.stage(&old.identity.stage)?);
        result.quality = Some(match outcome.end {
            End::Perfect => "perfect",
            End::Cleared => "cleared",
            _ => "partial",
        });
        result.model_clear = matches!(outcome.end, End::Perfect | End::Cleared);
        let plan = Plan::create(&s, &old.observation, actions, skills, outcome)?;
        plan.check(&s, &b)?;
        result.map = board_map(&s.board);
        result.max_base = s.max_base;
        result.maxed = c.roster().maxed;
        result.warnings = s.warnings.iter().cloned().collect();
        result.stop = "edited";
        result.use_plan(&s, plan);
        result.elapsed_us = micros(started.elapsed());
        review(&s, &mut result)?;
        if let Some(path) = self.out {
            write_new(&path, &result)?;
        }
        Ok(result)
    }
}

/// Review is intentionally separate from the timed candidate search. A loss on
/// the leaking frame cannot be sampled by checkpoint() because the run ended.
pub(super) fn review(s: &Stage, result: &mut Solved) -> Result<()> {
    let started = Instant::now();
    let b = Budget::unlimited();
    let plan = result.plan.as_ref().context("尚无可复盘的方案")?;
    ensure!(plan.identity == s.identity, "复盘版本、关卡或阵容不符");
    let mut world = World::observe(s, &plan.observation, &b)?;
    let mut trace = crate::sim::Review::default();
    for action in &plan.actions {
        for shift in [0, 1, 30] {
            if let Some(t) = action.tick.checked_sub(shift)
                && t > plan.observation.tick
            {
                trace.dp.insert(t, None);
            }
        }
    }
    world.review = Some(Box::new(trace));
    let end = world.replay(s, &plan.actions, &plan.skills, &b)?;
    ensure!(end == plan.outcome, "复盘结果不一致");
    let trace = world.review.context("缺少部署费用记录")?;
    ensure!(trace.occupied.len() == result.guide.len(), "部署记录不符");
    for (row, action) in result.guide.iter_mut().zip(&plan.actions) {
        let t = action.tick;
        row["available_dp"] = json!(
            trace
                .dp
                .get(&t)
                .copied()
                .flatten()
                .context("部署费用记录不符")?
        );
        row["occupied"] = json!(trace.occupied.get(&t).context("部署占位记录不符")?);
        for shift in [1, 30] {
            if let Some(frame) = t.checked_sub(shift)
                && let Some(Some(dp)) = trace.dp.get(&frame)
            {
                row["earlier_dp"][shift.to_string()] = json!(dp);
            }
        }
    }
    let members:Vec<_>=plan.observation.committed.iter().chain(&plan.actions).filter_map(|action|{
        let op=s.ops.iter().find(|op|op.member.id==action.operator)?;
        Some(json!({"id":op.member.id, "name":op.name, "phase":op.member.phase, "level":op.member.level,"cost":op.cost}))
    }).collect();
    let leak = match (end.first_leak, world.leak_resources) {
        (Some(i), Some((dp, slots, cell))) => {
            let reserve = s
                .ops
                .iter()
                .filter(|op| {
                    !plan.observation.disabled.contains(&op.member.id)
                        && !plan
                            .observation
                            .committed
                            .iter()
                            .chain(&plan.actions)
                            .any(|a| a.tick < i.tick && a.operator == op.member.id)
                })
                .map(|op| op.cost)
                .min();
            let advice = if end.first_death.is_some_and(|loss| loss.tick < i.tick) {
                "先看首个倒地，提前治疗或调整承伤顺序"
            } else if slots == 0 {
                "部署位已满，先把现有输出或阻挡移向漏线"
            } else if reserve.is_none() {
                "已无可增派的干员，优先调整漏线附近干员的朝向或提前开技"
            } else if reserve.is_some_and(|cost| cost > dp) {
                "费用不足以增援，尝试降低前几步部署费用或提前回费"
            } else {
                "有费用和空位，试着把低费拦截或开技提前到漏敌之前"
            };
            let goal = (cell != crate::map::HIDDEN).then(|| s.board.rc(cell));
            json!({"tick":i.tick,"seconds":f64::from(i.tick)/f64::from(FPS),"goal":goal,
                "dp":dp,"slots":slots,"hp":i.hp,"spawn":i.index,"advice":advice})
        }
        (None, None) => Value::Null,
        _ => bail!("漏敌事件与资源记录不符"),
    };
    let mut alternatives: Vec<_> = s
        .ops
        .iter()
        .filter(|op| {
            !plan.observation.disabled.contains(&op.member.id)
                && !plan
                    .observation
                    .committed
                    .iter()
                    .chain(&plan.actions)
                    .any(|a| a.operator == op.member.id)
        })
        .collect();
    alternatives.sort_by(|a, b| (a.cost, &a.member.id).cmp(&(b.cost, &b.member.id)));
    let choices: Vec<_> = alternatives
        .into_iter()
        .map(|op| {
            json!({"id":op.member.id,"name":op.name,"tile":op.tile,"cost":op.cost,
            "phase":op.member.phase,"level":op.member.level})
        })
        .collect();
    result.review = Some(
        json!({"first_leak":leak,"alternatives":choices,"members":members,
        "elapsed_us":micros(started.elapsed()),"client_verified":false}),
    );
    Ok(())
}
