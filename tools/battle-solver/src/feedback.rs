use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Cell, Operator, input,
    practice::{Sealed, digest, read_sealed},
    simulation::Outcome,
};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    attempt_id: String,
    plan_id: String,
    initial_sha256: String,
    action_sha256: String,
    battle_id: String,
    seed: i64,
    elapsed_ms: u64,
    cause: String,
    first_divergence: Value,
    first_leak: Value,
    deployments: Vec<Deployment>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Deployment {
    char_id: String,
    timestamp: f64,
    #[serde(flatten)]
    cell: Cell,
}

#[derive(Default)]
pub struct Feedback {
    pub failures: Vec<Failure>,
    excluded: BTreeSet<String>,
    weak_sites: BTreeMap<String, BTreeSet<Cell>>,
    delays: BTreeMap<usize, Vec<Delay>>,
    blocked: BTreeMap<Cell, Vec<Vec<(String, Cell)>>>,
    token_sites: BTreeMap<String, BTreeSet<Cell>>,
    token_conflicts: BTreeMap<Cell, BTreeSet<String>>,
}

struct Delay {
    char_id: String,
    skill: bool,
    at: f64,
    missing_dp: f64,
}

// 同一题面下只比较实际动作与出场干员的技能，忽略目录、搜索参数和未上场的候补。
fn action_digest(actions: &[Value], skills: &BTreeMap<&str, i64>) -> String {
    let steps: Vec<_> = actions
        .iter()
        .map(|a| {
            let id = a["charId"].as_str().unwrap_or_default();
            json!([
                a["type"],
                id,
                skills.get(id),
                a["at"].as_f64(),
                a["row"],
                a["col"],
                a["direction"]
            ])
        })
        .collect();
    digest(&serde_json::to_vec(&steps).expect("动作可序列化"))
}

impl Feedback {
    pub fn load(paths: &[PathBuf], problem: &Value, request: &Value) -> Result<Self> {
        let mut feedback = Self::default();
        let mut seen = BTreeSet::new();
        for path in paths {
            let prior = read_sealed(path.parent().context("反馈目录缺少上级求解记录")?)?;
            for key in [
                "stageId",
                "difficulty",
                "levelId",
                "levelSha256",
                "rosterSha256",
                "constraints",
                "contentHash",
            ] {
                ensure!(prior.problem[key] == problem[key], "反馈题面不一致：{key}");
            }
            for key in [
                "goal",
                "estimateFragments",
                "maxSquad",
                "maxActions",
                "maxSeconds",
                "windowTicks",
            ] {
                ensure!(prior.request[key] == request[key], "反馈条件不一致：{key}");
            }
            let failure = Failure::read(path, &prior)
                .with_context(|| format!("无效的演习反馈 {}", path.display()))?;
            if let Some(sha) = prior.problem.get("feedbackSha256") {
                let history: Vec<Failure> =
                    serde_json::from_value(prior.report["feedback"].clone())?;
                ensure!(
                    *sha == digest(&serde_json::to_vec(&history)?),
                    "已封存的反馈历史不一致"
                );
                for old in history {
                    if seen.insert(old.attempt_id.clone()) {
                        feedback.add(old);
                    }
                }
            }
            if seen.insert(failure.attempt_id.clone()) {
                feedback.add(failure);
            }
        }
        Ok(feedback)
    }

