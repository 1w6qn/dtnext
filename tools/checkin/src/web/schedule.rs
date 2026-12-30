use super::{
    store::{items, string},
    App,
};
use crate::{config, tasks::plan};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Days, NaiveTime, Utc};
use chrono_tz::Tz;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    id: String,
    enabled: bool,
    time: String,
    #[serde(default)]
    tasks: Vec<String>,
    #[serde(default)]
    account_ids: Vec<String>,
}

fn parse(s: &Value) -> Result<(Tz, Vec<Plan>)> {
    let tz = string(s, "timezone")
        .parse::<Tz>()
        .context("时区名称无效")?;
    let mut plans = if let Some(v) = s.get("plans") {
        serde_json::from_value::<Vec<Plan>>(v.clone()).context("定时计划格式不正确")?
    } else {
        Vec::new()
    };
    if plans.is_empty() {
        plans.push(Plan {
            id: "daily".into(),
            time: string(s, "time").to_owned(),
            enabled: true,
            tasks: vec![],
            account_ids: vec![],
        });
    }
    Ok((tz, plans))
}

pub(super) fn validate(schedule: &Value, doc: &Value) -> Result<()> {
    let (_, plans) = parse(schedule)?;
    ensure!(
        schedule["enabled"].is_boolean() && schedule["catchUp"].is_boolean(),
        "定时开关与补跑开关需要布尔值"
    );
    let mut names = BTreeSet::new();
    for p in &plans {
        ensure!(
            !p.id.is_empty()
                && p.id.len() <= 32
                && p.id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
            "计划 ID 应由字母、数字、下划线或短横线组成"
        );
        ensure!(names.insert(&p.id), "计划 ID 重复");
        ensure!(
            p.time.len() == 5 && NaiveTime::parse_from_str(&p.time, "%H:%M").is_ok(),
            "计划时间应为 HH:MM"
        );
        plan::resolve(&Value::Null, &p.tasks)?;
        for id in &p.account_ids {
            ensure!(
                items(doc, "accounts").iter().any(|a| a["id"] == *id),
                "计划引用的账号不存在"
            );
        }
    }
    Ok(())
}

fn slots(s: &Value, now: DateTime<Utc>) -> Result<Vec<(DateTime<Utc>, String, Plan)>> {
    let (zone, plans) = parse(s)?;
    let date = now.with_timezone(&zone).date_naive();
    let mut slots = Vec::new();
    for p in plans.into_iter().filter(|p| p.enabled) {
        let time = NaiveTime::parse_from_str(&p.time, "%H:%M")?;
        for day in [0, 1, 2] {
            let Some(d) = date.checked_add_days(Days::new(day)) else {
                continue;
            };
            if let Some(local) = d.and_time(time).and_local_timezone(zone).earliest() {
                let copy = Plan {
                    id: p.id.clone(),
                    time: p.time.clone(),
                    enabled: true,
                    tasks: p.tasks.clone(),
                    account_ids: p.account_ids.clone(),
                };
                slots.push((local.to_utc(), d.to_string(), copy));
            }
        }
    }
    slots.sort_by_key(|s| s.0);
    Ok(slots)
}

impl App {
    pub(super) fn schedule_view(&self, doc: &Value) -> Value {
        let now = Utc::now();
        let mut s = doc["schedule"].clone();
        let next = if s["enabled"] == true {
            slots(&s, now)
                .unwrap_or_default()
                .into_iter()
                .find(|(t, _, _)| *t > now)
                .map(|(t, _, _)| t.to_rfc3339())
        } else {
            None
        };
        s["nextRunAt"] = json!(next);
        s["lastEvent"] = self.timer.lock().unwrap()["lastEvent"].clone();
        s
    }

    pub(super) fn tick(self: &Arc<Self>) -> Result<()> {
        self.expire();
        self.live.expire();
        let doc = self.store.read();
        let schedule = &doc["schedule"];
        if schedule["enabled"] != true {
            return Ok(());
        }
        let now = Utc::now();
        let threshold = if schedule["catchUp"] == true {
            7200
        } else {
            120
        };
        let path = self.dir.join("timer.json");
        for (time, date, p) in slots(schedule, now)? {
            if time > now {
                break;
            }
            if time.timestamp() < doc["scheduleSince"].as_i64().unwrap_or(0) {
                continue;
            }
            {
                let mut state = self.timer.lock().unwrap();
                if state["dates"][&p.id] == date {
                    continue;
                }
                // 先持久化本次触发，重启后不会重做已经发出的账号操作。
                let mut next = state.clone();
                next["dates"][&p.id] = json!(date);
                next["lastEvent"] = json!({"id":p.id,"time":now.to_rfc3339(),"message":"准备执行"});
                config::save(&path, &next)?;
                *state = next;
            }
            let message = if (now - time).num_seconds() > threshold {
                "错过执行窗口，已跳过".into()
            } else {
                let request = json!({"mode":"full","tasks":p.tasks,"accountIds":p.account_ids,"confirm":true,"planId":p.id});
                match self.launch(&request, "schedule") {
                    Ok(id) => format!("已启动 {id}"),
                    Err(e) => format!("未启动，{e}"),
                }
            };
            let mut state = self.timer.lock().unwrap();
            state["lastEvent"]["message"] = json!(message);
            config::save(&path, &*state)?;
        }
        Ok(())
    }
}
