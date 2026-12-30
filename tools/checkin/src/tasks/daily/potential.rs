use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context as _, Result};
use serde_json::{json, Value};

use super::{active, describe, entries, list, rarity, table, text, Context, Items};

struct Token {
    inst: i64,
    char_id: String,
    name: &'static str,
    item: &'static str,
    count: i64,
    classic: bool,
    rank: i64,
    max: i64,
    rarity: i64,
}

fn personal_tokens(data: &Value) -> Result<Vec<Token>> {
    let characters = table("character_table")?;
    let items = table("item_table")?;
    let chars = &data["troop"]["chars"];
    let mut seen = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    for (_, char) in entries(chars) {
        let id = text(&char["charId"]);
        if !seen.insert(id) {
            duplicates.insert(id);
        }
    }
    let mut tokens = Vec::new();
    for (key, char) in entries(chars) {
        let id = text(&char["charId"]);
        let Some(inst) = char["instId"].as_i64() else {
            continue;
        };
        if inst <= 0
            || inst.to_string() != key
            || !id.starts_with("char_")
            || duplicates.contains(id)
        {
            continue;
        }
        let meta = &characters[id];
        let (Some(stars), Some(rank), Some(max)) = (
            rarity(meta),
            char["potentialRank"].as_i64(),
            meta["maxPotentialLevel"].as_i64(),
        ) else {
            continue;
        };
        if active(&meta["isNotObtainable"])
            || max < 1
            || max != list(&meta["potentialRanks"]).len() as i64
            || !(0..=max).contains(&rank)
        {
            continue;
        }
        for (classic, field, prefix) in [
            (true, "classicPotentialItemId", "class_p_"),
            (false, "potentialItemId", "p_"),
        ] {
            let item = text(&meta[field]);
            if item.strip_prefix(prefix) != Some(id)
                || items["items"][item]["itemType"] != "MATERIAL"
            {
                continue;
            }
            let Some(count) = data["inventory"][item]
                .as_i64()
                .filter(|n| (1..=i32::MAX as i64).contains(n))
            else {
                continue;
            };
            tokens.push(Token {
                inst,
                char_id: id.into(),
                name: text(&meta["name"]),
                item,
                count,
                classic,
                rank,
                max,
                rarity: stars - 1,
            });
        }
    }
    tokens.sort_by_key(|token| (token.inst, !token.classic));
    Ok(tokens)
}

fn token_kind(classic: bool) -> &'static str {
    if classic {
        "中坚"
    } else {
        "普通"
    }
}

fn boost(ctx: &mut Context, token: &Token, target: i64, before: i64) -> Result<()> {
    let key = token.inst.to_string();
    let char = &ctx.data["troop"]["chars"][&key];
    ensure!(
        char["charId"] == token.char_id
            && char["potentialRank"] == target - 1
            && ctx.data["inventory"][token.item] == before,
        "干员或库存已变化"
    );
    ctx.post(
        "/charBuild/boostPotential",
        json!({
            "charInstId": token.inst, "itemId": token.item, "targetRank": target,
        }),
    )?;
    let char = &ctx.data["troop"]["chars"][&key];
    ensure!(
        char["charId"] == token.char_id
            && char["potentialRank"] == target
            && ctx.data["inventory"].is_object()
            && ctx.data["inventory"]
                .get(token.item)
                .map_or(before == 1, |n| n == &(before - 1)),
        "未确认潜能和信物余额，请同步后核对"
    );
    Ok(())
}

