use anyhow::{Result, ensure};
use serde_json::Value;

fn string<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or("—")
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
        for a in actions.iter().take(1024) {
            let name = a["name"].as_str().unwrap_or_else(|| string(a, "charId"));
            let action = match string(a, "type") {
                "deploy" => format!(
                    "部署 {name} ({}, {}) {}",
                    a["row"],
                    a["col"],
                    string(a, "facing")
                ),
                "skill" => format!("开技 {name} {}", string(a, "skillName")),
                "retreat" => format!("撤退 {name}"),
                typ => format!("{typ} {name}"),
            };
            out.push(format!(
                "{:8.3}  {action}",
                a["at"].as_f64().unwrap_or_default()
            ));
        }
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
