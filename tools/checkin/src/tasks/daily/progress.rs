use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, Result};
use serde_json::{json, Value};

use super::{collect_items, describe, entries, list, number, strings, table, text, Context};

fn ready(mission: &Value) -> bool {
    let progress = list(&mission["progress"]);
    mission["state"] == 2 && !progress.is_empty() && progress.iter().all(|step| {
        matches!((step["target"].as_i64(), step["value"].as_i64()), (Some(target), Some(value)) if target > 0 && value >= target)
    })
}

struct Claim {
    label: String,
    path: &'static str,
    body: Value,
}

fn team_claims(data: &Value, rules: &Value, claims: &mut Vec<Claim>) -> Result<()> {
    let Some(claimed) = data["collectionReward"]["team"].as_object() else {
        return Ok(());
    };
    let eligible: BTreeSet<_> = strings(&rules["eligible"]).collect();
    let mut best = BTreeMap::<_, i64>::new();
    for (_, char) in entries(&data["troop"]["chars"]) {
        let id = text(&char["charId"]);
        if eligible.contains(id) {
            if let Some(points) = char["favorPoint"].as_f64() {
                let current = best.entry(id).or_default();
                *current = (*current).max(points.floor() as i64);
            }
        }
    }
    if best.is_empty() {
        return Ok(());
    }
    let characters = table("character_table")?;
    let points = list(&table("trust-points")?["points"]);
    let mut totals = BTreeMap::<_, i64>::new();
    for (id, favor) in best {
        let meta = &characters[id];
        let percent = points
            .partition_point(|row| number(&row[0]) <= favor)
            .checked_sub(1)
            .map_or(0, |index| number(&points[index][1]));
        let mut powers = BTreeSet::new();
        for field in ["nationId", "groupId", "teamId"] {
            for entry in [&meta[field], &meta["mainPower"][field]] {
                if let Some(team) = entry.as_str().filter(|s| !s.is_empty()) {
                    powers.insert(team);
                }
            }
        }
        for team in powers {
            *totals.entry(team).or_default() += percent;
        }
    }
    for row in list(&rules["teams"]) {
        let team = text(&row["teamId"]);
        let reward = text(&row["rewardId"]);
        if !claimed.contains_key(reward)
            && totals.get(team).copied().unwrap_or(0) >= number(&row["favorPoint"])
        {
            claims.push(Claim {
                label: format!("势力信赖 {team}（{reward}）"),
                path: "/user/receiveTeamCollectionReward",
                body: json!({"rewardId": reward}),
            });
        }
    }
    Ok(())
}

fn progress_plan(data: &Value, rules: &Value, now: i64) -> Result<Vec<Claim>> {
    let mut claims = Vec::new();
    let count = |kind: &str| {
        entries(&data["mission"]["missions"][kind])
            .filter(|(_, task)| ready(task))
            .count()
    };
    let (main, sub) = (count("MAIN"), count("SUB"));
    if main + sub > 0 {
        claims.push(Claim {
            label: format!("任务批领（主线 {main}、支线 {sub} 条进度达标）"),
            path: "/mission/autoConfirmMissions",
            body: json!({"type": "MAIN"}),
        });
    }
    let checkin = &data["checkIn"];
    if let (Some(level), Some(days), Some(claimed)) = (
        data["status"]["level"].as_i64(),
        checkin["showCount"].as_i64(),
        checkin["longTermRecvRecord"].as_object(),
    ) {
        for row in list(&rules["checkins"]) {
            let group = text(&row["groupId"]);
            let threshold = number(&row["days"]);
            if now >= number(&row["startTs"])
                && level >= number(&row["level"])
                && days >= threshold
                && !claimed.contains_key(group)
            {
                claims.push(Claim {
                    label: format!("长期签到 {threshold} 天"),
                    path: "/user/recvLongTermCheckInReward",
                    body: json!({"groupId": group}),
                });
            }
        }
    }
    team_claims(data, rules, &mut claims)?;
    Ok(claims)
}

