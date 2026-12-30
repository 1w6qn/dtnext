use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Result};
use serde_json::{json, Value};

use super::{
    active, collect_items, describe, entries, has_code, list, number, strings, table, text, Context,
};

struct Claim {
    label: String,
    path: &'static str,
    body: Value,
}

#[derive(Default)]
struct Plan {
    claims: Vec<Claim>,
    notes: Vec<String>,
}

fn unclaimed(state: &Value) -> impl Iterator<Item = usize> + '_ {
    list(&state["history"])
        .iter()
        .enumerate()
        .filter_map(|(i, flag)| (flag == 1).then_some(i))
}

fn configured(ids: &Value, id: &str) -> bool {
    strings(ids).any(|candidate| candidate == id)
}

impl Plan {
    fn claim(&mut self, label: impl Into<String>, path: &'static str, body: Value) {
        self.claims.push(Claim {
            label: label.into(),
            path,
            body,
        });
    }

    fn open(&mut self, rules: &Value, id: &str, now: i64) -> bool {
        let meta = &rules["activityMeta"][id];
        let start = number(&meta["startTime"]);
        let end = meta["rewardEndTime"]
            .as_i64()
            .unwrap_or_else(|| number(&meta["endTime"]));
        if end <= 0 || now < start || now > end {
            self.notes
                .push(format!("{id} 缺少开放时间或不在奖励领取期内，跳过"));
            return false;
        }
        true
    }

    fn attendance(&mut self, activity: &Value, rules: &Value) {
        for (id, entry) in entries(&activity["LOGIN_ONLY"]) {
            if active(&entry["reward"]) {
                self.claim(
                    format!("登录活动 {id}"),
                    "/activity/loginOnly/getReward",
                    json!({"activityId": id}),
                );
            }
        }
        for (id, entry) in entries(&activity["CHECKIN_ONLY"]) {
            let dynamic = &rules["checkinDynDays"][id];
            if !list(&entry["dynOpt"]).is_empty() && !dynamic.is_array() {
                self.notes.push(format!(
                    "活动 {id} 有动态选项记录，缺少动态签到日配置，跳过"
                ));
                continue;
            }
            for index in unclaimed(entry) {
                let day = index + 1;
                if list(dynamic).iter().any(|v| v == day) {
                    self.notes
                        .push(format!("累计签到 {id} 第 {day} 天需要在客户端选择，跳过"));
                } else {
                    self.claim(
                        format!("累计签到 {id} 第 {day} 档"),
                        "/activity/getActivityCheckInReward",
                        json!({"activityId": id, "index": index}),
                    );
                }
            }
        }
        let before = self.claims.len();
        for (id, entry) in entries(&activity["CHECKIN_ACCESS"]) {
            if active(&entry["currentStatus"]) {
                self.claim(
                    format!("累计访问 {id}"),
                    "/activity/actCheckinAccess/getCheckInReward",
                    json!({"activityId": id}),
                );
            }
        }
        if self.claims.len() == before && entries(&activity["CHECKIN_ACCESS"]).next().is_some() {
            self.notes.push("累计访问活动暂无可领奖励".into());
        }
        for (id, entry) in entries(&activity["GRID_GACHA_V2"]) {
            if entry["today"].is_object() && !active(&entry["today"]["done"]) {
                self.claim(
                    format!("翻牌活动 {id}"),
                    "/activity/gridGachaV2/doTodayGacha",
                    json!({"activityId": id}),
                );
            }
        }
        for (id, entry) in entries(&activity["PRAY_ONLY"]) {
            if active(&entry["praying"]) {
                continue;
            }
            let count = entry["prayMaxIndex"]
                .as_i64()
                .filter(|n| *n > 0)
                .unwrap_or_else(|| number(&entry["prayDaily"]));
            if count <= 0 {
                self.notes.push(format!("许愿墙 {id} 没有可许愿档位，跳过"));
                continue;
            }
            let indices: Vec<_> = (0..count).collect();
            self.claim(
                format!("许愿墙 {id} 共 {count} 档"),
                "/activity/prayOnly/getReward",
                json!({"activityId": id, "prayArray": indices}),
            );
        }
    }

