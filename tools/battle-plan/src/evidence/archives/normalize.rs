use super::{Candidate, DEPLOY, SKILL, WITHDRAW, replay::Trial, roster};
use crate::{Activation, Catalog, Deploy, FPS, Facing, frames::Order};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Serialize)]
struct Operation<'a> {
    index: usize,
    signature: Option<u64>,
    op: i64,
    operator: &'a str,
    timestamp_seconds: f64,
    candidate_tick: u32,
    tick_residual: f64,
    nominal_tick: u32,
    clock_source: &'static str,
    order_in_tick: usize,
    row: i16,
    col: i16,
    facing: Option<Facing>,
}

use crate::stage::{STEP_SECONDS, STEP_UNITS, UNITS_PER_SECOND};

#[derive(Clone, Copy)]
struct Clock {
    tick: u32,
    nominal_tick: u32,
    on_grid: bool,
}

impl Clock {
    fn source(self) -> &'static str {
        if self.on_grid {
            "archive_grid"
        } else {
            "nominal_fps"
        }
    }
}

fn clock(seconds: f64) -> Option<Clock> {
    let frames = seconds * f64::from(FPS);
    if !(0.0..=f64::from(u32::MAX)).contains(&frames.round()) || seconds < 0.0 {
        return None;
    }
    let nominal_tick = frames.round() as u32;
    let observed = seconds as f32;
    let nearest = (f64::from(observed) / STEP_SECONDS).round();
    let encoded = |tick: f64| (tick * STEP_SECONDS) as f32;
    // 极长录像中相邻索引可能压成相同的单精度时标，不能据此唯一选帧。
    let on_grid = nearest <= f64::from(u32::MAX)
        && encoded(nearest) == observed
        && encoded(nearest - 1.0) != observed
        && encoded(nearest + 1.0) != observed;
    Some(Clock {
        tick: if on_grid {
            nearest as u32
        } else {
            nominal_tick
        },
        nominal_tick,
        on_grid,
    })
}

fn clock_grid(raw: &Candidate, gaps: &mut Vec<String>) -> Value {
    // 即使操作码、干员或关卡无法解析，时标仍可单独核对。
    let stamps = raw
        .operations
        .iter()
        .enumerate()
        .map(|(i, op)| (Some(i), &op["timestamp"]))
        .chain(std::iter::once((None, &raw.metadata["standardPlayTime"])));
    let mut checked = 0usize;
    let mut matched = 0usize;
    let mut changed = 0usize;
    let mut fallback = 0usize;
    let mut first_mismatch = None;
    for (index, value) in stamps {
        let Some(seconds) = value.as_f64() else {
            continue;
        };
        checked += 1;
        let reading = clock(seconds);
        if let Some(sample) = reading {
            if sample.on_grid {
                matched += 1;
                changed += usize::from(sample.tick != sample.nominal_tick);
                continue;
            }
            fallback += 1;
        }
        if first_mismatch.is_none() {
            first_mismatch = Some(json!({
                "field":if index.is_some() {"logs[].timestamp"} else {"metadata.standardPlayTime"},
                "index":index, "timestamp_seconds":seconds,
                "nominal_tick":reading.map(|v|v.nominal_tick),
                "reason":if reading.is_some() {"off_grid_or_ambiguous"} else {"out_of_range"}
            }));
        }
    }
    if fallback > 0 {
        gaps.push("存在不符合候选网格或不能唯一还原的时标，相关项按名义帧率四舍五入试算".into());
    }
    let recommendation = match (matched, fallback) {
        (0, 0) => "unavailable",
        (0, _) => "nominal_fps",
        (_, 0) => "archive_grid",
        _ => "per_timestamp",
    };
    json!({
        "step_units":STEP_UNITS, "units_per_second":UNITS_PER_SECOND, "step_seconds":STEP_SECONDS,
        "scale_vs_nominal":STEP_SECONDS * f64::from(FPS),
        "matched":matched, "checked":checked, "fallback":fallback,
        "missing":raw.operations.len() + 1 - checked, "out_of_range":checked-matched-fallback, "changed_ticks":changed,
        "first_mismatch":first_mismatch, "recommendation":recommendation,
        "source":"2.8.01 客户端 BattleLogger 写入操作和终局时均读取 userFixedPlayTime。按本地归档的单精度时标逐条核对该步长。",
        "selection":"仅当 f32(n × step_seconds) 唯一还原时标时取 n，否则按名义帧率四舍五入。缺失或越界不补值。",
        "phase_verified":false,
        "evidence_limit":"该时钟扣除玩法忽略的时间。网格命中不能证明原局版本、起始帧、操作提交或生效相位、最后击杀时刻及结算延迟。"
    })
}