enum Confirmation<'a> {
    Items,
    Missions(&'a [&'a str]),
    Group(&'a str),
    Period {
        kind: &'a str,
        id: &'a str,
        field: &'a str,
        balance: i64,
    },
}

impl Confirmation<'_> {
    fn matches(&self, data: &Value) -> bool {
        let mission = &data["mission"];
        match self {
            Self::Items => true,
            Self::Missions(ids) => ids
                .iter()
                .all(|&id| mission["missions"]["GUIDE"][id]["state"] == 3),
            Self::Group(group) => mission["missionGroups"][*group] == 1,
            Self::Period {
                kind,
                id,
                field,
                balance,
            } => {
                let rewards = &mission["missionRewards"];
                rewards["rewards"][*kind][*id] == 1 && rewards[*field] == *balance
            }
        }
    }
}

#[derive(Default)]
struct Progress {
    total: usize,
    received: usize,
    failures: usize,
}

impl Progress {
    fn submit(
        &mut self,
        ctx: &mut Context,
        claim: Claim,
        confirmation: Confirmation<'_>,
        names: &Value,
    ) -> bool {
        self.total += 1;
        let Claim { label, path, body } = claim;
        if ctx.dry {
            ctx.detail(format!("[演练] {label}"));
            return false;
        }
        let response = match ctx.post(path, body) {
            Ok(response) => response,
            Err(error) => {
                self.failures += 1;
                ctx.detail(format!("{label} 领取失败（{error}）"));
                return false;
            }
        };
        if !confirmation.matches(&ctx.data) {
            self.failures += 1;
            ctx.detail(format!("{label} 未确认领取状态，请同步后核对"));
            return false;
        }
        let items = collect_items(&response, true);
        if !items.is_empty() {
            ctx.detail(format!("{label} → {}", describe(&items, names)));
        } else if matches!(confirmation, Confirmation::Items) {
            ctx.detail(format!("{label} 未返回奖励"));
            return false;
        } else {
            ctx.detail(format!("{label} 已确认领取"));
        }
        self.received += 1;
        true
    }

    fn guides(&mut self, ctx: &mut Context, rules: &Value, names: &Value) {
        for row in list(&rules["guides"]) {
            let group = text(&row["groupId"]);
            let previous = text(&row["previous"]);
            let label = text(&row["shortName"]);
            let stage = text(&row["stage"]);
            let mission = &ctx.data["mission"];
            let Some(groups) = mission["missionGroups"].as_object() else {
                return;
            };
            let tasks = &mission["missions"]["GUIDE"];
            if !tasks.is_object()
                || (!previous.is_empty() && groups.get(previous).and_then(Value::as_i64) != Some(1))
            {
                return;
            }
            match groups.get(group) {
                Some(v) if v == 1 => continue,
                Some(v) if v != 0 => return,
                _ => {}
            }
            if !stage.is_empty() && number(&ctx.data["dungeon"]["stages"][stage]["state"]) < 2 {
                return;
            }
            let ids: Vec<_> = strings(&row["ids"])
                .filter(|&id| ready(&tasks[id]))
                .collect();
            if !ids.is_empty() {
                let claim = Claim {
                    label: format!("见习任务{label}（{} 条）", ids.len()),
                    path: "/mission/confirmMissionList",
                    body: json!({"missionIds": ids}),
                };
                if !self.submit(ctx, claim, Confirmation::Missions(&ids), names) {
                    return;
                }
            }
            let mission = &ctx.data["mission"];
            if !strings(&row["ids"]).all(|id| mission["missions"]["GUIDE"][id]["state"] == 3) {
                return;
            }
            let Some(groups) = mission["missionGroups"].as_object() else {
                return;
            };
            match groups.get(group) {
                Some(v) if v == 1 => continue,
                Some(v) if v != 0 => return,
                _ => {}
            }
            let claim = Claim {
                label: format!("见习任务{label}奖励"),
                path: "/mission/confirmMissionGroup",
                body: json!({"missionGroupId": group}),
            };
            if !self.submit(ctx, claim, Confirmation::Group(group), names) {
                return;
            }
        }
    }

