//! Inspect the native plugin stream, without converting it to an attested training episode.
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
};

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const SCHEMA: &str = "dtnext-stronghold-training/v1";
const MAX_FILE: u64 = 32 * 1024 * 1024;
const MAX_LINE: usize = 256 * 1024;
const MAX_ROWS: usize = 20_000;

fn integer(row: &Value, key: &str) -> Result<u64> {
    row[key]
        .as_u64()
        .with_context(|| format!("缺少有效非负整数 {key}"))
}

fn codes(row: &Value, key: &str) -> Result<usize> {
    let values = row[key]
        .as_array()
        .with_context(|| format!("缺少列表 {key}"))?;
    ensure!(values.len() <= 128, "{key} 超过限制");
    for value in values {
        ensure!(
            value.as_str().is_some_and(|s| !s.is_empty()
                && s.len() <= 96
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))),
            "{key} 含无效代码"
        );
    }
    Ok(values.len())
}

fn solo_mode(mode: &str) -> bool {
    mode == "mode_single_funny"
        || mode.strip_prefix("mode_single_").is_some_and(|suffix| {
            suffix
                .parse::<u8>()
                .is_ok_and(|n| (1..=20).contains(&n) && n.to_string() == suffix)
        })
}

fn phase(row: &Value, key: &str) -> Result<()> {
    ensure!(
        matches!(
            row[key].as_str(),
            Some(
                "loading"
                    | "special_prepare"
                    | "prepare"
                    | "battle"
                    | "help_battle"
                    | "boss_battle"
                    | "settle"
                    | "end"
                    | "pause"
                    | "battle_waiting"
                    | "boss_prepare_waiting"
            )
        ),
        "无法识别 {key}"
    );
    Ok(())
}

