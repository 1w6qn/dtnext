use anyhow::{ensure, Context, Result};
use dtnext_data::Package;
use dtnext_rules_core::{character, gamedata, item};
use dtnext_state::{PlayerState, WalletCurrency};
use serde_json::Value;

mod rogue;

const MAX_COUNT: i64 = i32::MAX as i64;

// 已有字段只在本次变更时校验，保留老存档中与编辑无关的值和扩展字段。
fn check_shape(path: &str, old: &Value, new: &Value, schema: &Value) -> Result<()> {
    ensure!(crate::save_repair::compatible(new, schema), "{path} 的数据类型不正确");
    if let Some(fields) = schema.as_object() {
        for (name, field) in fields {
            if old.get(name) != new.get(name) {
                check_shape(&format!("{path}.{name}"), &old[name], &new[name], field)?;
            }
        }
    }
    Ok(())
}

fn integer(old: &Value, new: &Value, field: &str, min: i64, max: i64) -> Result<()> {
    if old.get(field) != new.get(field) {
        ensure!(new[field].as_i64().is_some_and(|n| (min..=max).contains(&n)),
            "{field} 必须是 {min} 到 {max} 的整数");
    }
    Ok(())
}

fn skills(old: &Value, new: &Value) -> Result<()> {
    if old.get("skills") == new.get("skills") {
        return Ok(());
    }
    let rows = new["skills"].as_array().context("skills 必须是数组")?;
    for (index, skill) in rows.iter().enumerate() {
        let previous = &old["skills"][index];
        if previous == skill { continue; }
        ensure!(skill["skillId"].as_str().is_some_and(|id| !id.is_empty()), "技能缺少 skillId");
        integer(previous, skill, "specializeLevel", 0, 3)?;
        integer(previous, skill, "unlock", 0, 1)?;
    }
    Ok(())
}

fn operator(package: Option<&Package>, old: &Value, new: &Value) -> Result<()> {
    let id = new["charId"].as_str().filter(|id| !id.is_empty()).context("干员缺少 charId")?;
    let record = package.and_then(|p| p.record(character::CHARACTER_TABLE, character::CHARS_CONTAINER, id));
    let phases = record.as_ref().and_then(|r| r.list("Phases"));
    let max_phase = phases.as_ref().map(|list| list.len() as i64 - 1).unwrap_or(2);
    let max_level = phases.and_then(|list| list.table(new["evolvePhase"].as_u64()? as usize)?.i64("MaxLevel"));
    let potential = record.as_ref().and_then(character::max_potential_rank);
    let main_skill = record.as_ref().and_then(|r| r.list("AllSkillLvlup")).map(|list| list.len() as i64 + 1);
    integer(old, new, "evolvePhase", 0, max_phase)?;
    if old["evolvePhase"] != new["evolvePhase"] || old["level"] != new["level"] {
        let max = max_level.unwrap_or(MAX_COUNT);
        ensure!(new["level"].as_i64().is_some_and(|n| (1..=max).contains(&n)),
            "该精英阶段的干员等级必须在 1 到 {max} 之间");
    }
    integer(old, new, "potentialRank", 0, potential.unwrap_or(5))?;
    integer(old, new, "mainSkillLvl", 1, main_skill.unwrap_or(7))?;
    integer(old, new, "exp", 0, MAX_COUNT)?;
    skills(old, new)?;
    if old.get("tmpl") != new.get("tmpl") && !new["tmpl"].is_null() {
        for (id, template) in new["tmpl"].as_object().context("tmpl 必须是对象")? {
            ensure!(template.is_object(), "干员模板 {id} 必须是对象");
            skills(&old["tmpl"][id], template)?;
        }
    }
    Ok(())
}

pub fn validate(
    package: Option<&Package>, player: &mut PlayerState, now: i64,
    uid: &str, key: &str, old: &Value, new: &Value,
) -> Result<()> {
    let fields = new.as_object().context("存档分区必须是 JSON 对象")?;
    PlayerState::validate_restored_partition(key, new).context("背包数量和货币余额必须是整数")?;
    if let Some(schema) = crate::save_repair::schema().get(key) {
        check_shape(key, old, new, schema)?;
    }
    match key {
        "rlv2" => rogue::validate(package, player, now, old, new)?,
        "autochessPerm" => anyhow::bail!("请通过卫戍协议专用入口修改赛季和暂停回合"),
        "status" => {
            ensure!(new["uid"].as_str() == Some(uid), "不能更改玩家 UID");
            let max = package.and_then(|p| gamedata::player_levels(p).as_ref().as_ref().map(|v| v.max()));
            integer(old, new, "level", 1, max.unwrap_or(MAX_COUNT))?;
            integer(old, new, "maxAp", 1, MAX_COUNT)?;
            integer(old, new, "exp", 0, MAX_COUNT)?;
            for currency in WalletCurrency::ALL {
                integer(old, new, currency.status_field(), 0, MAX_COUNT)?;
            }
        }
        "inventory" => {
            for (id, count) in fields {
                if old.get(id) == Some(count) { continue; }
                ensure!(!id.trim().is_empty() && !id.chars().any(char::is_control), "物品 ID 无效");
                if let (None, Some(package)) = (old.get(id), package) {
                    let (kind, name) = item::item_meta(package, id)
                        .map_err(|_| anyhow::anyhow!("当前资源中没有物品 {id}"))?;
                    ensure!(item::status_currency(&kind).is_none(), "{name} 请在基础状态中修改");
                    ensure!(!item::is_consumable_type(&kind), "{name} 请在 consumable 分区中修改");
                }
                integer(old, new, id, 0, MAX_COUNT)?;
            }
        }
        "troop" => {
            for (inst, row) in new["chars"].as_object().context("chars 必须是对象")? {
                if old["chars"].get(inst) == Some(row) { continue; }
                ensure!(inst.parse::<i64>().is_ok_and(|n| n > 0), "干员实例 ID 无效");
                operator(package, &old["chars"][inst], row).with_context(|| format!("干员 {inst}"))?;
            }
        }
        "dungeon" => {
            for (id, row) in new["stages"].as_object().context("stages 必须是对象")? {
                let previous = &old["stages"][id];
                if previous == row { continue; }
                ensure!(!id.is_empty() && row.is_object(), "关卡 {id} 必须是对象");
                if previous.get("stageId") != row.get("stageId") {
                    ensure!(row["stageId"].as_str() == Some(id), "关卡 {id} 的 stageId 不匹配");
                }
                integer(previous, row, "state", 0, 3)?;
                integer(previous, row, "hasBattleReplay", 0, 1)?;
                for field in ["startTimes", "practiceTimes", "completeTimes", "noCostCnt"] {
                    integer(previous, row, field, 0, MAX_COUNT)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}