    fn add(&mut self, failure: Failure) {
        self.excluded.insert(failure.action_sha256.clone());
        let divergence = &failure.first_divergence;
        let action = &divergence["expected"];
        if action["type"] == "deploy"
            && (failure.cause == "occupied" || failure.cause == "operation")
        {
            if let Ok(tile) = serde_json::from_value::<Cell>(action.clone()) {
                // token 和干员 ID 的代号相同仅作为选位线索，不据此判定部署非法。
                if let Some(token) = divergence["occupiedBy"]
                    .as_str()
                    .filter(|t| t.starts_with("token_"))
                {
                    for d in &failure.deployments {
                        if d.char_id
                            .split('_')
                            .nth(2)
                            .is_some_and(|code| token.split('_').nth(2) == Some(code))
                        {
                            self.token_conflicts
                                .entry(tile)
                                .or_default()
                                .insert(d.char_id.clone());
                            self.token_sites
                                .entry(d.char_id.clone())
                                .or_default()
                                .insert(d.cell);
                        }
                    }
                }
                let prefix = failure
                    .deployments
                    .iter()
                    .map(|d| (d.char_id.clone(), d.cell))
                    .collect();
                self.blocked.entry(tile).or_default().push(prefix);
            }
        }
        if matches!(
            failure.cause.as_str(),
            "cost" | "deployWindow" | "skillWindow"
        ) {
            let missing_dp = divergence["requiredCost"]
                .as_f64()
                .zip(divergence["cost"].as_f64())
                .map_or(0.0, |(need, have)| (need - have).max(0.0));
            let index = divergence["actionIndex"].as_u64().unwrap_or_default() as usize;
            self.delays.entry(index).or_default().push(Delay {
                char_id: action["charId"].as_str().unwrap_or_default().to_owned(),
                skill: action["type"] == "skill",
                at: action["at"].as_f64().unwrap_or_default(),
                missing_dp,
            });
        }
        // 首漏之后才上场的干员没有参与这次防守，不能据此降低其选位评分。
        let until = failure.first_leak["time"].as_f64().unwrap_or(f64::INFINITY);
        if matches!(failure.cause.as_str(), "settlement" | "replayDefeat")
            || !failure.first_leak.is_null()
        {
            for deploy in &failure.deployments {
                if deploy.timestamp <= until {
                    self.weak_sites
                        .entry(deploy.char_id.clone())
                        .or_default()
                        .insert(deploy.cell);
                }
            }
        }
        self.failures.push(failure);
    }

    pub fn summary(&self) -> Value {
        let mut causes = BTreeMap::new();
        let mut elapsed_ms = 0u64;
        for failure in &self.failures {
            *causes.entry(&failure.cause).or_insert(0usize) += 1;
            elapsed_ms = elapsed_ms.saturating_add(failure.elapsed_ms);
        }
        json!({
            "failedAttempts": self.failures.len(), "failureCounts": causes,
            "failedAttemptMs": elapsed_ms, "excludedPlans": self.excluded.len()
        })
    }

    // A previously occupied tile may be free with a different opening.
    pub fn blocked_after(
        &self,
        tile: Cell,
        choices: &[crate::model::Deploy],
        roster: &[Operator],
    ) -> bool {
        self.blocked.get(&tile).is_some_and(|prefixes| {
            prefixes.iter().any(|prefix| {
                prefix.len() == choices.len()
                    && prefix
                        .iter()
                        .zip(choices)
                        .all(|((id, cell), d)| *cell == d.cell && *id == roster[d.operator].char_id)
            })
        })
    }

    // 换过开局后陷阱仍可能占据同格，优先在疑似来源上场前部署或改用其他格。
    pub fn tile_weight(
        &self,
        tile: Cell,
        choices: &[crate::model::Deploy],
        roster: &[Operator],
    ) -> f64 {
        if self.token_conflicts.get(&tile).is_some_and(|owners| {
            choices
                .iter()
                .any(|d| owners.contains(&roster[d.operator].char_id))
        }) {
            0.05
        } else {
            1.0
        }
    }

    pub fn lost_opening(&self) -> bool {
        self.failures.iter().any(|f| f.first_leak["kills"] == 0)
    }

    // 多次开局零杀即漏怪时换首发，仍保留该干员后续上场的机会。
    pub fn opening_weight(&self, op: &Operator) -> f64 {
        let early = self
            .failures
            .iter()
            .filter(|failure| {
                failure.first_leak["kills"] == 0
                    && failure
                        .deployments
                        .first()
                        .is_some_and(|d| d.char_id == op.char_id)
            })
            .take(2)
            .count();
        match early {
            0 => 1.0,
            1 => 0.7,
            _ => 0.25,
        }
    }

