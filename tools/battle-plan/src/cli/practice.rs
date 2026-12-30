//! Seal only the actions checked by the local model. The bridge checks the
//! actual formation and verifies native logs; this module cannot claim either.
use crate::{Catalog, End, FPS, Plan, Stage, read_file};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::path::Path;

pub(super) fn seal(c: &Catalog, s: &Stage, plan: &Plan, path: &Path) -> Result<Value> {
    let obs = &plan.observation;
    let stage = c.stage(&plan.identity.stage)?;
    ensure!(
        !s.max_base
            && !c.roster().maxed
            && !stage.predefined
            && !s.fixed_roster
            && s.predeployed.is_empty()
            && stage.topic.is_none()
            && stage.mode.is_none()
            && matches!(stage.difficulty, 1 | 2)
            && plan.identity.context.is_empty()
            && plan.assessment.gaps.is_empty()
            && plan.identity.variant.is_none(),
        "演习仅接受自有阵容的普通或突袭单人方案"
    );
    ensure!(
        obs.history.is_empty()
            && !obs.has_current_correction()
            && obs.disabled.is_empty()
            && obs.blocked_tiles.is_empty(),
        "不能把修改过费用、生命、禁用项或地图的方案用于演习"
    );
    ensure!(
        plan.outcome.end.quality().is_complete(),
        "未通过模型，不能提交为演习候选"
    );
    let level = c
        .pkg
        .stage(&stage.id)
        .and_then(|row| row.str("LevelId"))
        .filter(|id| !id.is_empty())
        .context("当前版本未提供关卡标识")?;
    let bytes = read_file(path, 20 * 1024 * 1024)?;
    let v: Value =
        dtnext_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))?;
    let entries = crate::roster::owned_operators(&c.pkg, &v)?;
    let mut actions = Vec::new();
    let mut squad = Vec::new();
    for action in plan.deployments() {
        let id = &action.operator;
        let owned = entries
            .get(id.as_str())
            .with_context(|| format!("存档未持有 {id}"))?;
        let ch = owned.character;
        let inst_id = owned.instance.parse::<u32>().context("干员实例号无效")?;
        let m = &s.operator(id)?.member;
        let potential = m.potential_rank.context("缺少自有潜能，不能向游戏提交")?;
        ensure!(
            inst_id > 0
                && ch["potentialRank"] == potential
                && ch["level"] == m.level
                && ch["evolvePhase"] == m.phase,
            "干员 {id} 练度已变化"
        );
        let points = owned.favor_points.context("缺少干员信赖")?;
        ensure!(m.favor_points == Some(points), "干员 {id} 信赖已变化");
        let (percent, phase) = crate::roster::favor(&c.pkg, points)?;
        let (slot, skill, rank) = if let Some(slot) = m.skill {
            let index = usize::from(slot.checked_sub(1).context("技能索引无效")?);
            let row = owned
                .profile
                .skills()
                .and_then(|rows| rows.get(index))
                .with_context(|| format!("干员 {id} 缺少技能槽"))?;
            ensure!(
                (row["unlock"] == 1 || row["unlock"] == true)
                    && owned
                        .profile
                        .data
                        .get("defaultSkillIndex")
                        .and_then(Value::as_u64)
                        == Some(index as u64),
                "干员 {id} 未携带计划中选用的技能"
            );
            let skill = row["skillId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .context("缺少技能标识")?;
            let def = c
                .pkg
                .character_or_patch(id)
                .and_then(|entry| entry.records("Skills").nth(index))
                .and_then(|r| r.str("SkillId"));
            let rank = m.skill_level.context("缺少技能等级")?;
            ensure!(
                def == Some(skill)
                    && ch["mainSkillLvl"]
                        .as_u64()
                        .and_then(|n| n.checked_add(row["specializeLevel"].as_u64().unwrap_or(0)))
                        == Some(u64::from(rank)),
                "干员 {id} 技能与当前资源不符"
            );
            (index as i64, Some(skill), rank)
        } else {
            ensure!(
                owned.profile.skills().is_some_and(|rows| rows
                    .iter()
                    .all(|row| row["unlock"] == false || row["unlock"] == 0)),
                "干员 {id} 的已解锁技能未指定，请先在存档中选择"
            );
            (-1, None, 0)
        };
        ensure!(owned.module()? == m.module, "干员 {id} 模组已变更");
        let (module, level) = if let Some(m) = &m.module {
            if m.advanced(&c.pkg)? {
                (Some(m.id.as_str()), m.level)
            } else {
                (None, 0)
            }
        } else {
            (None, 0)
        };
        squad.push(json!({"instId":inst_id,"charId":id,"level":m.level,"phase":m.phase,
            "potentialRank":potential,"favorPercent":percent,"favorBattlePhase":phase,
            "skillIndex":slot,"skillId":skill,"skillLevel":rank,"uniequipId":module,"uniequipLevel":level}));
        actions.push((action.tick,json!({"type":"deploy","charId":id,
            "at":f64::from(action.tick)/f64::from(FPS),"row":action.row,"col":action.col,"direction":action.facing})));
    }
    for skill in plan.activations() {
        actions.push((
            skill.tick,
            json!({"type":"skill","charId":skill.operator,
            "at":f64::from(skill.tick)/f64::from(FPS)}),
        ));
    }
    ensure!(
        (1..=12).contains(&squad.len()) && actions.len() <= 128,
        "演习限 1–12 人、128 步"
    );
    actions.sort_by_key(|(tick, _)| *tick);
    let ordered: Vec<_> = actions.into_iter().map(|(_, action)| action).collect();
    let client = c
        .client_version
        .as_deref()
        .filter(|id| !id.is_empty())
        .context("缺少精确客户端版本")?;
    Ok(
        json!({"format":"dtnext-practice-v1","stageId":stage.id,"levelId":level,
        "difficulty":stage.difficulty,"maxLife":s.rules.hp,"clientVersion":client,
        "resVersion":c.version,"goal":if plan.outcome.end==End::Perfect{"perfect"}else{"clear"},
        "windowTicks":6,"squad":squad,"actions":ordered}),
    )
}