fn timeline(candidate: &Candidate) -> Result<Vec<Operation<'_>>> {
    let mut events: Vec<Operation<'_>> = Vec::new();
    for (index, row) in candidate.operations.iter().enumerate() {
        let operator = row["char_id"].as_str().context("操作缺少干员标识")?;
        ensure!(
            candidate.squad.iter().any(|u| u["char_id"] == operator),
            "操作干员不在阵容中"
        );
        let timestamp_seconds = row["timestamp"].as_f64().context("缺少操作时标")?;
        let sample = clock(timestamp_seconds).context("操作时标超出可表示帧范围")?;
        let candidate_tick = sample.tick;
        let mut order_in_tick = 0;
        if let Some(last) = events.last() {
            ensure!(
                timestamp_seconds >= last.timestamp_seconds,
                "操作日志的时标倒退"
            );
            ensure!(
                candidate_tick >= last.candidate_tick,
                "时标换算后操作帧倒退"
            );
            if last.candidate_tick == candidate_tick {
                order_in_tick = last.order_in_tick + 1;
            }
        }
        let op = row["op"]
            .as_i64()
            .filter(|&n| super::journal_kind(Some(n)).is_some())
            .context("不能解释的操作码")?;
        ensure!(row["has_extra_info"] == false, "操作含未映射的额外参数");
        let facing = if op == DEPLOY {
            Some(match row["direction"].as_i64() {
                Some(0) => Facing::Up,
                Some(1) => Facing::Right,
                Some(2) => Facing::Down,
                Some(3) => Facing::Left,
                _ => anyhow::bail!("缺少或无法识别部署方向"),
            })
        } else {
            None
        };
        let cell = |field: &str| {
            row[field]
                .as_u64()
                .and_then(|n| i16::try_from(n).ok())
                .context("操作位置无效")
        };
        events.push(Operation {
            index,
            signature: row["signature"].as_u64(),
            op,
            operator,
            timestamp_seconds,
            candidate_tick,
            tick_residual: timestamp_seconds * f64::from(FPS) - f64::from(candidate_tick),
            nominal_tick: sample.nominal_tick,
            clock_source: sample.source(),
            order_in_tick,
            row: cell("row")?,
            col: cell("col")?,
            facing,
        });
    }
    ensure!(!events.is_empty(), "操作日志为空");
    Ok(events)
}

