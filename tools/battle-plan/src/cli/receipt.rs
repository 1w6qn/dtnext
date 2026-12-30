use crate::FPS;
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::resources::sha256;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn text(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty())
}

fn digest(v: &Value) -> Option<&str> {
    text(v).filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

// Lua 的整数字段也可能以浮点数形式编码。
fn int(v: &Value) -> Option<i64> {
    v.as_f64()
        .filter(|n| n.fract() == 0. && n.abs() < 9_007_199_254_740_992.)
        .map(|n| n as i64)
}

fn plan_binding(
    raw: &[u8],
    plan: &Value,
    embedded: bool,
    id: &str,
) -> Result<Option<&'static str>> {
    // 桥对实际提交的字节求摘要。嵌套方案只能在重新编码后的字节确实命中时绑定。
    if !embedded {
        return Ok((raw.len() <= 262144 && sha256(raw) == id).then_some("original"));
    }
    for mut encoded in [serde_json::to_vec(plan)?, serde_json::to_vec_pretty(plan)?] {
        for ending in [b"".as_slice(), b"\n", b"\r\n"] {
            let len = encoded.len();
            encoded.extend_from_slice(ending);
            if encoded.len() <= 262144 && sha256(&encoded) == id {
                return Ok(Some("reencoded"));
            }
            encoded.truncate(len);
        }
    }
    Ok(None)
}

struct Action<'a> {
    operator: &'a str,
    op: i64,
    row: i64,
    col: i64,
    facing: Option<i64>,
    device: bool,
    at: f64,
}

fn planned(plan: &Value) -> Result<Vec<Action<'_>>> {
    let squad = plan["squad"].as_array().context("演习方案缺少阵容")?;
    let actions = plan["actions"].as_array().context("演习方案缺少动作")?;
    ensure!(
        (1..=12).contains(&squad.len()) && actions.len() <= 128,
        "演习规模无效"
    );
    let mut members = BTreeMap::new();
    for m in squad {
        let name = text(&m["charId"]).context("缺少干员标识")?;
        ensure!(
            members.insert(name, m).is_none()
                && int(&m["instId"]) > Some(0)
                && [
                    "level",
                    "phase",
                    "potentialRank",
                    "favorPercent",
                    "favorBattlePhase",
                    "skillLevel",
                    "uniequipLevel"
                ]
                .iter()
                .all(|k| int(&m[*k]) >= Some(0))
                && int(&m["skillIndex"]) >= Some(-1)
                && (int(&m["skillIndex"]) == Some(-1) || text(&m["skillId"]).is_some())
                && (int(&m["uniequipLevel"]) == Some(0) || text(&m["uniequipId"]).is_some()),
            "演习阵容重复或练度信息不完整"
        );
    }
    let mut deployed = BTreeMap::new();
    let mut last = 0.;
    let mut out = Vec::new();
    for (i, a) in actions.iter().enumerate() {
        let at = a["at"]
            .as_f64()
            .filter(|&t| t >= last && t.is_finite())
            .context("演习动作时间无效")?;
        last = at;
        let operator = text(&a["charId"]).context("演习动作缺少干员标识")?;
        let device = a["type"] == "stageDeploy";
        ensure!(
            if device {
                operator == "trap_001_crate" && a["direction"] == "up" && int(&a["cost"]) >= Some(0)
            } else {
                members.contains_key(operator)
            },
            "第 {} 步未绑定预期干员或装置",
            i + 1
        );
        let (op, row, col, facing) = match a["type"].as_str() {
            Some("deploy" | "stageDeploy") => {
                let row = int(&a["row"]).context("演习部署缺少行号")?;
                let col = int(&a["col"]).context("演习部署缺少列号")?;
                ensure!(
                    row >= 0
                        && col >= 0
                        && (device || deployed.insert(operator, (row, col)).is_none()),
                    "演习部署位置无效或重复"
                );
                let facing = ["up", "right", "down", "left"]
                    .iter()
                    .position(|d| a["direction"] == *d)
                    .context("演习朝向无效")?;
                (0, row, col, Some(facing as i64))
            }
            Some("retreat" | "skill") => {
                let (row, col) = *deployed.get(operator).context("演习动作引用未部署单位")?;
                ensure!(
                    (a["row"].is_null() || int(&a["row"]) == Some(row))
                        && (a["col"].is_null() || int(&a["col"]) == Some(col)),
                    "演习动作坐标与部署位置不同"
                );
                let op = if a["type"] == "retreat" {
                    deployed.remove(operator);
                    1
                } else {
                    let m = members[operator];
                    ensure!(
                        int(&m["skillIndex"]) >= Some(0)
                            && (a["skillId"].is_null() || a["skillId"] == m["skillId"]),
                        "演习技能与编队不符"
                    );
                    2
                };
                (op, row, col, None)
            }
            _ => bail!("第 {} 步不是支持的演习操作", i + 1),
        };
        out.push(Action {
            operator,
            op,
            row,
            col,
            facing,
            device,
            at,
        });
    }
    Ok(out)
}

