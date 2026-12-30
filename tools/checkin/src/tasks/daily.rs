use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde_json::{json, Value};

use super::Context;
use crate::data::table;

mod activity;
mod potential;
mod progress;
mod recruit;
mod shop;

pub(crate) use activity::checkin;
pub(crate) use potential::{potential, token_exchange};
pub(crate) use progress::progress_rewards;
pub(crate) use recruit::recruit;
pub(crate) use shop::{activity_shop, shop};

fn entries(value: &Value) -> impl Iterator<Item = (&str, &Value)> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v))
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    list(value)
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or_default()
}

fn active(value: &Value) -> bool {
    value == true || number(value) > 0
}

fn has_code(message: &str, code: &str) -> bool {
    message
        .split(|c: char| !c.is_ascii_digit())
        .any(|s| s == code)
}

fn rarity(meta: &Value) -> Option<i64> {
    match text(&meta["rarity"]).strip_prefix("TIER_")?.as_bytes() {
        [n @ b'1'..=b'6'] => Some(i64::from(*n - b'0')),
        _ => None,
    }
}

type Items = BTreeMap<String, i64>;

pub(super) fn collect_items(response: &Value, positive_only: bool) -> Items {
    let mut items = Items::new();
    for key in [
        "items",
        "rewards",
        "reward",
        "item",
        "signInRewards",
        "subscriptionRewards",
    ] {
        let value = &response[key];
        let rows = value
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(value));
        for item in rows {
            let id = text(&item["id"]);
            let count = item["count"].as_i64();
            if id.is_empty() || (positive_only && count.unwrap_or(0) <= 0) {
                continue;
            }
            *items.entry(id.to_owned()).or_default() += count.unwrap_or(1);
        }
    }
    items
}

fn item_name<'a>(items: &'a Value, id: &'a str) -> &'a str {
    items["items"][id]["name"].as_str().unwrap_or(id)
}

pub(super) fn describe(items: &Items, names: &Value) -> String {
    items
        .iter()
        .map(|(id, count)| {
            let name = item_name(names, id);
            if *count == 1 {
                name.to_owned()
            } else {
                format!("{name}×{count}")
            }
        })
        .collect::<Vec<_>>()
        .join("、")
}

pub(crate) fn mail(ctx: &mut Context) -> Result<String> {
    if ctx.dry {
        return Ok("[演练] 未查询邮件列表".into());
    }
    let response = ctx.post("/mail/getMetaInfoList", json!({"from": ctx.now()}))?;
    let mails = list(&response["result"]);
    let mut personal = Vec::new();
    let mut system = Vec::new();
    let mut surveys = 0;
    for mail in mails {
        if mail["state"] != 0 || !active(&mail["hasItem"]) {
            continue;
        }
        match mail["type"].as_i64().unwrap_or(0) {
            0 => personal.push(&mail["mailId"]),
            1 => system.push(&mail["mailId"]),
            2 => surveys += 1,
            _ => {}
        }
    }
    if surveys > 0 {
        ctx.detail(format!("跳过 {surveys} 封问卷邮件，需在客户端领取"));
    }
    let count = personal.len() + system.len();
    if count == 0 {
        return Ok(format!("没有待领取邮件（共 {} 封）", mails.len()));
    }
    ctx.post(
        "/mail/receiveAllMail",
        json!({"mailIdList": personal, "sysMailIdList": system}),
    )?;
    ctx.detail(format!(
        "普通 {} 封、系统 {} 封",
        personal.len(),
        system.len()
    ));
    Ok(format!("收取 {count} 封邮件"))
}

fn pool_window(gacha: &Value, pool: &str) -> Option<(i64, i64)> {
    let row = list(&gacha["gachaPoolClient"])
        .iter()
        .find(|r| r["gachaPoolId"] == pool)
        .or_else(|| {
            list(&gacha["freeGacha"])
                .iter()
                .find(|r| r["poolId"] == pool)
        })?;
    let start = row["openTime"].as_i64()?;
    let end = row["endTime"].as_i64()?;
    (start > 0 && start < end).then_some((start, end))
}

pub(crate) fn gacha(ctx: &mut Context) -> Result<String> {
    let gacha = table("gacha_table")?;
    let now = ctx.now();
    let pools: Vec<_> = entries(&ctx.data["gacha"]["limit"])
        .filter(|(_, state)| active(&state["leastFree"]))
        .map(|(id, _)| id.to_owned())
        .collect();
    let mut count = 0;
    let mut skipped = 0;
    for id in pools {
        if pool_window(gacha, &id).is_some_and(|(start, end)| now < start || now >= end) {
            skipped += 1;
            ctx.detail(format!("{id} 卡池未开放，跳过"));
            continue;
        }
        if ctx.dry {
            ctx.detail(format!("[演练] {id} 免费单抽"));
        } else {
            if let Err(error) = ctx.post(
                "/gacha/advancedGacha",
                json!({"poolId": id, "useTkt": 3, "itemId": null}),
            ) {
                let message = format!("{error:#}").to_ascii_lowercase();
                if !has_code(&message, "5768") && !message.contains("gacha pool not open") {
                    return Err(error);
                }
                skipped += 1;
                ctx.detail(format!("{id} 卡池未开放，跳过"));
                continue;
            }
            ctx.detail(format!("{id} 已使用免费单抽"));
        }
        count += 1;
    }
    let mut summary = if count == 0 {
        "没有可用的免费单抽".to_owned()
    } else {
        let action = if ctx.dry { "[演练] 计划" } else { "完成" };
        format!("{action} {count} 个卡池的免费单抽")
    };
    if skipped > 0 {
        summary.push_str(&format!("（{skipped} 个卡池未开放）"));
    }
    Ok(summary)
}

pub(crate) fn mission(ctx: &mut Context) -> Result<String> {
    let mut rewards = Items::new();
    let mut failures = Vec::new();
    for kind in ["DAILY", "WEEKLY"] {
        if ctx.dry {
            ctx.detail(format!("[演练] 领取 {kind} 任务奖励"));
            continue;
        }
        match ctx.post("/mission/autoConfirmMissions", json!({"type": kind})) {
            Ok(response) => {
                let items = collect_items(&response, false);
                ctx.detail(format!("{kind} 获得 {} 类物品", items.len()));
                for (id, count) in items {
                    *rewards.entry(id).or_default() += count;
                }
            }
            Err(error) => {
                let message = format!("{kind} 领取失败（{error}）");
                ctx.detail(message.clone());
                failures.push(message);
            }
        }
    }
    if ctx.dry {
        return Ok("[演练] 计划领取日常和周常任务奖励".into());
    }
    if rewards.is_empty() {
        if !failures.is_empty() {
            bail!("{}", failures.join("，"));
        }
        return Ok("任务奖励已领完或暂无可领".into());
    }
    Ok(format!(
        "领取 {} 类任务奖励，{}",
        rewards.len(),
        describe(&rewards, table("item_table")?)
    ))
}