    // 已执行完所有操作仍漏怪时，尝试在首漏前补一人。受限题允许退回较小的可行队。
    pub fn reinforcement(&self) -> Option<(usize, f64)> {
        self.failures.iter().rev().find_map(|failure| {
            if failure.cause == "replayDefeat" {
                // 重放终局有明确漏怪但没有首漏时刻，不能套用初战的时间。
                return Some((failure.deployments.len() + 1, f64::INFINITY));
            }
            if failure.cause != "settlement" {
                return None;
            }
            let time = failure.first_leak["time"].as_f64()?;
            let count = failure
                .deployments
                .iter()
                .filter(|d| d.timestamp < time)
                .count();
            Some((count + 1, time))
        })
    }

    pub fn site_weight(&self, op: &Operator, cell: Cell) -> f64 {
        // 同一来源在不同格子阻断过后续操作，换一名干员比继续猜陷阱落点更可靠。
        if self.token_conflicts.values().filter(|ids| ids.contains(&op.char_id)).nth(1).is_some() {
            return 0.02;
        }
        if self
            .token_sites
            .get(&op.char_id)
            .is_some_and(|sites| sites.contains(&cell))
        {
            return 0.1;
        }
        if self
            .weak_sites
            .get(&op.char_id)
            .is_some_and(|sites| sites.contains(&cell))
        {
            0.5
        } else {
            1.0
        }
    }

    pub fn ready(
        &self,
        completed: usize,
        op: &Operator,
        skill: bool,
        now: f64,
        dp_interval: f32,
    ) -> bool {
        let Some(delays) = self.delays.get(&(completed + 1)) else {
            return true;
        };
        delays.iter().all(|delay| {
            // 仅修正同一步的同一干员。费用缺口按本关回费间隔折算，未知时试延后一秒。
            delay.char_id != op.char_id
                || delay.skill != skill
                || now >= delay.at + (delay.missing_dp.ceil() * f64::from(dp_interval)).max(1.0)
        })
    }

    pub fn excludes(&self, out: &Outcome, squad: &[usize], roster: &[Operator]) -> bool {
        if self.excluded.is_empty() {
            return false;
        }
        let skills = squad
            .iter()
            .map(|&id| {
                let op = &roster[id];
                (op.char_id.as_str(), i64::from(op.skill_index))
            })
            .collect();
        self.excluded
            .contains(&action_digest(&crate::actions(out, roster), &skills))
    }
}

