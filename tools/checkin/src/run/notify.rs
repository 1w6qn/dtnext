use super::Results;
use crate::protocol;
use reqwest::blocking::RequestBuilder;
use serde_json::{json, Value};
use std::time::Duration;

pub(super) fn send(config: &Value, results: &Results) -> Vec<Value> {
    let failed = results.failed();
    if config["onlyOnFailure"] == true && !failed {
        return Vec::new();
    }
    let text = |k: &str| config[k].as_str().map(str::trim).filter(|v| !v.is_empty());
    let title = if failed {
        "明日方舟自动化有任务失败"
    } else {
        "明日方舟自动化完成"
    };
    let mut lines = Vec::new();
    for r in &results.reports {
        let success = r.steps.iter().filter(|s| s.status == "ok").count();
        let errors = r.steps.iter().filter(|s| s.status == "failed").count();
        lines.push(format!(
            "{} · 完成 {success} 项，失败 {errors} 项",
            r.account
        ));
        lines.extend(r.highlights.iter().cloned());
        for step in r.steps.iter().filter(|s| s.status != "skipped") {
            lines.push(format!(
                "{}{}　{}",
                if step.status == "failed" {
                    "失败 · "
                } else {
                    ""
                },
                step.task,
                step.summary
            ));
        }
    }
    let body = lines.join("\n");
    let mut statuses = Vec::new();
    let Ok(client) = protocol::client() else {
        return vec![json!({"channel":"http","ok":false})];
    };
    let mut post = |channel: &str, req: RequestBuilder| {
        let status = match protocol::send(req.timeout(Duration::from_secs(15)), channel) {
            Ok(r) => {
                let code = r.status().as_u16();
                let http = r.status().is_success();
                let ok = if http && channel != "webhook" {
                    let data = r.json::<Value>().unwrap_or_default();
                    match channel {
                        "telegram" => data["ok"] == true,
                        "serverchan" => data["code"] == 0 || data["errno"] == 0,
                        "bark" => data["code"] == 200,
                        _ => true,
                    }
                } else {
                    http
                };
                json!({"channel":channel,"ok":ok,"status":code})
            }
            Err(_) => json!({"channel":channel,"ok":false}),
        };
        statuses.push(status);
    };
    if let Some(key) = text("serverChanKey") {
        post(
            "serverchan",
            client
                .post(format!("https://sctapi.ftqq.com/{key}.send"))
                .form(&[("title", title), ("desp", &body)]),
        );
    }
    if let (Some(token), Some(chat)) = (text("telegramBotToken"), text("telegramChatId")) {
        let msg: String = format!("{title}\n\n{body}").chars().take(4000).collect();
        post(
            "telegram",
            client
                .post(format!("https://api.telegram.org/bot{token}/sendMessage"))
                .json(&json!({"chat_id":chat,"text":msg,"disable_web_page_preview":true})),
        );
    }
    if let Some(key) = text("barkKey") {
        let server = text("barkServer")
            .unwrap_or("https://api.day.app")
            .trim_end_matches('/');
        post(
            "bark",
            client
                .post(format!("{server}/{key}"))
                .json(&json!({"title":title,"body":body})),
        );
    }
    if let Some(url) = text("webhook") {
        post(
            "webhook",
            client
                .post(url)
                .json(&json!({"title":title,"body":body,"hasFailure":failed})),
        );
    }
    statuses
}