fn operations(
    actions: &[Action<'_>],
    logs: &[Value],
    window: i64,
    end: Option<i64>,
) -> (Vec<Value>, Option<Value>) {
    let mut rows = Vec::new();
    let mut first = None;
    let mut ids = BTreeMap::new();
    let mut last = (-1, -1, 0.);
    for (i, log) in logs.iter().enumerate() {
        let Some(a) = actions.get(i) else {
            first.get_or_insert_with(
                || json!({"phase":"operation","index":i+1,"field":"unexpected_action"}),
            );
            break;
        };
        let submitted = log["submittedTime"].as_f64();
        let stamp = log["timestamp"].as_f64();
        let latest = log["latestTime"].as_f64();
        let tick = int(&log["tick"]);
        let observed = int(&log["observedTick"]);
        let uid = int(&log["uid"]);
        let identity = uid.is_some_and(|id| {
            if a.device {
                return !ids.values().any(|&v| v == id);
            }
            if let Some(old) = ids.get(a.operator) {
                return *old == id;
            }
            if ids.values().any(|&v| v == id) {
                return false;
            }
            ids.insert(a.operator, id);
            true
        });
        let order = matches!((tick,observed,end), (Some(t),Some(o),Some(e)) if t>last.0 && t>=last.1 && o>=t && o<=e);
        let timing = matches!((submitted,stamp,latest),(Some(s),Some(t),Some(l))
            if a.at<=s && s<=t && t<=l && s>=last.2 && (l-a.at-window as f64/f64::from(FPS)).abs() < 1e-5);
        let mismatch = [
            (
                "actionIndex",
                int(&log["actionIndex"]) == Some((i + 1) as i64),
            ),
            ("op", int(&log["op"]) == Some(a.op)),
            ("charId", text(&log["charId"]) == Some(a.operator)),
            (
                "stageCard",
                log["stageCard"] == a.device || (!a.device && log["stageCard"].is_null()),
            ),
            ("operator_binding", identity),
            ("row", int(&log["row"]) == Some(a.row)),
            ("col", int(&log["col"]) == Some(a.col)),
            (
                "facing",
                a.facing.is_none() || int(&log["facing"]) == a.facing,
            ),
            (
                "plannedTime",
                log["plannedTime"]
                    .as_f64()
                    .is_some_and(|t| (t - a.at).abs() < 1e-7),
            ),
            ("observation_order", order),
            ("time_window", timing),
        ]
        .into_iter()
        .find_map(|(field, ok)| (!ok).then_some(field));
        if let Some(field) = mismatch {
            first.get_or_insert_with(
                || json!({"phase":"operation","index":i+1,"field":field,"tick":tick}),
            );
        }
        rows.push(
            json!({"index":i+1,"planned_s":a.at,"submitted_s":submitted,"timestamp_s":stamp,
            "latest_s":latest,"submitted_tick":tick,"observed_tick":observed,
            "delay_s":stamp.map(|t|t-a.at),"difference":mismatch}),
        );
        if let (Some(t), Some(o), Some(time)) = (tick, observed, stamp) {
            last = (t, o, time);
        }
    }
    (rows, first)
}

fn outcome(v: &Value, result: &str, rank: &str) -> Option<Value> {
    Some(
        json!({"result":int(&v[result])?,"rank":int(&v[rank])?,"life":int(&v["life"])?,
        "kills":int(&v["kills"])?,"leaks":int(&v["leaks"])?}),
    )
}

fn divergence(v: &Value) -> Option<Value> {
    if v.is_null() {
        return None;
    }
    let phase = text(&v["phase"])
        .filter(|p| matches!(*p, "configuration" | "operation" | "settlement" | "replay"));
    // 只保留已知的诊断类别。错误文本和实际日志可能含账号、实例号及进程细节。
    let reason = text(&v["reason"]).unwrap_or_default();
    let field = [
        ("time window", "time_window"),
        ("plan window", "time_window"),
        ("operation rejected", "rejected"),
        ("journal", "journal"),
        ("another source", "foreign_operation"),
        ("desynchronized", "desynchronized"),
        ("did not meet plan goal", "goal"),
        ("timed out", "timeout"),
        ("timeout", "timeout"),
    ]
    .into_iter()
    .find_map(|(key, code)| reason.contains(key).then_some(code));
    Some(
        json!({"phase":phase.unwrap_or("unknown"),"field":field,"tick":int(&v["tick"]),
        "index":int(&v["actionIndex"]),"cost":v["cost"].as_f64(),"required_cost":v["requiredCost"].as_f64(),
        "occupied":text(&v["occupiedBy"]).is_some()}),
    )
}

pub(super) fn review(practice_bytes: &[u8], status: &Value) -> Result<Value> {
    let file: Value = serde_json::from_slice(
        practice_bytes
            .strip_prefix(&[0xef, 0xbb, 0xbf])
            .unwrap_or(practice_bytes),
    )?;
    let embedded = file.get("practice").is_some();
    let plan = if embedded { &file["practice"] } else { &file };
    let local = &file["identity"];
    if embedded && !local.is_null() {
        ensure!(
            local["stage"] == plan["stageId"] && local["version"] == plan["resVersion"],
            "本地复验身份与内嵌演习方案不符"
        );
    }
    let window = int(&plan["windowTicks"]).context("演习缺少动作窗口")?;
    let life = int(&plan["maxLife"]).context("演习缺少初始生命")?;
    ensure!(
        plan["format"] == "dtnext-practice-v1"
            && (1..=120).contains(&window)
            && life > 0
            && matches!(text(&plan["goal"]), Some("clear" | "perfect"))
            && matches!(int(&plan["difficulty"]), Some(1 | 2))
            && ["stageId", "levelId", "clientVersion", "resVersion"]
                .iter()
                .all(|k| text(&plan[*k]).is_some()),
        "不支持的演习方案或缺少关卡与版本条件"
    );
    let actions = planned(plan)?;
    let state = text(&status["status"]).context("缺少 client-solver 状态")?;
    let formation =
        matches!(
            state,
            "formation_ready" | "formation_selected" | "formation_pending"
        ) || (state == "blocked" && status["source"].is_null() && status.get("team").is_some());
    let frame = json!({"status":"insufficient","gaps":["no_client_resource_hash","no_effective_action_frames",
        "no_continuous_unit_event_rng_frames","no_independent_frame_comparison"]});
    let mut report = json!({"format":"dtnext-practice-receipt-v1","solver_status":state,
        "stage":plan["stageId"],"level":plan["levelId"],"difficulty":plan["difficulty"],"goal":plan["goal"],
        "window_ticks":window,"window_fps":FPS,"planned_actions":actions.len(),"planned_resource_version":plan["resVersion"],
        "client_resource_checked":false,"client_verified":false,"frame_alignment":frame,
        "native":{"status":"unfinished"},"replay":{"status":"not_run"}});
    if state == "idle" {
        ensure!(
            status.as_object().is_some_and(|m| m.len() == 1),
            "空闲回执包含意外的对局信息"
        );
        report["gaps"] = json!(["no_attempt"]);
        return Ok(report);
    }
    ensure!(
        formation || status["source"] == "plan",
        "回执不是封存方案驱动的演习"
    );
    let id = digest(&status["planId"]).context("回执没有有效的方案摘要")?;
    let binding = plan_binding(practice_bytes, plan, embedded, id)?;
    report["plan_id"] = json!(id);
    report["plan_binding"] = json!(binding.unwrap_or("unbound"));
    let mut gaps = Vec::new();
    if binding.is_none() {
        gaps.push("plan_digest_not_bound");
    }
    if formation {
        ensure!(
            matches!(int(&status["team"]), Some(1..=4)),
            "编队状态缺少有效队伍编号"
        );
        gaps.push("formation_only");
        if state == "blocked" {
            report["native"]["status"] = json!("rejected");
        }
        report["gaps"] = json!(gaps);
        return Ok(report);
    }
    ensure!(
        matches!(
            state,
            "armed"
                | "running"
                | "rechecking"
                | "observed_finish"
                | "replayed_match"
                | "unconfirmed"
                | "budget_exhausted"
                | "cancelled"
                | "blocked"
                | "recheck_blocked"
        ),
        "未知的 client-solver 演习状态"
    );
    ensure!(status["experimental"] == true, "未知的原生演习回执格式");
    for (key, field) in [
        ("stage", "stageId"),
        ("clientVersion", "clientVersion"),
        ("goal", "goal"),
        ("plannedResVersion", "resVersion"),
    ] {
        ensure!(
            status[key] == plan[field],
            "回执与演习方案的 {field} 不一致"
        );
    }
    ensure!(
        int(&status["difficulty"]) == int(&plan["difficulty"])
            && int(&status["windowTicks"]) == Some(window)
            && int(&status["plannedActions"]) == Some(actions.len() as i64),
        "回执与演习方案的难度、窗口或动作总数不符"
    );
    ensure!(
        status["clientResVersionChecked"] == false,
        "回执未遵循现有客户端资源检查契约"
    );
    let attempt = digest(&status["attemptId"]).context("回执缺少有效的演习尝试标识")?;
    let battle = text(&status["battleId"]).map(|s| sha256(s.as_bytes()));
    let tick = int(&status["tick"]);
    let seed = int(&status["seed"]).filter(|n| i32::try_from(*n).is_ok());
    let missed = int(&status["missedTicks"]);
    let requested = int(&status["requestedSpeed"]);
    let speed = int(&status["searchSpeed"]);
    let logs = status["operations"]
        .as_array()
        .context("缺少原生操作列表")?;
    ensure!(
        logs.len() <= 128 && matches!(requested, Some(2 | 4 | 8 | 16 | 32)),
        "回执操作数或演习速度无效"
    );
    let (rows, mut difference) = operations(&actions, logs, window, tick);
    let diverged = divergence(&status["firstDivergence"]);
    let settlement = matches!(
        state,
        "observed_finish" | "rechecking" | "recheck_blocked" | "replayed_match"
    ) || (state == "cancelled" && status["goalMet"].is_boolean());
    if state == "armed" {
        ensure!(
            logs.is_empty() && tick.is_none() && seed.is_none() && battle.is_none(),
            "待开始演习包含意外的战斗记录"
        );
    }
    if (settlement
        || !logs.is_empty()
        || matches!(state, "running" | "budget_exhausted" | "unconfirmed"))
        && (battle.is_none() || seed.is_none() || tick < Some(0) || missed < Some(0))
    {
        gaps.push("missing_battle_seed_or_clock");
    }
    if difference.is_some() {
        gaps.push("operation_mismatch");
    }
    if logs.len() != actions.len() {
        gaps.push("actions_not_confirmed");
        if difference.is_none() && diverged.is_none() && (settlement || state == "unconfirmed") {
            difference =
                Some(json!({"phase":"operation","index":logs.len()+1,"field":"not_logged"}));
        }
    }
    let native = outcome(status, "nativeResult", "nativeRank");
    let met = native.as_ref().map(|n| {
        n["result"] == 1 && (plan["goal"] == "clear" || (n["life"] == life && n["leaks"] == 0))
    });
    let eligible = state == "observed_finish"
        && met == Some(true)
        && diverged.is_none()
        && logs.len() == actions.len();
    if status["canVerify"].as_bool() != Some(eligible) {
        gaps.push("inconsistent_replay_eligibility");
    }
    if settlement
        && (native.is_none()
            || status["goalMet"].as_bool() != met
            || speed != requested
            || int(&status["kills"]) < Some(0)
            || int(&status["leaks"]) < Some(0)
            || (state != "observed_finish" && met != Some(true)))
    {
        gaps.push("incomplete_or_inconsistent_settlement");
    }
    if settlement
        && diverged.as_ref().is_some_and(|d| {
            !(d["phase"] == "settlement" && met == Some(false)
                || d["phase"] == "replay" && state == "recheck_blocked")
        })
    {
        gaps.push("conflicting_first_divergence");
    }
    let native_state = match state {
        "blocked" => "rejected",
        "cancelled" if !settlement => "cancelled",
        "budget_exhausted" => "budget_exhausted",
        "armed" | "running" => "unfinished",
        _ if !gaps.is_empty() || !settlement => "unconfirmed",
        _ if met == Some(true) => "confirmed",
        _ => "goal_missed",
    };
    let replay = outcome(&status["replayOutcome"], "result", "rank");
    let replay_diff = native.as_ref().zip(replay.as_ref()).and_then(|(n, r)| {
        ["result", "rank", "life", "kills", "leaks"]
            .into_iter()
            .find(|&k| n[k] != r[k])
    });
    let replay_tick = int(&status["replayTick"]);
    let replay_speed = int(&status["replaySpeed"]);
    let verified = state == "replayed_match";
    if status["verified"].as_bool() != Some(verified) {
        gaps.push("inconsistent_verified_flag");
    }
    let replay_state = match state {
        "rechecking" => "unfinished",
        "cancelled" if settlement => "cancelled",
        "recheck_blocked" | "replayed_match" if replay_diff.is_some() => "different",
        "recheck_blocked" => "rejected",
        "replayed_match"
            if gaps.is_empty()
                && native_state == "confirmed"
                && replay.is_some()
                && replay_tick >= Some(0)
                && replay_speed == requested =>
        {
            "matched"
        }
        "replayed_match" => {
            gaps.push("replay_not_confirmed");
            "unconfirmed"
        }
        _ => "not_run",
    };
    if verified && replay_diff.is_some() {
        gaps.push("replay_outcome_mismatch");
    }
    if !verified && state != "recheck_blocked" && !status["replayOutcome"].is_null() {
        gaps.push("unexpected_replay_outcome");
    }
    let local_seed = embedded.then(|| int(&local["battle_seed"])).flatten();
    let first = difference.or(diverged).or_else(|| {
        replay_diff.map(|field| json!({"phase":"replay","field":field,"tick":replay_tick}))
    });
    report["attempt_id"] = json!(attempt);
    report["battle_id_hash"] = json!(battle);
    report["client_version"] = plan["clientVersion"].clone();
    report["operations"] = json!(rows);
    report["first_difference"] = json!(first);
    report["native"] = json!({"status":native_state,"outcome":native,"computed_goal_met":met,
        "tick":tick,"seed":seed,"missed_ticks":missed,"requested_speed":requested,"speed":speed,
        "logged_operations":logs.len(),"first_leak_observed_tick":int(&status["firstLeak"]["tick"])});
    report["replay"] = json!({"status":replay_state,"tick":replay_tick,"speed":replay_speed,
        "outcome":replay,"different_field":replay_diff,
        "bridge_reports_same_seed_and_journal":replay_state=="matched",
        "compared_fields":["result","rank","life","kills","leaks"]});
    report["local"] = json!({"status":"not_recomputed","battle_seed":local_seed,
        "same_seed":seed.zip(local_seed).map(|(a,b)|a==b),"practice_binds_seed":false});
    report["gaps"] = json!(gaps);
    Ok(report)
}