pub(crate) fn potential(ctx: &mut Context) -> Result<String> {
    if !matches!(ctx.region.as_str(), "cn" | "bilibili") {
        return Ok("干员升潜仅支持官服和 B 服".into());
    }
    let now = ctx.now();
    let letters = table("item_table")?["fullPotentialCharacters"]
        .as_object()
        .context("物品表缺少满潜干员配置")?;
    let mut ranks = BTreeMap::new();
    let mut total = 0;
    for token in personal_tokens(&ctx.data)? {
        if letters
            .get(&token.char_id)
            .is_some_and(|letter| !letter["ts"].as_i64().is_some_and(|ts| ts > now))
        {
            continue;
        }
        let rank = ranks.entry(token.inst).or_insert(token.rank);
        let steps = token.count.min(token.max - *rank).min(30 - total);
        for offset in 0..steps {
            let target = *rank + 1;
            let label = format!(
                "{} 潜能 {target} → {}，{}信物 ×1",
                token.name,
                target + 1,
                token_kind(token.classic)
            );
            if ctx.dry {
                ctx.detail(format!("[演练] {label}"));
            } else {
                boost(ctx, &token, target, token.count - offset).with_context(|| {
                    format!("已确认升潜 {total} 次，{label} 未确认，后续操作已停止")
                })?;
                ctx.detail(label);
            }
            *rank = target;
            total += 1;
        }
        if total == 30 {
            break;
        }
    }
    if total == 0 {
        return Ok("没有可用于升潜的专属信物".into());
    }
    let action = if ctx.dry { "[演练] 计划" } else { "已" };
    Ok(format!("{action}升潜 {total} 次"))
}

fn exchange(ctx: &mut Context, classic: bool, batch: &[Token], expected: &Items) -> Result<()> {
    let path = if classic {
        "/shop/decomposeClassicPotentialItem"
    } else {
        "/shop/decomposePotentialItem"
    };
    let ids: Vec<_> = batch.iter().map(|token| token.inst.to_string()).collect();
    let response = ctx.post(path, json!({"charInstIdList": ids}))?;
    let mut received = Items::new();
    for item in list(&response["items"]) {
        if let (Some(id), Some(count)) = (item["id"].as_str(), item["count"].as_i64()) {
            *received.entry(id.to_owned()).or_default() += count;
        }
    }
    let inventory = &ctx.data["inventory"];
    ensure!(
        inventory.is_object()
            && batch
                .iter()
                .all(|token| inventory.get(token.item).map_or(true, |v| v == 0))
            && expected
                .iter()
                .all(|(id, count)| received.get(id) == Some(count)),
        "库存或兑换凭证与计划不符，请同步后核对"
    );
    Ok(())
}

pub(crate) fn token_exchange(ctx: &mut Context) -> Result<String> {
    if !matches!(ctx.region.as_str(), "cn" | "bilibili") {
        return Ok("信物兑换仅支持官服和 B 服".into());
    }
    let gacha = table("gacha_table")?;
    let items = table("item_table")?;
    let mut total = 0;
    for (classic, field) in [
        (false, "potentialMaterialConverter"),
        (true, "classicPotentialMaterialConverter"),
    ] {
        let mut batch = Vec::new();
        let mut expected = Items::new();
        for token in personal_tokens(&ctx.data)? {
            if token.rank != token.max || token.classic != classic {
                continue;
            }
            let reward = &gacha[field]["items"][token.rarity.to_string()];
            let Some(id) = reward["id"].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            let Some(count) = reward["count"]
                .as_i64()
                .and_then(|n| n.checked_mul(token.count))
                .filter(|n| (1..=i32::MAX as i64).contains(n))
            else {
                continue;
            };
            *expected.entry(id.to_owned()).or_default() += count;
            batch.push(token);
        }
        if batch.is_empty() {
            continue;
        }
        let names = batch
            .iter()
            .map(|t| format!("{} ×{}", t.name, t.count))
            .collect::<Vec<_>>()
            .join("、");
        let label = format!(
            "{}信物 {names} → {}",
            token_kind(classic),
            describe(&expected, items)
        );
        if ctx.dry {
            ctx.detail(format!("[演练] {label}"));
        } else {
            exchange(ctx, classic, &batch, &expected).with_context(|| {
                format!("已确认兑换 {total} 个信物，{label} 未确认，后续操作已停止")
            })?;
            ctx.detail(label);
        }
        total += batch.iter().map(|t| t.count).sum::<i64>();
    }
    if total == 0 {
        return Ok("没有可兑换的满潜干员信物".into());
    }
    let action = if ctx.dry { "[演练] 计划" } else { "已" };
    Ok(format!("{action}兑换 {total} 个信物"))
}