    fn collections(&mut self, activity: &Value, rules: &Value) {
        for (id, state) in entries(&activity["COLLECTION"]) {
            let mut unknown = 0;
            for row in list(&rules["collections"][id]) {
                let Some(need) = row["pointCnt"].as_i64() else {
                    unknown += 1;
                    continue;
                };
                let key = text(&row["id"]);
                let Ok(index) = key.parse::<i64>() else {
                    continue;
                };
                let point = text(&row["pointId"]);
                if number(&state["point"][point]) < need || state["history"].get(key).is_some() {
                    continue;
                }
                let item = text(&row["itemId"]);
                let reward = if item.is_empty() {
                    key.to_owned()
                } else {
                    format!("{item}×{}", number(&row["itemCnt"]))
                };
                self.claim(
                    format!("收集奖励 {id}（{reward}）"),
                    "/activity/getActivityCollectionReward",
                    json!({"activityId": id, "index": index, "collectionId": index}),
                );
            }
            if unknown > 0 {
                self.notes
                    .push(format!("{id} 有 {unknown} 条收集奖励无数值阈值，跳过"));
            }
        }
        let mut states = BTreeMap::new();
        for (kind, bucket) in entries(activity) {
            if kind == "MILESTONE_ONLY" {
                continue;
            }
            for (id, entry) in entries(bucket) {
                if entry["milestone"].is_object() {
                    states.insert(id, &entry["milestone"]);
                }
            }
        }
        for (id, state) in states {
            let point = number(&state["point"]);
            let count = list(&rules["milestones"][id])
                .iter()
                .filter(|row| {
                    let reward = text(&row["id"]);
                    !reward.is_empty()
                        && row["need"].as_i64().is_some_and(|need| point >= need)
                        && !configured(&state["got"], reward)
                })
                .count();
            if count > 0 {
                self.claim(
                    format!("里程碑 {id} ×{count}"),
                    "/activity/rewardAllMilestone",
                    json!({"activityId": id}),
                );
            }
        }
    }

    fn all_player(&mut self, activity: &Value, rules: &Value, now: i64) {
        for (id, state) in entries(&activity["CHECKIN_ALL_PLAYER"]) {
            let config = &rules["checkinAllPlayer"][id];
            if !config.is_object() {
                continue;
            }
            let days = list(&config["days"]);
            if days.is_empty() {
                self.notes
                    .push(format!("全服签到 {id} 没有签到日配置，跳过"));
                continue;
            }
            if !self.open(rules, id, now) {
                continue;
            }
            for day in unclaimed(state).map(|index| index + 1) {
                if days.iter().any(|v| v == day) {
                    self.claim(
                        format!("全服签到 {id} 第 {day} 天"),
                        "/activity/checkinAllPlayer/getActivityCheckInReward",
                        json!({"activityId": id, "index": day}),
                    );
                }
            }
        }
        for (id, state) in entries(&activity["CHECKIN_ALL_PLAYER"]) {
            for (key, row) in entries(&rules["checkinAllPlayerBhvs"][id]) {
                let behavior = row["allBehaviorId"].as_str().unwrap_or(key);
                if state["allRewardStatus"][behavior] != 1 || !self.open(rules, id, now) {
                    continue;
                }
                if let Some(need) = row["need"].as_i64() {
                    if !state["allRecord"][behavior]
                        .as_i64()
                        .is_some_and(|value| value >= need)
                    {
                        self.notes.push(format!(
                            "全服行为 {id}/{behavior} 累计值缺失或未达 {need}，按可领状态领取"
                        ));
                    }
                }
                self.claim(
                    format!("全服行为奖励 {id} {behavior}"),
                    "/activity/checkinAllPlayer/getAllBehaviorReward",
                    json!({"activityId": id, "allBehaviorId": behavior}),
                );
            }
        }
    }

