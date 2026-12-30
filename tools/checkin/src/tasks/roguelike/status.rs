use std::collections::BTreeSet;

use anyhow::{ensure, Result};
use serde_json::{json, Value};

use super::{
    ids, num, outer, pairs, rows, table, text, truthy, Context, Play, BLACKSTREAM, MECHANIST,
};
use crate::tasks::daily::{collect_items, describe};

pub(super) fn themes() -> Result<Vec<&'static Value>> {
    let mut themes: Vec<_> = pairs(&table("roguelike")?["themes"])
        .map(|(_, t)| t)
        .collect();
    themes.sort_by_key(|&t| (num(&t["sort"]), text(&t["id"])));
    ensure!(!themes.is_empty(), "没有可用的集成战略主题数据");
    Ok(themes)
}

pub(super) fn level(data: &Value, theme: &Value) -> (i64, i64) {
    let point = num(&outer(data, text(&theme["id"]))["bp"]["point"]);
    let mut level = 0;
    let mut max = 0;
    for row in rows(&theme["milestones"]) {
        let tier = num(&row["level"]);
        if point >= num(&row["tokenNum"]) {
            level = level.max(tier);
        }
        max = max.max(tier);
    }
    (level, max)
}

pub(super) fn claimable<'a>(data: &Value, theme: &'a Value) -> Vec<&'a str> {
    let bp = &outer(data, text(&theme["id"]))["bp"];
    let point = num(&bp["point"]);
    let mut rewards: Vec<_> = rows(&theme["milestones"])
        .iter()
        .filter(|row| point >= num(&row["tokenNum"]) && !truthy(&bp["reward"][text(&row["id"])]))
        .collect();
    rewards.sort_by_key(|&row| (num(&row["level"]), num(&row["tokenNum"]), text(&row["id"])));
    rewards.into_iter().map(|row| text(&row["id"])).collect()
}

pub(super) fn report(ctx: &mut Context, themes: &[&Value]) {
    let mut any = false;
    for theme in themes {
        let id = text(&theme["id"]);
        let state = outer(&ctx.data, id);
        let record = &state["record"];
        let runs: i64 = pairs(&record["modeCnt"]).map(|(_, v)| num(v)).sum();
        let endings = if let Some(book) = state["collect"]["endBook"].as_object() {
            book.len()
        } else {
            pairs(&record["endingCnt"])
                .flat_map(|(_, counts)| pairs(counts).map(|(k, _)| k))
                .collect::<BTreeSet<_>>()
                .len()
        };
        let point = num(&state["bp"]["point"]);
        let pending = claimable(&ctx.data, theme).len();
        if point == 0
            && pending == 0
            && runs == 0
            && endings == 0
            && pairs(&state["bp"]["reward"]).next().is_none()
        {
            continue;
        }
        let (current, max) = level(&ctx.data, theme);
        let bank = &state["bank"];
        let rewards = rows(&theme["bankRewards"]);
        let unlocked = pairs(&bank["reward"]).count();
        let next = rewards
            .iter()
            .find(|r| !truthy(&bank["reward"][text(&r["id"])]));
        let next = next
            .map(|r| format!("下一档 {}", num(&r["need"])))
            .unwrap_or_else(|| "已全解锁".into());
        let detail = format!("{} 战令 {current}/{max} 级（{point} 点），可领 {pending} 项，结局 {endings} 种，对局 {runs} 次，银行余额 {}，累计 {}（奖赏 {unlocked}/{}，{next}）",
            text(&theme["name"]), num(&bank["current"]), num(&bank["totalPut"]), rewards.len());
        ctx.detail(detail);
        any = true;
    }
    if !any {
        ctx.detail("所有主题均无探索记录");
    }
}

pub(super) fn claim_rewards(ctx: &mut Context, themes: &[&Value]) -> Result<usize> {
    let mut total = 0;
    for theme in themes {
        ctx.checkpoint()?;
        let rewards = claimable(&ctx.data, theme);
        if rewards.is_empty() {
            continue;
        }
        let name = text(&theme["name"]);
        let id = text(&theme["id"]);
        if ctx.dry {
            ctx.detail(format!("[演练] {name} 可领 {} 项等级奖励", rewards.len()));
            continue;
        }
        let body = json!({"theme": id, "rewards": rewards});
        let response = match super::run::post(ctx, "/rlv2/battlePass/getReward", body) {
            Ok(value) => value,
            Err(error) => {
                ctx.checkpoint()?;
                ctx.detail(format!(
                    "{name} 等级奖励领取失败（{error}），部分区服需要在局内领取"
                ));
                continue;
            }
        };
        let items = collect_items(&response, false);
        let description = if items.is_empty() {
            "无物品".into()
        } else {
            describe(&items, table("item_table")?)
        };
        ctx.detail(format!(
            "{name} 领取 {} 项等级奖励，{description}",
            rewards.len()
        ));
        total += rewards.len();
        let state = &mut ctx.data["rlv2"]["outer"][id];
        if state.is_object() {
            for reward in rewards {
                state["bp"]["reward"][reward] = json!(1);
            }
        }
    }
    Ok(total)
}

