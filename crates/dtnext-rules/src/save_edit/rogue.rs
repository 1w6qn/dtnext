use super::{integer, MAX_COUNT};
use crate::rlv2;
use anyhow::{ensure, Context, Result};
use dtnext_data::Package;
use dtnext_state::{PlayerState, EXT_PARTITION};
use serde_json::Value;

pub(super) fn validate(
    package: Option<&Package>, player: &mut PlayerState, now: i64, old: &Value, new: &Value,
) -> Result<()> {
    if old.get("current") != new.get("current") {
        ensure!(!player.contains(&[EXT_PARTITION, "rlv2", "battle"]), "请结束当前战斗后再修改本局探索");
        run(&old["current"], &new["current"])?;
    }
    if old.get("outer") != new.get("outer") {
        let themes = new["outer"].as_object().context("局外养成必须是对象")?;
        for (id, data) in themes {
            let before = &old["outer"][id];
            if before != data {
                theme(package, now, id, before, data).with_context(|| format!("主题 {id}"))?;
            }
        }
    }
    Ok(())
}

fn run(old: &Value, new: &Value) -> Result<()> {
    ensure!(old["game"]["theme"].as_str().is_some_and(|s| !s.is_empty())
        && old["game"]["theme"] == new["game"]["theme"] && old["game"]["start"] == new["game"]["start"],
        "不能创建或替换进行中的探索");
    ensure!(!old["record"]["brief"].is_object() && old["record"]["brief"] == new["record"]["brief"],
        "不能修改待结算的探索或结算记录");
    let before = &old["player"]["property"];
    let after = &new["player"]["property"];
    ensure!(after.is_object(), "缺少指挥属性");
    for key in ["gold", "shield", "exp"] {
        integer(before, after, key, 0, MAX_COUNT)?;
    }
    integer(before, after, "capacity", 1, MAX_COUNT)?;
    integer(before, after, "level", 1, after["maxLevel"].as_i64().unwrap_or(MAX_COUNT))?;
    if before["hp"] != after["hp"] {
        let hp = &after["hp"];
        let max = hp["max"].as_i64().context("缺少生命上限")?;
        ensure!((1..=MAX_COUNT).contains(&max) && hp["current"].as_i64().is_some_and(|n| (1..=max).contains(&n)),
            "生命必须大于零且不超过生命上限");
    }
    if before["population"] != after["population"] {
        let hope = &after["population"];
        let max = hope["max"].as_i64().context("缺少希望总额")?;
        ensure!((0..=MAX_COUNT).contains(&max) && hope["cost"].as_i64().is_some_and(|n| (0..=max).contains(&n)),
            "希望总额不能低于已用希望");
    }
    Ok(())
}

fn theme(package: Option<&Package>, now: i64, id: &str, old: &Value, new: &Value) -> Result<()> {
    ensure!(new.is_object(), "主题记录必须是对象");
    let resources = || package.context("无法读取当前主题的资源包");
    if old["bp"]["point"] != new["bp"]["point"] {
        let cap = rlv2::sample_cap(resources()?, id, now).context("未找到里程碑点数上限")?;
        integer(&old["bp"], &new["bp"], "point", 0, cap).context("里程碑点数无效")?;
    }
    if old["buff"]["pointOwned"] != new["buff"]["pointOwned"] {
        let cap = rlv2::settle::growth_balance_cap(resources()?, id, new, now)?;
        integer(&old["buff"], &new["buff"], "pointOwned", rlv2::settle::growth_wire_min(id, new), cap).context("成长点不在已消费点数与开放上限之间")?;
    }
    integer(&old["buff"], &new["buff"], "score", 0, MAX_COUNT)?;
    let bank = &new["bank"];
    if old["bank"]["current"] != bank["current"] || old["bank"]["record"] != bank["record"] {
        let cap = rlv2::inspection::bank_limit(resources()?, id)?;
        integer(&old["bank"], bank, "current", 0, cap).context("投资余额无效")?;
        integer(&old["bank"], bank, "record", 0, cap).context("历史最高投资余额无效")?;
        let record = bank["record"].as_i64().context("缺少历史最高投资余额")?;
        let current = bank["current"].as_i64().context("缺少投资余额")?;
        ensure!(record >= current, "投资余额不能超过历史最高值");
    }
    for (path, valid) in [
        ("/collect/band", &[0, 1][..]),
        ("/collect/relic", &[0, 1, 2][..]),
        ("/collect/modeGrade/NORMAL", match id {
            "rogue_2" => &[1, 2][..],
            "rogue_3" => &[0, 2][..],
            _ => &[0, 1, 2][..],
        }),
    ] {
        if old.pointer(path) == new.pointer(path) { continue; }
        let entries = new.pointer(path).and_then(Value::as_object)
            .with_context(|| format!("{path} 必须是对象"))?;
        let previous = old.pointer(path);
        for (key, entry) in entries {
            if previous.and_then(|v| v.get(key)) != Some(entry) {
                ensure!(entry["state"].as_i64().is_some_and(|n| valid.contains(&n)), "{path}/{key} 状态无效");
            }
        }
    }
    Ok(())
}