    fn versus(&mut self, activity: &Value, rules: &Value, now: i64) {
        for (id, state) in entries(&activity["CHECKIN_VS"]) {
            let config = &rules["checkinVs"][id];
            let (Some(signed), Some(available)) =
                (state["signedCnt"].as_i64(), state["availSignCnt"].as_i64())
            else {
                continue;
            };
            if !config.is_object() || available <= 0 {
                continue;
            }
            let total = number(&config["totalDays"]);
            let finished = total > 0 && number(&state["actDay"]) > total;
            let can_vote = state["canVote"] == true || state["canVote"] == 1;
            let can_sign = signed < available && (!can_vote || finished);
            let vote_reward = finished && state["voteRewardState"] == 1;
            if !can_sign && !vote_reward {
                if can_vote && !finished {
                    self.notes
                        .push(format!("签到对决 {id} 需先在客户端投票，跳过"));
                }
                continue;
            }
            let days = list(&config["days"]);
            if !days.is_empty() && !days.iter().any(|day| day == signed + 1) {
                continue;
            }
            if self.open(rules, id, now) {
                self.claim(
                    format!("签到对决 {id}（不投票）"),
                    "/actcheckinvs/sign",
                    json!({"actId": id, "tasteChoice": 0}),
                );
            }
        }
    }

    fn limited(&mut self, activity: &Value, rules: &Value, now: i64) {
        for (id, state) in entries(&activity["UNIQUE_ONLY"]) {
            if configured(&rules["uniqueOnly"], id)
                && active(&state["reward"])
                && self.open(rules, id, now)
            {
                self.claim(
                    format!("唯一登录奖励 {id}"),
                    "/activity/loginOnlyUnique/getReward",
                    json!({"activityId": id}),
                );
            }
        }
        for (id, entry) in entries(&activity["SWITCH_ONLY"]) {
            let state = if entry["rewards"].is_object() {
                &entry["rewards"]
            } else {
                entry
            };
            for reward in strings(&rules["switchOnly"][id]["rewards"]) {
                if state[reward] == 1 && self.open(rules, id, now) {
                    self.claim(
                        format!("开关奖励 {id} {reward}"),
                        "/activity/getSwitchOnlyReward",
                        json!({"activityId": id, "reward": reward}),
                    );
                }
            }
        }
        for (id, state) in entries(&activity["CHECKIN_VIDEO"]) {
            if !configured(&rules["checkinVideo"], id) {
                continue;
            }
            for (index, flag) in list(&state["history"]).iter().enumerate() {
                if flag.as_f64().is_some_and(|n| n != 0.0) && self.open(rules, id, now) {
                    self.claim(
                        format!("视频签到 {id} 第 {} 档", index + 1),
                        "/activity/getActivityCheckInVideoReward",
                        json!({"activityId": id, "index": index}),
                    );
                }
            }
        }
        for (id, state) in entries(&activity["BLESS_ONLY"]) {
            if !configured(&rules["blessOnly"], id) {
                continue;
            }
            let festivals = list(&state["festivalHistory"])
                .iter()
                .enumerate()
                .filter_map(|(index, row)| (row["state"] == 1).then_some((index, 1, "节日干员")));
            for (index, festival, label) in
                unclaimed(state).map(|i| (i, 0, "签到")).chain(festivals)
            {
                if !self.open(rules, id, now) {
                    break;
                }
                self.claim(
                    format!("新春祝福 {id} 第 {} 档（{label}）", index + 1),
                    "/activity/actBlessOnly/getCheckInReward",
                    json!({"activityId": id, "index": index, "isFestival": festival}),
                );
            }
        }
    }

