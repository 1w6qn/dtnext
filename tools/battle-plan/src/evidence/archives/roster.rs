use crate::{
    Catalog, OperatorPool,
    roster::{Member, Module, Roster, equivalent_points},
};
use anyhow::{Context, Result, ensure};
use dtnext_data::Package;
use dtnext_rules_core::equipment;
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn number<T: TryFrom<u64>>(unit: &Value, key: &str) -> Result<T> {
    unit[key]
        .as_u64()
        .and_then(|n| T::try_from(n).ok())
        .with_context(|| format!("缺少或无法表示 {key}"))
}

fn module(pkg: &Package, unit: &Value, id: &str) -> Result<(Option<Module>, Option<u32>)> {
    let level: u8 = number(unit, "module_level")?;
    if level == 0 && unit["module"].is_null() {
        return Ok((None, None));
    }
    let key = unit["module"].as_str().context("缺少模组标识")?;
    let (info, entry) = equipment::lookup(pkg, key).context("模组不在当前内容包中")?;
    ensure!(info.template_id == id, "模组与干员职业不符");
    let selection = Module {
        id: key.into(),
        level,
    };
    let required = if selection.advanced(pkg)? {
        let rank = level.to_string();
        Some(
            entry
                .records("UnlockFavors")
                .find(|r| r.str("Key") == Some(rank.as_str()))
                .and_then(|r| r.i64("Value"))
                .and_then(|n| u32::try_from(n).ok())
                .context("缺少模组等级的信赖要求")?,
        )
    } else {
        None
    };
    Ok((Some(selection), required))
}

fn member(pkg: &Package, unit: &Value) -> Result<(Member, Value)> {
    let id = unit["char_id"].as_str().context("干员标识未绑定")?;
    let entry = pkg.character_or_patch(id).context("内容包中没有该干员")?;
    let index = unit["skill_index"].as_i64().context("缺少技能索引")?;
    let rank: u8 = number(unit, "skill_level")?;
    let skill = if index == -1 && rank == 0 && unit["skill_id"].is_null() {
        None
    } else {
        ensure!(
            (0..=2).contains(&index) && (1..=10).contains(&rank),
            "技能索引或等级无效"
        );
        let key = unit["skill_id"].as_str().context("没有提供所选技能标识")?;
        let binding = entry
            .records("Skills")
            .nth(index as usize)
            .and_then(|r| r.str("SkillId"));
        ensure!(binding == Some(key), "技能索引与当前内容包的技能标识不符");
        Some(index as u8 + 1)
    };
    let (module, required) = module(pkg, unit, id)?;
    let phase = unit["favor_battle_phase"]
        .as_i64()
        .context("缺少信赖战斗档位")?;
    let points = equivalent_points(pkg, phase, required)?;
    let member = Member {
        id: id.into(),
        phase: number(unit, "phase")?,
        level: number(unit, "level")?,
        skill_level: Some(rank),
        skill,
        potential_rank: Some(number(unit, "potential_rank")?),
        module,
        favor_points: Some(points),
    };
    let evidence = json!({"id":id,"binding":unit["binding"],"skill_id":unit["skill_id"],
        "skill_index":index,"skill":skill,"favor_battle_phase":phase,"module_required_points":required,
        "equivalent_favor_points":points,"original_favor_points_known":false});
    Ok((member, evidence))
}

pub(super) fn extract(
    c: &Catalog,
    squad: &[Value],
    gaps: &mut Vec<String>,
) -> (Value, Value, Option<OperatorPool>) {
    let mut members = Vec::new();
    let mut bindings = Vec::new();
    let mut ids = BTreeSet::new();
    for (index, unit) in squad.iter().enumerate() {
        match member(&c.pkg, unit) {
            Ok((m, evidence)) if ids.insert(m.id.clone()) => {
                members.push(m);
                bindings.push(evidence);
            }
            Ok(_) => gaps.push(format!("阵容第 {} 位干员重复", index + 1)),
            Err(e) => gaps.push(format!("阵容第 {} 位无法映射：{e}", index + 1)),
        }
    }
    if squad.is_empty() || members.len() != squad.len() {
        gaps.push("无法生成完整阵容，未用其他干员或默认练度替代".into());
        return (
            Value::Null,
            json!({"bindings":bindings,"status":"incomplete"}),
            None,
        );
    }
    let roster = json!({"operators":members});
    let (model, pool) = match OperatorPool::load(&c.pkg, Roster::Selected(members)) {
        Ok(pool) => {
            if !pool.omitted.is_empty() {
                gaps.push("模拟器暂不支持部分编队干员，保留原阵容供核查".into());
            }
            let modeled = pool
                .ops
                .iter()
                .map(|o| json!({"id":o.member.id,"gaps":o.gaps}))
                .collect::<Vec<_>>();
            (
                json!({"bindings":bindings,"status":if pool.omitted.is_empty() {"loaded"} else {"partial"},
                "roster_hash":pool.hash,"omitted":pool.omitted,"modeled":modeled}),
                Some(pool),
            )
        }
        Err(e) => {
            gaps.push(format!("当前模型不能加载这份阵容：{e:#}"));
            (json!({"bindings":bindings,"status":"unavailable"}), None)
        }
    };
    (roster, model, pool)
}