impl Failure {
    fn read(dir: &Path, prior: &Sealed) -> Result<Self> {
        let plan = &prior.plan;
        let attempt = input::read_json(&dir.join("attempt.json"))?;
        let result = input::read_json(&dir.join("result.json"))?;
        ensure!(
            result["status"] == "failed" && attempt["checkOnly"] == false,
            "只接受失败的演习"
        );
        let raw = fs::read(dir.join("initial.json")).context("缺少初战记录")?;
        let initial_sha256 = digest(&raw);
        ensure!(
            result
                .get("initialSha256")
                .is_none_or(|value| value == &initial_sha256),
            "初战记录摘要不一致"
        );
        let initial: Value = serde_json::from_slice(&raw)?;
        let state = &initial["state"];
        let attempt_id = attempt["attemptId"].as_str().context("缺少尝试标识")?;
        let started = attempt["startedNs"].as_str().context("缺少演习开始时间")?;
        let pid = attempt["expectedPid"]
            .as_u64()
            .context("缺少演习进程标识")?;
        ensure!(
            attempt_id == digest(format!("{}/{started}/{pid}", prior.plan_id).as_bytes()),
            "无效尝试标识"
        );
        for record in [&attempt, &result, state] {
            ensure!(
                record["planId"] == prior.plan_id && record["attemptId"] == attempt_id,
                "演习与方案标识不匹配"
            );
        }
        let actions = plan["actions"].as_array().context("缺少方案动作")?;
        ensure!(
            state["source"] == "plan"
                && state["stage"] == plan["stageId"]
                && state["difficulty"] == plan["difficulty"]
                && state["goal"] == plan["goal"]
                && state["windowTicks"] == plan["windowTicks"]
                && state["clientVersion"] == plan["clientVersion"]
                && state["plannedResVersion"] == plan["resVersion"]
                && state["plannedActions"] == actions.len(),
            "演习场次与方案不符"
        );
        let first = &state["firstDivergence"];
        let operations = state["operations"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        ensure!(
            operations.len() <= actions.len()
                && operations.iter().zip(actions).all(|(op, action)| {
                    op["charId"] == action["charId"]
                        && op["plannedTime"].as_f64() == action["at"].as_f64()
                }),
            "初战已确认动作与计划不符"
        );
        let mut divergence = first.clone();
        let cause = match (state["status"].as_str(), first["phase"].as_str()) {
            (Some("observed_finish"), None) if state["goalMet"] == true => {
                let raw = fs::read(dir.join("replay.json")).context("缺少复验结算")?;
                let sha = digest(&raw);
                ensure!(
                    result.get("replaySha256").is_none_or(|v| v == &sha),
                    "复验摘要不一致"
                );
                let replay: Value = serde_json::from_slice(&raw)?;
                let last = &replay["state"];
                let speed = attempt["speed"].as_str().context("缺少倍率")?.parse()?;
                ensure!(
                    crate::practice::replay_defeat(plan, state, last, speed),
                    "仅接受已执行完整日志且明确漏怪战败的复验"
                );
                divergence = last["firstDivergence"].clone();
                divergence["replayOutcome"] = last["replayOutcome"].clone();
                divergence["replaySha256"] = json!(sha);
                "replayDefeat"
            }
            (Some("observed_finish"), Some("settlement")) if state["goalMet"] == false => {
                ensure!(operations.len() == actions.len(), "结算反馈缺少执行记录");
                "settlement"
            }
            (Some("unconfirmed"), Some("operation"))
                if state["nativeResult"] == 2
                    && state["life"] == 0
                    && state["firstLeak"].is_object() =>
            {
                "earlyDefeat"
            }
            (Some("blocked" | "unconfirmed"), Some("operation")) => {
                let index = first["actionIndex"]
                    .as_u64()
                    .and_then(|i| i.checked_sub(1))
                    .context("缺少偏差动作序号")?;
                let action = actions.get(index as usize).context("偏差动作超出计划")?;
                let expected = &first["expected"];
                ensure!(
                    action["type"] == expected["type"]
                        && action["charId"] == expected["charId"]
                        && action["at"].as_f64() == expected["at"].as_f64(),
                    "偏差动作与计划不符"
                );
                let reason = first["reason"].as_str().context("缺少操作失败原因")?;
                let window = reason.contains("window");
                ensure!(
                    window
                        || state["status"] == "unconfirmed"
                        || reason.contains("native player operation rejected"),
                    "非战术性操作失败：{reason}"
                );
                match action["type"].as_str() {
                    Some("deploy")
                        if first["cost"]
                            .as_f64()
                            .zip(first["requiredCost"].as_f64())
                            .is_some_and(|(have, need)| have < need) =>
                    {
                        "cost"
                    }
                    Some("deploy") if first["occupiedBy"].is_string() => "occupied",
                    Some("deploy") if window => "deployWindow",
                    Some("skill") if window => "skillWindow",
                    _ => "operation",
                }
            }
            _ => bail!("仅接受初战操作或结算失败及明确的复验漏怪战败"),
        };
        let skills = plan["squad"]
            .as_array()
            .context("缺少编队")?
            .iter()
            .filter_map(|member| member["charId"].as_str().zip(member["skillIndex"].as_i64()))
            .collect();
        Ok(Self {
            attempt_id: attempt_id.to_owned(),
            plan_id: prior.plan_id.clone(),
            initial_sha256,
            action_sha256: action_digest(actions, &skills),
            battle_id: state["battleId"]
                .as_str()
                .context("缺少初战实例")?
                .to_owned(),
            seed: state["seed"].as_i64().context("缺少初战种子")?,
            elapsed_ms: result["elapsedMs"].as_u64().context("缺少实机耗时")?,
            cause: cause.into(),
            first_divergence: divergence,
            first_leak: state["firstLeak"].clone(),
            deployments: operations
                .iter()
                .filter(|a| a["op"] == 0 && a["charId"] != "trap_001_crate")
                .cloned()
                .map(serde_json::from_value)
                .collect::<Result<_, _>>()?,
        })
    }
}
