use anyhow::{Result, ensure};
use serde_json::Value;

// The desktop's MSVC workspace only needs the solver's report fields.
#[path = "../../../battle-solver/src/report_action.rs"]
mod report_action;

fn string<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or("—")
}

fn action_line(raw: &Value) -> String {
    use report_action::{ActionKind, ReportAction};

    let action = ReportAction::read(raw);
    let name = action.name.unwrap_or("—");
    let tile = action
        .tile
        .map(|(row, col)| format!(" ({row}, {col})"))
        .unwrap_or_default();
    let facing = action.facing.unwrap_or("—");
    let description = match action.kind {
        ActionKind::Deploy => format!("部署 {name}{tile} {facing}"),
        ActionKind::TokenDeploy => format!("部署召唤物 {name}{tile} {facing}"),
        ActionKind::StageDeploy => format!("部署关卡道具 {name}{tile} {facing}"),
        ActionKind::TokenRetreat => format!("撤退召唤物 {name}{tile}"),
        ActionKind::Retreat => format!("撤退 {name}{tile}"),
        ActionKind::Skill => format!("开技 {name} {}", action.skill_name.unwrap_or("—")),
        ActionKind::Other(kind) => format!("{kind} {name}"),
    };
    format!("{:8.3}  {description}", action.at)
}

pub(crate) fn result(report: &Value) -> Result<Vec<String>> {
    ensure!(report["stageId"].is_string(), "求解器没有返回关卡结果");
    let native = &report["native"];
    let title = match string(report, "status") {
        "verified" if native["strictReplayed"] == true && native["status"] == "verified" => {
            "原生独立回放已达标"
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn result_never_confuses_native_error_with_defeat() {
        let v = serde_json::json!({"stageId":"test","status":"unverified","native":{"error":"missing scene"}});
        let rows = result(&v).unwrap();
        assert!(rows[0].contains("不计为战败"));
        assert_eq!(rows[1], "missing scene");
    }
    #[test]
    fn unconfirmed_solution_is_not_marked_verified() {
        let v = serde_json::json!({"stageId":"test","status":"verified","native":{"status":"verified"}});
        assert!(result(&v).unwrap()[0].contains("未能验证"));
    }
}
