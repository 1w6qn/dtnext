use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::{Names, array, require_maa_retreats, text};
use crate::report_action::{ActionKind, Direction, ReportAction, stage_card_name};

const ROLES: &[&str] = &[
    "CASTER", "MEDIC", "PIONEER", "SNIPER", "SPECIAL", "SUPPORT", "TANK", "WARRIOR",
];

fn character_info(
    names: &Names,
    id: &str,
    fallback: Option<&str>,
) -> Result<(String, Option<String>)> {
    let entry = names.get(id);
    let name = entry
        .and_then(|row| row.as_str().or_else(|| row["name"].as_str()))
        .filter(|s| !s.is_empty())
        .or(fallback)
        .filter(|s| !s.trim().is_empty() && *s != id)
        .with_context(|| format!("缺少 {id} 在 MAA 中使用的卡牌名称"))?;
    let role = entry
        .and_then(|row| row["profession"].as_str())
        .filter(|role| ROLES.contains(role))
        .map(str::to_lowercase);
    Ok((name.into(), role))
}

fn location(action: &Value, height: i64) -> Result<Value> {
    let row = action["row"].as_i64().context("缺少地图行坐标")?;
    let col = action["col"].as_i64().context("缺少地图列坐标")?;
    ensure!(
        (0..height).contains(&row) && (0..=255).contains(&col),
        "部署或操作的地图坐标无效：row={row}, col={col}, height={height}"
    );
    Ok(json!([col, height - 1 - row]))
}

