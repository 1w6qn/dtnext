use super::*;

const MEMBERS: &[&str] = &["rlv2", "current", "troop", "chars"];
fn skill_cap(def: Record<'_>) -> i64 {
    def.list("AllSkillLvlup").map_or(1, |v| v.len() as i64 + 1)
}
fn owner(s: &mut PlayerState, id: &str) -> Option<String> {
    s.find_map_str_field(&["troop", "chars"], "charId", |key, v| {
        (v == id).then(|| key.to_owned())
    })
}
pub(super) fn catalog(s: &mut PlayerState, p: &Package) -> Value {
    let mut data = json!({});
    for id in p.keys(CHARACTER_TABLE, CHARS_CONTAINER).unwrap_or_default() {
        let Some(row) = p.record(CHARACTER_TABLE, CHARS_CONTAINER, &id) else {
            continue;
        };
        if !id.starts_with("char_") || row.bool("IsNotObtainable") == Some(true) {
            continue;
        }
        let Some(phase) = row.list("Phases").and_then(|v| v.len().checked_sub(1)) else {
            continue;
        };
        let mut skills = json!({});
        for (key, _) in official_skills(p, &id) {
            let name = p
                .record("skill_table", "Skills", &key)
                .and_then(|r| r.list("Levels"))
                .and_then(|l| l.table(0))
                .and_then(|r| r.nonempty_str("Name"));
            skills[&key] = json!(name.unwrap_or(&key));
        }
        data[&id] = json!({"name":row.str("Name"),"phase":phase,"owned":owner(s,&id).is_some(),"skills":skills,"skillCap":skill_cap(row)});
    }
    data
}

fn add(s: &mut PlayerState, p: &Package, a: &Value) -> RuleResult {
    let id = a.field_str("charId").or_bad_request("请选择干员")?;
    RuleError::reject_if(
        s.find_map_str_field(MEMBERS, "charId", |_, v| (v == id).then_some(()))
            .is_some(),
        "干员已在本局队伍中",
    )?;
    let inst = (s
        .object_keys(MEMBERS)
        .unwrap_or_default()
        .iter()
        .filter_map(|v| v.parse::<i64>().ok())
        .max()
        .unwrap_or_default()
        + 1)
    .to_string();
    let mut unit = match a.field_str("source") {
        Some("owned") => {
            let key = owner(s, id).or_bad_request("账号未持有该干员")?;
            let base = s
                .get(&["troop", "chars", &key])
                .or_internal("账号干员缺失")?;
            ext_set(s, &["rlv2", "run", "origins", &inst], json!({"owner":key}))?;
            recruit::profile(
                p,
                &base,
                base.field_str("currentTmpl"),
                base["evolvePhase"] == 2,
            )?
        }
        Some("preset") => recruit::guest(p, id, "FREE")?,
        _ => return Err(RuleError::bad_request("未知干员来源")),
    };
    unit["instId"] = json!(inst);
    s.set_value(&["rlv2", "current", "troop", "chars", &inst], unit)?;
    Ok(())
}
pub(super) fn apply(s: &mut PlayerState, p: &Package, a: &Value, op: &str) -> RuleResult {
    if op == "add" {
        return add(s, p, a);
    }
    let inst = a.field_str("inst").or_bad_request("未选择队员")?;
    let path = ["rlv2", "current", "troop", "chars", inst];
    let mut unit = s.get(&path).or_bad_request("队员已不在本局")?;
    let id = unit
        .field_str("charId")
        .or_internal("队员没有干员编号")?
        .to_owned();
    let template = unit
        .field_str("currentTmpl")
        .filter(|v| !v.is_empty())
        .unwrap_or(&id)
        .to_owned();
    let def = p
        .record(CHARACTER_TABLE, CHARS_CONTAINER, &template)
        .or_else(|| p.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, &template))
        .or_internal("缺少干员配置")?;
    let cap = skill_cap(def);
    let value = a.field_i64("value").unwrap_or_default();
    let index = a.field_i64("index").unwrap_or_default() as usize;
    let skill_level = unit["mainSkillLvl"].i64_or_zero();
    let phase = unit["evolvePhase"].i64_or_zero();
    if op == "remove" {
        for path in [
            &["rlv2", "current", "troop", "expedition"][..],
            &["rlv2", "current", "module", "fragment", "troopCarry"][..],
        ] {
            RuleError::reject_if(
                s.get(path)
                    .is_some_and(|v| v.array_items().any(|i| i == inst || i.to_string() == inst)),
                "请先结束派遣或取消携带",
            )?;
        }
        s.remove_value_with_delta(&path)?;
        ext_remove(s, &["rlv2", "run", "origins", inst])?;
        return Ok(());
    }
    let profile = if unit["tmpl"].get(&template).is_some() {
        &mut unit["tmpl"][&template]
    } else {
        &mut unit
    };
    match op {
        "skill" | "mastery" => {
            let skill = profile["skills"].get(index).or_bad_request("技能不存在")?;
            RuleError::reject_if(
                skill["unlock"] != 1 && skill["unlock"] != true,
                "技能未解锁",
            )?;
            if op == "skill" {
                profile["defaultSkillIndex"] = json!(index);
            } else {
                RuleError::reject_if(
                    phase != 2 || skill_level != cap || !(0..=3).contains(&value),
                    "技能尚不可专精",
                )?;
                profile["skills"][index]["specializeLevel"] = json!(value);
            }
        }
        "level" => {
            RuleError::reject_if(!(1..=cap).contains(&value), "技能等级超出上限")?;
            if value < cap {
                for skill in profile["skills"].as_array_mut().into_iter().flatten() {
                    skill["specializeLevel"] = json!(0);
                }
            }
            unit["mainSkillLvl"] = json!(value);
        }
        "phase" => {
            let level = def
                .list("Phases")
                .and_then(|l| l.table(value as usize))
                .and_then(|r| r.i64("MaxLevel"))
                .or_bad_request("干员没有该精英阶段")?;
            for (i, skill) in profile["skills"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let required = def
                    .list("Skills")
                    .and_then(|l| l.table(i))
                    .and_then(|r| r.table("UnlockCond"))
                    .map_or(i as i64, |v| v.i64_or_zero("Phase"));
                skill["unlock"] = json!(i64::from(value >= required));
                if value < 2 {
                    skill["specializeLevel"] = json!(0);
                }
            }
            if value < 2 {
                profile["currentEquip"] = Value::Null;
            }
            profile["defaultSkillIndex"] = json!(0);
            unit["level"] = json!(level);
            unit["exp"] = json!(0);
            unit["evolvePhase"] = json!(value);
            unit["upgradePhase"] = json!(i64::from(value == 2));
            unit["upgradeLimited"] = json!(false);
        }
        _ => return Err(RuleError::bad_request("不支持的队员操作")),
    }
    // 管理面修改只属于本局，后续同步不应覆盖为账号练度。
    ext_set(
        s,
        &["rlv2", "run", "origins", inst],
        json!({"snapshot":unit}),
    )?;
    s.set_value(&path, unit)?;
    Ok(())
}