    fn type_milestones(&mut self, activity: &Value, rules: &Value, now: i64) {
        for (kind, field, path, label) in [
            (
                "TYPE_ACT3D0",
                "act3d0Milestones",
                "/activity/typeAct3d0/getMilestoneReward",
                "熔炉祭典",
            ),
            (
                "TYPE_ACT4D0",
                "act4d0Milestones",
                "/activity/typeAct4d0/getReward",
                "剧情",
            ),
            (
                "TYPE_ACT5D0",
                "act5d0Milestones",
                "/activity/typeAct5d0/getReward",
                "剧情",
            ),
        ] {
            for (id, state) in entries(&activity[kind]) {
                let config = &rules[field][id];
                let (rows, points, got) = if kind == "TYPE_ACT5D0" {
                    let token = text(&config["tokenId"]);
                    if token.is_empty() {
                        if !list(&config["list"]).is_empty() {
                            self.notes
                                .push(format!("剧情里程碑 {id} 缺少点数代币，跳过"));
                        }
                        continue;
                    }
                    let reward = &state["point_reward"];
                    (
                        list(&config["list"]),
                        number(&reward["points"][token]),
                        &reward["got"],
                    )
                } else {
                    let milestone = &state["milestone"];
                    (
                        list(config),
                        number(&milestone["point"]),
                        &milestone["rewards"],
                    )
                };
                if rows.is_empty() || !self.open(rules, id, now) {
                    continue;
                }
                let mut skipped = 0;
                for row in rows {
                    if kind == "TYPE_ACT3D0"
                        && row["type"] == 1
                        && text(&state["faction"]).is_empty()
                    {
                        skipped += 1;
                        continue;
                    }
                    let reward = text(&row["id"]);
                    if !row["need"].as_i64().is_some_and(|need| points >= need)
                        || row["isBonus"] == 1
                        || active(&got[reward])
                        || got[reward].is_object()
                    {
                        continue;
                    }
                    self.claim(
                        format!("{label}里程碑 {id} {reward}"),
                        path,
                        json!({"activityId": id, "rewardId": reward}),
                    );
                }
                if skipped > 0 {
                    self.notes.push(format!(
                        "熔炉祭典 {id} 尚未选阵营，跳过 {skipped} 条阵营奖励"
                    ));
                }
            }
        }
        for (id, state) in entries(&activity["TYPE_ACT42D0"]) {
            let rows = list(&rules["act42d0Milestones"][id]);
            if rows.is_empty() || !self.open(rules, id, now) {
                continue;
            }
            let points = number(&state["milestone"]);
            let ids: Vec<_> = rows
                .iter()
                .filter_map(|row| {
                    let reward = row["id"].as_str()?;
                    (points >= row["need"].as_i64()?
                        && !configured(&state["milestoneRecv"], reward))
                    .then_some(reward)
                })
                .collect();
            if !ids.is_empty() {
                self.claim(
                    format!("拟构战场里程碑 {id} ×{}", ids.len()),
                    "/activity/act42d0/recvMilestone",
                    json!({"actId": id, "milestones": ids}),
                );
            }
        }
    }

    fn reward_only(&mut self, activity: &Value, rules: &Value, choices: &Value, now: i64) {
        let bucket = if activity["REWARD_ONLY"].is_null() {
            &activity["rewardOnlyList"]
        } else {
            &activity["REWARD_ONLY"]
        };
        for (id, state) in entries(bucket) {
            if !state.is_object() || !text(&state["hit"]).trim().is_empty() {
                continue;
            }
            let config = &rules["rewardOnly"][id];
            if !config.is_object() {
                self.notes.push(format!("奖励直领 {id} 缺少配置，跳过"));
                continue;
            }
            if number(&config["claimStartTime"]) > now {
                self.notes.push(format!("奖励直领 {id} 尚未开始，跳过"));
                continue;
            }
            let choice = text(&state["choice"]).trim();
            let pool = if choice.is_empty() {
                text(&choices[id]).trim()
            } else {
                choice
            };
            if pool.is_empty() {
                self.notes.push(format!("奖励直领 {id} 为不可逆随机奖励，请在客户端选择队列或配置 activity.rewardOnlyPools.{id}"));
                continue;
            }
            let pools: Vec<_> = list(&config["pools"])
                .iter()
                .filter(|p| !text(&p["poolId"]).is_empty())
                .collect();
            let chosen = pools.iter().find(|p| p["poolId"] == pool);
            if !pools.is_empty() && chosen.is_none() {
                self.notes
                    .push(format!("奖励直领 {id} 的队列 {pool} 不在配置中，跳过"));
                continue;
            }
            let name = chosen.map_or("", |p| text(&p["poolName"]));
            self.claim(
                format!("奖励直领 {id}（队列 {pool} {name}）"),
                "/activity/actRewardOnly/getReward",
                json!({"activityId": id, "poolId": pool}),
            );
        }
    }