pub(super) fn render(
    report: &Value,
    actions: &[Value],
    names: &Names,
    height: i64,
) -> Result<Value> {
    require_maa_retreats(report)?;
    ensure!(
        (1..=256).contains(&height),
        "MAA 导出需要关卡的实际地图高度"
    );
    let stage_id = text(report, "stageId")?;
    let mut roles_by_name: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for row in names.values() {
        if let (Some(name), Some(role)) = (row["name"].as_str(), row["profession"].as_str()) {
            if ROLES.contains(&role) {
                roles_by_name.entry(name).or_default().insert(role);
            }
        }
    }
    let squad = array(report, "squad")?;
    let mut members = Vec::new();
    let mut ids = BTreeSet::new();
    for member in squad {
        let id = text(member, "charId")?;
        ensure!(ids.insert(id), "编队中重复出现 {id}");
        let form = member["tmplId"].as_str().filter(|s| !s.is_empty());
        let (name, role) = character_info(names, form.unwrap_or(id), member["name"].as_str())?;
        let skill = if member["skillIndex"].is_null() {
            None
        } else {
            Some(
                member["skillIndex"]
                    .as_i64()
                    .filter(|index| (-1..=2).contains(index))
                    .with_context(|| format!("{name} 的技能槽无法转换为 MAA 技能序号"))?,
            )
        };
        ensure!(
            !matches!(skill, None | Some(-1))
                || member["skillId"].as_str().is_none_or(|s| s.is_empty()),
            "{name} 的技能缺少技能槽"
        );
        let mut oper = json!({"name":name,"skill":skill.map_or(0,|index| index+1),"skill_usage":0});
        if form.is_some()
            || member["hasAlternateForms"] == true
            || roles_by_name
                .get(name.as_str())
                .is_some_and(|roles| roles.len() > 1)
        {
            oper["role"] = role.context("需要角色表职业以指定干员形态")?.into();
        }
        let mut requirements = serde_json::Map::new();
        for (src, dst) in [("phase", "elite"), ("level", "level")] {
            if !member[src].is_null() {
                requirements.insert(dst.into(), member[src].clone());
            }
        }
        if !requirements.is_empty() {
            oper["requirements"] = requirements.into();
        }
        members.push((id, oper));
    }
    let mut counts = BTreeMap::new();
    for (_, oper) in &members {
        *counts.entry(text(oper, "name")?).or_insert(0) += 1;
    }
    let mut groups = Vec::new();
    let mut opers = Vec::new();
    let mut targets = BTreeMap::new();
    let mut selectors = BTreeSet::new();
    for (id, oper) in &members {
        let name = text(oper, "name")?;
        if counts[name] == 1 {
            opers.push(oper.clone());
            targets.insert(*id, name.to_owned());
        } else {
            let role = text(oper, "role").context("MAA 无法用名称和职业区分编队中的同名干员")?;
            ensure!(
                selectors.insert((name, role)),
                "MAA 无法用名称和职业区分编队中的多个{name}"
            );
            let alias = format!("{name} ({role})");
            groups.push(json!({"name":alias,"opers":[oper]}));
            targets.insert(*id, alias);
        }
    }
    let mut steps = vec![json!({"type":"ResetStopwatch"})];
    let mut card_sources: BTreeMap<String, Value> = BTreeMap::new();
    let mut previous = 0.0;
    for raw in actions {
        let action = ReportAction::read(raw);
        ensure!(
            action.at >= previous && action.at <= 2_147_483.647,
            "MAA 操作时间无效或顺序颠倒"
        );
        previous = action.at;
        let id = text(raw, "charId")?;
        let mut step = json!({"elapsed_time":(action.at*1000.0).round_ties_even() as i64});
        if action.kind.is_deploy() {
            let target = if action.kind == ActionKind::Deploy {
                targets
                    .get(id)
                    .cloned()
                    .with_context(|| format!("部署引用了编队以外的干员 {id}"))?
            } else {
                let source = if action.kind == ActionKind::TokenDeploy {
                    let owner = text(raw, "ownerCharId")?;
                    ensure!(
                        ids.contains(owner) && !ids.contains(id),
                        "召唤物 {id} 缺少可核实的编队持有者"
                    );
                    json!(["tokenDeploy", id, owner])
                } else {
                    json!(["stageDeploy", id, raw["uniqueId"]])
                };
                let fallback = raw["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| stage_card_name(id));
                let (target, _) = character_info(names, id, fallback)?;
                ensure!(
                    !counts.contains_key(target.as_str())
                        && !targets.values().any(|value| value == &target),
                    "MAA 无法按卡牌名称区分多个{target}"
                );
                let prior = card_sources
                    .entry(target.clone())
                    .or_insert_with(|| source.clone());
                ensure!(*prior == source, "MAA 无法按卡牌名称区分多个{target}");
                target
            };
            step["type"] = "Deploy".into();
            step["name"] = target.into();
            step["location"] = location(raw, height)?;
            step["direction"] = Direction::from_report(&raw["direction"])
                .context("缺少可转换的部署朝向")?
                .maa_label()
                .into();
        } else if action.kind == ActionKind::TokenRetreat {
            ensure!(
                ids.contains(text(raw, "ownerCharId")?) && !ids.contains(id),
                "撤退的召唤物 {id} 缺少可核实的编队持有者"
            );
            step["type"] = "Retreat".into();
            step["location"] = location(raw, height)?;
        } else if matches!(action.kind, ActionKind::Skill | ActionKind::Retreat) {
            step["type"] = if action.kind == ActionKind::Skill {
                "Skill"
            } else {
                "Retreat"
            }
            .into();
            if let Some(target) = targets.get(id) {
                step["name"] = target.clone().into();
            } else if card_sources
                .values()
                .any(|source| source[0] == "tokenDeploy" && source[1] == id)
            {
                step["location"] = location(raw, height)?;
            } else {
                bail!("操作引用了编队和召唤物之外的单位 {id}");
            }
        } else {
            bail!("不支持导出 MAA 动作");
        }
        steps.push(step);
    }
    steps.push(json!({"type":"SkillDaemon"}));
    let code = report["code"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(stage_id);
    let title = [code, report["stageName"].as_str().unwrap_or_default()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut details = vec![
        "从开局保持一倍速。MAA 识别初始卡组后开始计时，按墙钟毫秒依次执行。".into(),
        "开局识别、暂停、设备性能和连续操作会影响游戏内落点。请使用求解时的技能练度、潜能、信赖和模组。".into(),
    ];
    for member in squad {
        let mut loadout = Vec::new();
        if member["skillLevel"].as_i64().is_some_and(|v| v != 0) {
            loadout.push(format!("技能等级 {}", member["skillLevel"]));
        }
        if let Some(rank) = member["potentialRank"].as_i64() {
            loadout.push(format!("潜能 {}", rank + 1));
        }
        if !member["favorPercent"].is_null() {
            loadout.push(format!("信赖 {}%", member["favorPercent"]));
        }
        if let Some(module) = member["uniequipId"].as_str().filter(|s| !s.is_empty()) {
            loadout.push(format!("模组 {module} 等级 {}", member["uniequipLevel"]));
        } else if member.get("uniequipId").is_some() {
            loadout.push("无模组".into());
        }
        if !loadout.is_empty() {
            details.push(format!(
                "{}　{}",
                targets[text(member, "charId")?],
                loadout.join("，")
            ));
        }
    }
    let mut result = json!({
        "stage_name":stage_id,
        "minimum_required":if members.iter().any(|(_,oper)| oper.get("role").is_some()) { "v6.17.0" } else { "v5.27.0" },
        "doc":{"title":title,"details":details.join("\n")},
        "opers":opers,"actions":steps,
    });
    if stage_id.ends_with("#f#") {
        result["difficulty"] = 2.into();
    }
    if !groups.is_empty() {
        result["groups"] = groups.into();
    }
    Ok(result)
}