fn replay(events: &[Operation<'_>], trial: &Trial<'_>) -> Value {
    let mut orders = Vec::new();
    let mut active = BTreeMap::new();
    let mut conflicts = Vec::new();
    for event in events {
        let tick = event.candidate_tick;
        let operator = event.operator.to_owned();
        let (row, col) = (event.row, event.col);
        let mut conflict =
            |reason: &str| conflicts.push(json!({"index":event.index,"tick":tick,"reason":reason}));
        let order = if let Some(facing) = event.facing {
            if active.insert(event.operator, (row, col)).is_some() {
                conflict("redeployed_without_recorded_withdrawal");
            }
            Order::Deploy(Deploy {
                tick,
                operator,
                row,
                col,
                facing,
            })
        } else {
            match active.get(event.operator) {
                Some(pos) if *pos != (row, col) => conflict("position_changed"),
                None => conflict("no_active_deployment"),
                _ => {}
            }
            if event.op == SKILL {
                Order::Skill(Activation { tick, operator })
            } else {
                active.remove(event.operator);
                Order::Withdraw { tick, operator }
            }
        };
        orders.push(order);
    }
    let stamps: Vec<_> = events
        .iter()
        .map(|e| (e.timestamp_seconds, e.signature))
        .collect();
    let mut result = trial.run(orders, &stamps);
    result["mapping"] = json!("journal");
    result["deploy"] = json!(DEPLOY);
    result["skill"] = json!(SKILL);
    result["withdraw"] = json!(WITHDRAW);
    result["conflicts"] = json!(conflicts);
    result
}

fn terminal(metadata: &Value) -> Value {
    let time = metadata["standardPlayTime"].as_f64();
    let sample = time.and_then(clock);
    json!({"game_result_raw":metadata["gameResult"].as_i64(),
        "standard_play_time":time,"candidate_duration_ticks":sample.map(|v| v.tick),
        "nominal_duration_ticks":sample.map(|v|v.nominal_tick),"clock_source":sample.map(Clock::source),
        "dp":metadata["remainingCost"].as_i64(),"lives":metadata["remainingLifePoint"].as_i64(),
        "kills":metadata["killedEnemiesCnt"].as_i64(),"valid_kills":metadata["validKilledEnemiesCnt"].as_i64(),
        "leaked":metadata["missedEnemiesCnt"].as_i64()})
}

pub(super) fn candidate(c: &Catalog, raw: &Candidate, saved: Option<&Value>) -> Value {
    let local = json!({"client":c.client_version,"resources":c.version,"release":c.release,"package":c.package_hash()});
    let version_match = saved.map(|version| *version == local);
    let version_differences = saved.map(|version| {
        ["client", "resources", "release", "package"]
            .into_iter()
            .filter(|&key| version[key] != local[key])
            .map(|key| json!({"field":key,"archive":version[key],"local":local[key]}))
            .collect::<Vec<_>>()
    });
    let mut gaps = Vec::new();
    if version_match != Some(true) {
        gaps.push("原局版本未绑定或与本次内容包不一致".into());
    }
    let (roster, model, pool) = roster::extract(c, &raw.squad, &mut gaps);
    let stage = raw
        .stage
        .as_deref()
        .and_then(|id| c.entries.get(id))
        .filter(|e| e.available && !e.script_only);
    if stage.is_none() || raw.seed.is_none() {
        gaps.push("内容包关卡不可用或缺少战斗种子".into());
    }
    let context = match raw.runes {
        Some(0) => "empty_rune_list",
        None => {
            gaps.push("未记录 runeList，候选按无附加条件试算".into());
            "empty_hypothesis"
        }
        Some(_) => {
            gaps.push("附加条件未映射，无法生成完整输入".into());
            "unmapped"
        }
    };
    let mut variants = Vec::new();
    let grid = clock_grid(raw, &mut gaps);
    let terminal = terminal(&raw.metadata);
    let operations = match timeline(raw) {
        Ok(events) => {
            if let (Some(entry), Some(seed)) = (stage, raw.seed)
                && raw.runes.is_none_or(|n| n == 0)
            {
                let trial = Trial::new(c, entry, seed, pool.as_ref(), &terminal);
                variants.push(replay(&events, &trial));
            }
            json!(events)
        }
        Err(e) => {
            gaps.push(format!("无法映射操作：{e}"));
            Value::Null
        }
    };
    let status = if variants.is_empty() || variants.iter().all(|v| v["status"] == "unavailable") {
        "incomplete"
    } else {
        "candidate_only"
    };
    gaps.push("日志时标按秒换算，仅作候选生效帧。未确认提交、生效及首帧的相位差".into());
    gaps.push("信赖仅知战斗档位，阵容点数选用满足模组要求的同档最低值".into());
    json!({"status":status,"client_verified":false,"catalog":local,"saved_version_match":version_match,
    "version_differences":version_differences,
    "roster":roster,"roster_model":model,"context_source":context,"terminal":terminal,
    "fps":FPS,"clock":"round(timestamp * fps)","clock_grid":grid,"timeline":operations,"variants":variants,"gaps":gaps,
    "scope":[
        "timestamp_seconds 将原始时标视为秒。clock 保留名义换算公式，nominal_tick 为其结果。实际候选逐项依 clock_grid 选择，clock_source 标明来源，tick_residual 为时标乘名义帧率减候选帧。",
        "clock_grid.checked 包含全部数值操作时标及数值 standardPlayTime，changed_ticks 统计选用网格后与名义换算不同的项。日志和终局共用客户端的 userFixedPlayTime。",
        "同帧顺序从 0 起，保持录像数组原序。部署沿用录像行列，方向 0、1、2、3 依次对应上、右、下、左。",
        "signature 按录像内的干员 ID 与实例号联合编号，仅在本录像内有效。",
        "queue_candidates 另按 ReplayController 模拟。假定无对话忽略时间，操作可重试，同一实例成功部署时清除更早未成功的撤退。三种时钟按首个可尝试帧序列分组，实际模式和动态开关未知。",
        "fixed 按定点步长加 EN5 容差，deterministic 另加半个步长，float_accumulator 先累加单精度时钟再转换。时钟先加再派发，第 1 次加时对应本地下标 0。",
        "first_due 是可尝试的首帧，applied 为本地执行帧。未落实的操作分别列为 discarded_by、pending 或 unread。local_reproduced 只核对成功操作按生效帧严格重演时的本地结果。",
        "conflicts 仅核对部署与撤退记录、操作位置。不推断死亡、技能条件、费用或操作实际成功。",
        "各录像按对应的关卡和阵容独立运行，未用录像结果修正状态。failed_order 为首个未执行或被拒绝的操作，未完整结束时不比较终局。",
        "终局取录像 metadata 原值，delta 为本地减录像。same_counters 只核对击杀、生命、漏怪和费用。本地末帧编号和本地总帧数分别减去录像的候选持续帧数，两项差值都不能证明帧对齐。",
        "version_differences 为 null 时没有可绑定原局的保存版本。assessment 的 unverified 和 gaps 分别列出未验证机制和实现缺口。"
    ]})
}