    fn newspapers(&mut self, activity: &Value, rules: &Value, now: i64) {
        for (id, state) in entries(&activity["TYPE_ACT55SIDE"]) {
            let config = &rules["newspapers"][id];
            if !config.is_object() {
                if entries(&state["newspaperMap"]).next().is_some() {
                    self.notes.push(format!("报纸活动 {id} 缺少版面配置，跳过"));
                }
                continue;
            }
            if !self.open(rules, id, now) {
                continue;
            }
            for (paper_id, entry) in entries(&state["newspaperMap"]) {
                let paper = &config["newspapers"][paper_id];
                if !paper.is_object() {
                    continue;
                }
                if entry["state"] == 2 {
                    self.notes.push(format!(
                        "报纸 {id}/{paper_id} 已领基础奖励，补领进阶奖励未经验证，跳过"
                    ));
                    continue;
                }
                if entry["state"] != 1 {
                    continue;
                }
                let Some((cards, score)) = best_hand(paper, config) else {
                    self.notes
                        .push(format!("报纸 {id}/{paper_id} 缺少手牌或版面配置，跳过"));
                    continue;
                };
                let title = text(&paper["stageName"]).trim();
                let name = if title.is_empty() { paper_id } else { title };
                self.claim(
                    format!(
                        "报纸排版 {id} {name}（手牌 {}，预期销量 {score}）",
                        cards.join("/")
                    ),
                    "/activity/act55side/settleGame",
                    json!({"activityId": id, "newspaperId": paper_id, "cardList": cards}),
                );
            }
        }
    }

    fn open_server(&mut self, open: &Value) {
        let chain = &open["chainLogin"];
        if active(&chain["isAvailable"]) {
            for index in unclaimed(chain) {
                if index == 6 {
                    self.claim(
                        "开服连续签到终奖",
                        "/activity/getChainLogInFinalRewards",
                        json!({}),
                    );
                } else {
                    self.claim(
                        format!("开服连续签到第 {} 档", index + 1),
                        "/activity/getChainLogInReward",
                        json!({"index": index}),
                    );
                }
            }
        }
        if active(&open["checkIn"]["isAvailable"]) {
            for index in unclaimed(&open["checkIn"]) {
                self.claim(
                    format!("开服累计签到第 {} 档", index + 1),
                    "/activity/getOpenServerCheckInReward",
                    json!({"index": index}),
                );
            }
        }
    }

    fn build(ctx: &Context, rules: &Value) -> Self {
        let mut plan = Self::default();
        let activity = &ctx.data["activity"];
        let now = ctx.now();
        if active(&ctx.data["checkIn"]["canCheckIn"]) {
            plan.claim("每日签到", "/user/checkIn", json!({}));
        }
        plan.attendance(activity, rules);
        plan.collections(activity, rules);
        plan.all_player(activity, rules, now);
        plan.versus(activity, rules, now);
        plan.limited(activity, rules, now);
        plan.type_milestones(activity, rules, now);
        plan.reward_only(
            activity,
            rules,
            &ctx.config["activity"]["rewardOnlyPools"],
            now,
        );
        plan.newspapers(activity, rules, now);
        plan.open_server(&ctx.data["openServer"]);
        plan
    }
}