pub(super) fn run(path: &Path) -> Result<()> {
    let file = File::open(path).context("无法打开采集文件")?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= MAX_FILE,
        "采集文件不是普通文件或超过 32 MiB"
    );
    let mut reader = BufReader::new(file.take(MAX_FILE + 1));
    let mut digest = Sha256::new();
    let (mut bytes, mut rows, mut states, mut actions, mut results) =
        (0u64, 0usize, 0u64, 0u64, 0u64);
    let (mut last_time, mut first_round, mut last_round) = (0f64, 0u64, 0u64);
    let (mut header, mut footer) = (Value::Null, Value::Null);
    let (mut quality_states, mut gap_rows) = (0u64, 0u64);
    let mut observed_actions = BTreeSet::new();
    loop {
        // Bound a single read before JSON allocation, including a malicious unterminated line.
        let mut line = Vec::new();
        let read = (&mut reader)
            .take((MAX_LINE + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            break;
        }
        bytes += read as u64;
        ensure!(
            bytes <= MAX_FILE && line.len() <= MAX_LINE,
            "采集文件或单行超过限制"
        );
        digest.update(&line);
        if line.ends_with(b"\n") {
            line.pop();
        }
        if line.ends_with(b"\r") {
            line.pop();
        }
        ensure!(!line.is_empty(), "采集文件含空行");
        rows += 1;
        ensure!(rows <= MAX_ROWS, "采集文件超过 20,000 行");
        let row: Value =
            dtnext_json::from_slice(&line).with_context(|| format!("第 {rows} 行不是有效 JSON"))?;
        ensure!(
            row.is_object() && row["schema"] == SCHEMA,
            "第 {rows} 行的采集版本不支持"
        );
        ensure!(
            integer(&row, "seq")? == rows as u64,
            "第 {rows} 行序号不连续"
        );
        let elapsed = row["elapsed"].as_f64().context("缺少 elapsed")?;
        ensure!(
            elapsed.is_finite() && elapsed >= last_time,
            "elapsed 非有限、负数或回退"
        );
        last_time = elapsed;
        ensure!(footer.is_null(), "end 后仍有数据");
        let kind = row["type"].as_str().context("缺少采集行类型")?;
        if rows == 1 {
            ensure!(kind == "run", "首行不是 run");
            ensure!(
                row["activityId"] == "act3autochess"
                    && row["scope"] == "local_solo"
                    && row["modeId"].as_str().is_some_and(solo_mode),
                "不是受支持的本机单人采集"
            );
            first_round = integer(&row, "firstRound")?;
            ensure!((1..=64).contains(&first_round), "首轮无效");
            last_round = first_round;
            phase(&row, "firstPhase")?;
            ensure!(row["partial"].is_boolean(), "run 缺少 partial");
            codes(&row, "missingHooks")?;
            header = row;
            continue;
        }
        match kind {
            "state" | "action_request" | "round_result" | "gap" => {
                let round = integer(&row, "round")?;
                ensure!((last_round..=64).contains(&round), "轮次回退或超过限制");
                last_round = round;
                match kind {
                    "state" => {
                        phase(&row, "phase")?;
                        quality_states += u64::from(codes(&row, "quality")? > 0);
                        states += 1;
                    }
                    "action_request" => {
                        ensure!(row["accepted"] == "unknown", "请求不允许携带推定成功标签");
                        let action = row["action"].as_str().context("缺少 action")?;
                        ensure!(
                            matches!(
                                action,
                                "buy"
                                    | "freeze"
                                    | "upgrade"
                                    | "refresh"
                                    | "move"
                                    | "magic"
                                    | "equip"
                                    | "ready"
                                    | "special_choice"
                                    | "self_choice"
                                    | "sell_or_destroy"
                                    | "give_up"
                            ),
                            "未知动作类型"
                        );
                        observed_actions.insert(action.to_owned());
                        actions += 1;
                    }
                    "round_result" => {
                        phase(&row, "phase")?;
                        ensure!(
                            row["observed"].is_object() && row["observed"]["finished"] == true,
                            "回合结果缺少原生完成标记"
                        );
                        results += 1;
                    }
                    _ => {
                        gap_rows += 1;
                    }
                }
            }
            "end" => {
                ensure!(row["partial"].is_boolean(), "end 缺少 partial");
                ensure!(
                    integer(&row, "firstRound")? == first_round
                        && integer(&row, "lastRound")? == last_round,
                    "结束轮次与观察不符"
                );
                ensure!(
                    integer(&row, "snapshots")? == states
                        && integer(&row, "actionRequests")? == actions
                        && integer(&row, "roundResults")? == results,
                    "结束计数与观察不符"
                );
                ensure!(
                    integer(&row, "gaps")? >= gap_rows + quality_states,
                    "结束缺口计数与观察不符"
                );
                integer(&row, "nativeCallbackDrops")?;
                codes(&row, "missingHooks")?;
                ensure!(
                    row["missingHooks"] == header["missingHooks"],
                    "钩子清单在同一文件内变化"
                );
                footer = row;
            }
            _ => bail!("重复 run 或未知采集行类型"),
        }
    }
    ensure!(rows > 0, "采集文件为空");
    let mut reasons = Vec::new();
    if header["partial"] == true {
        reasons.push("partial_start");
    }
    if footer.is_null() {
        reasons.push("missing_end");
    } else {
        if footer["partial"] == true {
            reasons.push("partial_footer");
        }
        if !matches!(
            footer["ending"].as_str(),
            Some("norm_boss_win" | "hide_boss_fail" | "hide_boss_win" | "game_over")
        ) {
            reasons.push("no_observed_ending");
        }
        if footer["reason"] != "settled" {
            reasons.push("not_settled");
        }
        if integer(&footer, "gaps")? > 0 {
            reasons.push("observation_gaps");
        }
        if integer(&footer, "nativeCallbackDrops")? > 0 {
            reasons.push("callback_drops");
        }
    }
    if codes(&header, "missingHooks")? > 0 {
        reasons.push("missing_hooks");
    }
    if states == 0 || results == 0 {
        reasons.push("no_native_round_result");
    }
    // A source fingerprint is not a stable game identity. Never turn the raw requests
    // into successful actions or manufacture the seed/stage required by older trainers.
    let report = json!({
        "schema": "dtnext-stronghold-capture-inspection/v1",
        "inputSchema": SCHEMA,
        "sourceSha256": format!("{:x}", digest.finalize()),
        "valid": true, "streamComplete": reasons.is_empty(), "incompleteReasons": reasons,
        "rows": rows, "snapshots": states, "actionRequests": actions, "roundResults": results,
        "actionsObserved": observed_actions, "firstRound": first_round, "lastRound": last_round,
        "activityId": header["activityId"], "modeId": header["modeId"],
        "trainingEligible": false, "successLabels": 0,
        "limitations": ["observations_only", "no_stable_cross_segment_run_id", "no_stage_or_seed_attestation"]
    });
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    serde_json::to_writer(&mut stdout, &report)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}