    fn periods(&mut self, ctx: &mut Context, rules: &Value, names: &Value) {
        for (kind, field, label) in [
            ("DAILY", "dailyPoint", "日常"),
            ("WEEKLY", "weeklyPoint", "周常"),
        ] {
            for (id, cost) in period_plan(&ctx.data, &rules[kind], kind, field, ctx.now()) {
                if !ctx.dry
                    && period_plan(&ctx.data, &rules[kind], kind, field, ctx.now())
                        .first()
                        .map(|r| r.0)
                        != Some(id)
                {
                    break;
                }
                let balance = number(&ctx.data["mission"]["missionRewards"][field]) - cost;
                let claim = Claim {
                    label: format!("{label}档位 {id}（消耗 {cost} 任务点数）"),
                    path: "/mission/exchangeMissionRewards",
                    body: json!({"targetRewardsId": id}),
                };
                let confirmed = Confirmation::Period {
                    kind,
                    id,
                    field,
                    balance,
                };
                if !self.submit(ctx, claim, confirmed, names) && !ctx.dry {
                    break;
                }
            }
        }
    }
}

fn period_plan<'a>(
    data: &Value,
    groups: &'a Value,
    kind: &str,
    field: &str,
    now: i64,
) -> Vec<(&'a str, i64)> {
    let rewards = &data["mission"]["missionRewards"];
    let mut points = number(&rewards[field]);
    let Some(states) = rewards["rewards"][kind].as_object() else {
        return Vec::new();
    };
    // 北京时间凌晨四点换期，相邻日期可能复用相同档位。
    let day = |ts: i64| (ts + 4 * 3600).div_euclid(86400);
    if points <= 0 || data["status"]["lastRefreshTs"].as_i64().map(day) != Some(day(now)) {
        return Vec::new();
    }
    let weekday = (day(now) + 3).rem_euclid(7) + 1;
    let Some(group) = list(groups).iter().find(|group| {
        number(&group["start"]) <= now
            && now <= number(&group["end"])
            && (kind != "DAILY" || list(&group["days"]).iter().any(|day| day == weekday))
    }) else {
        return Vec::new();
    };
    let tiers = list(&group["tiers"]);
    if states.len() != tiers.len()
        || !tiers.iter().all(|tier| {
            matches!(
                states.get(text(&tier["id"])).and_then(Value::as_i64),
                Some(0 | 1)
            )
        })
    {
        return Vec::new();
    }
    let mut plan = Vec::new();
    for tier in tiers {
        let id = text(&tier["id"]);
        let cost = number(&tier["cost"]);
        if states[id] == 1 {
            continue;
        }
        if points < cost {
            break;
        }
        plan.push((id, cost));
        points -= cost;
    }
    plan
}

pub(crate) fn progress_rewards(ctx: &mut Context) -> Result<String> {
    if !matches!(ctx.region.as_str(), "cn" | "bilibili") {
        return Ok("进度奖励仅适用官服和 B 服，已跳过".into());
    }
    let rules = table("extraRewardRules")?;
    let periods = table("periodRewardRules")?;
    let names = table("item_table")?;
    let mut progress = Progress::default();
    for claim in progress_plan(&ctx.data, rules, ctx.now())? {
        progress.submit(ctx, claim, Confirmation::Items, names);
    }
    progress.guides(ctx, rules, names);
    progress.periods(ctx, periods, names);
    let Progress {
        total,
        received,
        failures,
    } = progress;
    if total == 0 {
        return Ok("未发现达标的进度奖励".into());
    }
    if ctx.dry {
        return Ok(format!("[演练] 计划补领 {total} 批进度奖励"));
    }
    let summary = format!("进度奖励共 {total} 批，收到 {received} 批");
    if failures > 0 {
        bail!("{summary}，失败 {failures} 批");
    }
    Ok(summary)
}