fn best_hand<'a>(paper: &'a Value, config: &Value) -> Option<(Vec<&'a str>, i64)> {
    let fixed: Vec<_> = strings(&paper["fixedReportIdList"]).collect();
    if fixed.is_empty() {
        return None;
    }
    let slots = match number(&paper["initEmptySlot"]) {
        0 => fixed.len(),
        count => count.max(1) as usize,
    };
    let tags: BTreeSet<_> = fixed
        .iter()
        .filter_map(|&key| config["fixedReports"][key]["tag"].as_str())
        .filter(|tag| !tag.is_empty())
        .collect();
    let scores = &config["scores"];
    let cards: Vec<_> = strings(&paper["initCardIdList"])
        .map(|id| {
            let hand = &config["handReports"][id];
            let matches = |field: &str| {
                strings(&hand[field])
                    .filter(|tag| tags.contains(tag))
                    .count() as i64
            };
            let score = number(&scores["handBasicScore"])
                + number(&scores["handPositiveScore"]) * matches("positive")
                - number(&scores["handNegativeScore"]) * matches("negative");
            (id, score)
        })
        .collect();
    if slots > cards.len() {
        return None;
    }
    let cap = paper["maxScore"]
        .as_i64()
        .filter(|&n| n > 0)
        .unwrap_or(i64::MAX);
    let mut indices: Vec<_> = (0..slots).collect();
    let mut best: Option<(Vec<&str>, i64)> = None;
    loop {
        let score = indices
            .iter()
            .map(|&index| cards[index].1)
            .sum::<i64>()
            .min(cap);
        let hand: Vec<_> = indices.iter().map(|&index| cards[index].0).collect();
        if best.as_ref().map_or(true, |(current, high)| {
            score > *high || (score == *high && hand < *current)
        }) {
            best = Some((hand, score));
        }
        let Some(next) = (0..slots)
            .rev()
            .find(|&i| indices[i] < cards.len() - slots + i)
        else {
            break;
        };
        indices[next] += 1;
        for i in next + 1..slots {
            indices[i] = indices[i - 1] + 1;
        }
    }
    best
}

fn unavailable(error: &anyhow::Error) -> bool {
    let message = format!("{error:#}").to_ascii_lowercase();
    message.contains("http 404")
        || message.contains("404 not found")
        || (has_code(&message, "5847") && message.contains("not available"))
        || message.contains("activity is not available")
}

pub(crate) fn checkin(ctx: &mut Context) -> Result<String> {
    let plan = Plan::build(ctx, table("activities")?);
    for note in plan.notes {
        ctx.detail(note);
    }
    let count = plan.claims.len();
    if count == 0 {
        return Ok("没有可领的签到或活动奖励".into());
    }
    if ctx.dry {
        for claim in plan.claims {
            ctx.detail(format!("[演练] {}", claim.label));
        }
        return Ok(format!("[演练] 计划领取 {count} 项签到或活动奖励"));
    }
    let items = table("item_table")?;
    let mut received = BTreeSet::new();
    let mut claimed = 0;
    let mut skipped = 0;
    let mut failed = 0;
    for Claim { label, path, body } in plan.claims {
        ctx.checkpoint()?;
        let response = match ctx.post(path, body) {
            Ok(response) => response,
            Err(error) if unavailable(&error) => {
                skipped += 1;
                ctx.detail(format!("{label} 活动已不可用，跳过"));
                continue;
            }
            Err(error) => {
                failed += 1;
                ctx.detail(format!("{label} 领取失败（{error}）"));
                continue;
            }
        };
        claimed += 1;
        if path == "/activity/actRewardOnly/getReward" {
            if let Some(id) = response["charGet"]["charId"].as_str() {
                let name = table("character_table")?[id]["name"].as_str().unwrap_or(id);
                ctx.detail(format!("奖励直领获得干员 {name}"));
            }
        }
        if path == "/activity/act55side/settleGame" {
            if let Some(score) = response["score"].as_i64() {
                ctx.detail(format!("排版完成，销量 {score}"));
            }
        }
        let rewards = collect_items(&response, false);
        if rewards.is_empty() {
            ctx.detail(label);
        } else {
            ctx.detail(format!("{label} → {}", describe(&rewards, items)));
            received.extend(rewards.into_keys());
        }
    }
    let mut summary = Vec::new();
    if claimed > 0 {
        summary.push(format!(
            "领取 {claimed} 项奖励（共 {} 类物品）",
            received.len()
        ));
    }
    if skipped > 0 {
        summary.push(format!("{skipped} 项活动已不可用"));
    }
    if failed > 0 {
        summary.push(format!("{failed} 项领取失败"));
        bail!("{}", summary.join("，"));
    }
    Ok(summary.join("，"))
}
