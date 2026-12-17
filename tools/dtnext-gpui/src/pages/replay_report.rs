//! Decode action journals without linking any search engine. Untagged JSON stays read-only.
mod events;
pub(crate) mod player;
mod recording;
use anyhow::{Result, ensure};
use serde_json::Value;

fn string<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or("—")
}

fn action_line(raw: &Value) -> String {
    let kind = string(raw, "type");
    let id = string(raw, "charId");
    let name = raw["name"].as_str().unwrap_or_else(|| match (kind, id) {
        ("stageDeploy", "trap_001_crate") => "障碍物",
        ("stageDeploy", "trap_049_candle") => "骑士之徽",
        ("stageDeploy", "trap_012_mine") => "干扰地雷",
        ("stageDeploy", "trap_006_antidr") => "干扰装置",
        ("stageDeploy", "trap_087_allady") => "阿勒黛的卫护",
        _ => id,
    });
    let tile = raw["row"].as_i64().zip(raw["col"].as_i64())
        .map(|(r, c)| format!(" ({r}, {c})")).unwrap_or_default();
    let facing = raw["facing"].as_str().unwrap_or_else(|| match string(raw, "direction") {
        "right" => "右", "up" => "上", "left" => "左", "down" => "下", _ => "—",
    });
    let description = match kind {
        "deploy" => format!("部署 {name}{tile} {facing}"),
        "tokenDeploy" => format!("部署召唤物 {name}{tile} {facing}"),
        "stageDeploy" => format!("部署关卡道具 {name}{tile} {facing}"),
        "tokenRetreat" => format!("撤退召唤物 {name}{tile}"),
        "retreat" => format!("撤退 {name}{tile}"),
        "skill" => format!("开技 {name} {}", string(raw, "skillName")),
        _ => format!("{kind} {name}"),
    };
    let timestamp = raw["at"].as_f64().map_or_else(|| "—".into(), |s| format!("{s:8.3}"));
    format!("{timestamp}  {description}")
}

pub(crate) fn result(report: &Value) -> Result<Vec<String>> {
    ensure!(report["stageId"].is_string(), "缺少关卡信息");
    let native = &report["native"];
    let title = match string(report, "status") {
        "verified" if native["strictReplayed"] == true && native["status"] == "verified" => {
            "报告记录：原生独立回放已达标"
        }
        "not-found" => "候选预算内未达标（不代表无解）",
        _ => "未能验证，不计为战败",
    };
    let mut out = vec![format!(
        "{} {} · {title}",
        string(report, "code"),
        string(report, "stageName")
    )];
    if native["gameResult"].is_number() {
        out.push(format!(
            "星级 {} · 生命 {}/{} · 漏敌 {}",
            native["battleRank"],
            native["remainingLife"],
            native["maxLife"],
            native["missedEnemies"]
        ));
    }
    if let Some(err) = native["error"].as_str() {
        out.push(err.chars().take(900).collect());
    }
    if let Some(squad) = report["squad"].as_array() {
        out.push("编队".into());
        for entry in squad {
            out.push(format!(
                "{} · {}",
                string(entry, "name"),
                string(entry, "skillName")
            ));
        }
    }
    if let Some(actions) = report["actions"].as_array() {
        out.push("操作时间线 · 秒 · 格子从左下角起算".into());
        out.extend(actions.iter().take(1024).map(action_line));
    }
    Ok(out)
}