#[derive(Default)]
pub(super) struct Opening {
    pub enabled: bool,
    pub fortress: bool,
    pub bands: Vec<&'static str>,
    pub initial_gold: i64,
    pub portal: bool,
}

impl Opening {
    pub(super) fn choose(
        ctx: &mut Context,
        cfg: &Value,
        theme: &Value,
        play: Play,
    ) -> Result<Self> {
        if cfg["battleFree"] != true {
            return Ok(Self::default());
        }
        if theme["id"] != BLACKSTREAM || !matches!(play, Play::Investment | Play::Collectible) {
            ctx.detail("无战斗玩法只适用黑流树海的投资或刷开局，本次按常规玩法执行");
            return Ok(Self::default());
        }
        let fortress = match text(&cfg["battleFreeOpening"]) {
            "pioneer" => false,
            "fortress" => true,
            _ => pairs(&ctx.data["troop"]["chars"])
                .any(|(_, c)| c["charId"] == MECHANIST && num(&c["evolvePhase"]) >= 2),
        };
        let buff = &outer(&ctx.data, BLACKSTREAM)["buff"];
        let unlocked: BTreeSet<_> = ids(&buff["unlocked"])
            .chain(pairs(&buff["unlocked"]).filter_map(|(id, v)| (num(v) > 0).then_some(id)))
            .collect();
        let nodes = rows(&theme["lifeGame"]);
        let required = if fortress {
            Vec::new()
        } else if cfg["battleFreeRequireUnlocks"].is_array() {
            ids(&cfg["battleFreeRequireUnlocks"]).collect()
        } else {
            vec!["rogue_6_outbuff_17"]
        };
        let missing: Vec<_> = required
            .into_iter()
            .filter(|id| !unlocked.contains(id))
            .map(|id| {
                nodes.iter().find(|n| n["id"] == id).map_or_else(
                    || id.to_owned(),
                    |n| format!("{}（{id}）", text(&n["name"])),
                )
            })
            .collect();
        let mut initial_gold = 8;
        let mut wing = unlocked.contains("rogue_6_outbuff_37");
        let mut pioneer = unlocked.contains("rogue_6_outbuff_17");
        let mut upgraded = unlocked.contains("rogue_6_outbuff_45");
        let mut portal = unlocked.contains("rogue_6_outbuff_7");
        for node in nodes.iter().filter(|n| unlocked.contains(text(&n["id"]))) {
            let desc = text(&node["desc"]);
            if let Some((_, suffix)) = desc.split_once("初始源石锭+") {
                let digits: String = suffix.chars().take_while(char::is_ascii_digit).collect();
                initial_gold += digits.parse::<i64>().unwrap_or_default();
            }
            wing |= desc.contains("进入第一层时，行动力+1");
            upgraded |= desc.contains("开拓者分队") && desc.contains("效果提升");
            pioneer |= desc.contains("解锁") && desc.contains("开拓者分队");
            portal |= desc.contains("误入奇境") || node["name"] == "育儿袋";
        }
        let bands = if upgraded {
            vec!["rogue_6_band_18", "rogue_6_band_17"]
        } else if pioneer {
            vec!["rogue_6_band_17", "rogue_6_band_18"]
        } else {
            Vec::new()
        };
        let info = format!(
            "生命游戏已解锁 {}/{}，演化算子 {}，初始源石锭 {initial_gold}，首层行动力 {}{}",
            unlocked.len(),
            nodes.len(),
            num(&buff["pointOwned"]),
            if wing { 6 } else { 5 },
            if portal { "，可见误入奇境" } else { "" }
        );
        ctx.detail(info);
        if !missing.is_empty() {
            let missing = missing.join("、");
            ensure!(
                cfg["battleFreeFallback"] != false,
                "科技树缺少必需节点 {missing}，无战斗探索已停止"
            );
            ctx.detail(format!("科技树缺少必需节点 {missing}，按配置改用常规玩法"));
            return Ok(Self::default());
        }
        ctx.detail(if fortress {
            "无战斗开局采用堡垒战术分队和机械师"
        } else {
            "无战斗开局采用开拓者分队"
        });
        Ok(Self {
            enabled: true,
            fortress,
            bands,
            initial_gold,
            portal,
        })
    }
}
