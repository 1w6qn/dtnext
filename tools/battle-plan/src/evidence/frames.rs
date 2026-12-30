use super::{Rows, digest, text};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::BTreeSet;

mod events;
mod random;
mod schema;

const PROVENANCE: &str =
    "来源由文件提供者声明，离线比对无法认证采集来源。一致性仅覆盖本局已记录的字段。";
const COUNTERS: [&str; 12] = [
    "dp",
    "lives",
    "spawned",
    "kills",
    "required_kills",
    "leaked",
    "deaths",
    "required_total",
    "resolved_required",
    "unharmful_exits",
    "civilian_casualties",
    "civilian_life_lost",
];

fn version(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        !matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "" | "?" | "*" | "unknown" | "unbound" | "latest" | "none" | "null" | "n/a"
        )
    })
}

fn check_meta(meta: &Value, gaps: &mut Vec<String>) -> Result<()> {
    ensure!(
        meta["format"] == "dtnext-frames-v1" && meta["type"] == "meta",
        "需要标准逐帧记录，旧采样、演习方案与归档只能用于审阅"
    );
    let client = meta["source"] == "client";
    ensure!(client || meta["source"] == "simulation", "来源无效");
    ensure!(
        meta["fps"] == crate::FPS && meta["phase"] == "end_of_tick" && meta["start_tick"] == 0,
        "必须从第 0 帧开始记录每秒 30 帧的帧末状态"
    );
    let id = &meta["identity"];
    if client {
        ensure!(
            id.get("model").is_none()
                && meta.get("model").is_none()
                && id.get("spawn_clock").is_none()
                && id.get("finish_clock").is_none()
                && id.get("timing_hash").is_none(),
            "客户端参考包含本地模拟模型字段，不能作为独立采集"
        );
        ensure!(
            meta.get("evidence_role")
                .is_none_or(|v| v == "calibration" || v == "holdout"),
            "evidence_role 仅接受 calibration 或 holdout"
        );
        ensure!(
            schema::token(&meta["capture_id"])
                && meta["clock"] == "logic"
                && meta["partial"] == false,
            "客户端缺少独立采集编号、逻辑时钟或完整采集声明"
        );
    } else {
        ensure!(schema::token(&id["model"]), "缺少模拟模型标识");
        for key in ["dependencies", "mechanisms"] {
            ensure!(
                meta[key].as_array().is_some_and(|a| a.iter().all(text)),
                "{key} 必须为字符串数组"
            );
        }
    }
    for key in ["release", "package", "level_hash", "roster_hash"] {
        ensure!(digest(&id[key]), "identity.{key} 缺少有效的 SHA-256");
    }
    ensure!(
        schema::token(&id["stage"]) && schema::token(&id["asset"]) && id["context"].is_object(),
        "缺少关卡、关卡资源标识或上下文"
    );
    ensure!(
        id.get("variant").is_none_or(Value::is_u64),
        "identity.variant 必须是非负整数"
    );
    ensure!(digest(&meta["input_hash"]), "缺少输入 SHA-256");
    if !version(&id["version"]) || !version(&meta["client_version"]) {
        gaps.push("未绑定资源版本或客户端版本".into());
    }
    if !id["battle_seed"]
        .as_i64()
        .is_some_and(|n| i32::try_from(n).is_ok())
    {
        gaps.push("未绑定 i32 范围内的战斗种子".into());
    }
    if meta["independent"] != true {
        gaps.push("未声明独立运行或使用了观测修正".into());
    }
    for item in meta["gaps"].as_array().context("缺少 gaps 数组")? {
        ensure!(text(item), "gaps 含无效条目");
        gaps.push(item.as_str().unwrap().to_owned());
    }
    Ok(())
}

struct Trace {
    rows: Rows,
    meta: Value,
    frames: u64,
    last: [i64; COUNTERS.len()],
    instances: schema::Instances,
    draws: random::Draws,
    current: Value,
    done: bool,
}

impl Trace {
    fn new(rows: Rows, meta: Value) -> Self {
        Self {
            rows,
            meta,
            frames: 0,
            last: [0; COUNTERS.len()],
            instances: schema::Instances::default(),
            draws: random::Draws::default(),
            current: Value::Null,
            done: false,
        }
    }

    fn advance(&mut self, gaps: &mut Vec<String>) -> Result<()> {
        self.current = Value::Null;
        if self.done {
            return Ok(());
        }
        self.current = self.rows.next()?.context("缺少终局 end")?;
        let row = &mut self.current;
        if row["type"] == "end" && (self.meta["source"] == "client" || row.get("lost").is_some()) {
            ensure!(row["lost"] == 0, "未声明零丢失或记录有丢失");
            row.as_object_mut().unwrap().remove("lost");
        }
        let mut counters = [0; COUNTERS.len()];
        for (i, field) in COUNTERS.iter().enumerate() {
            counters[i] = row[*field]
                .as_i64()
                .with_context(|| format!("缺少整数 {field}"))?;
            ensure!(i < 2 || counters[i] >= 0, "{field} 为负数");
        }
        match row["type"].as_str() {
            Some("frame") => {
                ensure!(
                    row["tick"] == self.frames,
                    "应为第 {} 帧，实为 {}",
                    self.frames,
                    row["tick"]
                );
                self.instances.check(row)?;
                events::check(row)?;
                self.draws.frame(row)?;
                self.last = counters;
                self.frames += 1;
            }
            Some("end") => {
                ensure!(
                    self.frames > 0
                        && row["frames"] == self.frames
                        && row["tick"] == self.frames - 1,
                    "终局与实际记录的 {} 帧不符",
                    self.frames
                );
                ensure!(row["complete"] == true, "终局记录不完整");
                ensure!(row["expected"].is_u64(), "终局缺少 expected");
                ensure!(self.last == counters, "终局统计与末帧不符");
                self.draws.finish(&self.meta, row)?;
                match row["end"].as_str() {
                    Some("perfect" | "cleared" | "defeat" | "timeout") => {}
                    Some("stalled") => gaps.push("战斗停滞，缺少有效终局".into()),
                    _ => bail!("无效的终局 end"),
                }
                ensure!(self.rows.next()?.is_none(), "终局之后存在额外记录");
                self.done = true;
            }
            _ => bail!("预期逐帧记录或终局"),
        }
        Ok(())
    }
}

pub(super) fn audit(meta: Value, rows: Rows) -> Value {
    let mut trace = Trace::new(rows, meta);
    let mut gaps = Vec::new();
    let result = check_meta(&trace.meta, &mut gaps).and_then(|()| {
        while !trace.done {
            trace.advance(&mut gaps)?;
        }
        Ok(())
    });
    if let Err(error) = result {
        gaps.push(format!("第 {} 行附近，{error:#}", trace.rows.line));
    }
    let status = if !gaps.is_empty() {
        "insufficient"
    } else if trace.meta["source"] == "simulation" {
        "local_only"
    } else {
        "ready"
    };
    json!({"format":"dtnext-frames-v1","status":status,"source":trace.meta["source"],
        "identity":trace.meta["identity"],"client_version":trace.meta["client_version"],
        "capture_id":trace.meta["capture_id"],"evidence_role":trace.meta["evidence_role"],"input_hash":trace.meta["input_hash"],
        "frames":trace.frames,"end":trace.done.then_some(trace.current),"gaps":gaps,"provenance":PROVENANCE})
}

pub(crate) fn difference(
    tick: Option<u64>,
    field: &str,
    expected: &Value,
    actual: &Value,
) -> Option<Value> {
    if expected == actual {
        return None;
    }
    let missing = |field: String, a: Option<&Value>, b: Option<&Value>| {
        json!({"tick":tick,"field":field,"expected":a,"actual":b,
            "missing":if a.is_none() {"expected"} else {"actual"}})
    };
    match (expected, actual) {
        (Value::Object(a), Value::Object(b)) => {
            for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
                let path = if field.is_empty() {
                    key.clone()
                } else {
                    format!("{field}.{key}")
                };
                match (a.get(key), b.get(key)) {
                    (Some(x), Some(y)) if x == y => {}
                    (Some(x), Some(y)) => return difference(tick, &path, x, y),
                    (x, y) => return Some(missing(path, x, y)),
                }
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                if x != y {
                    let mut detail = difference(tick, &format!("{field}[{i}]"), x, y)?;
                    if matches!(field, "units" | "events" | "devices" | "random") {
                        let id = |v: &Value| {
                            v.get("id")
                                .or_else(|| v.get("unit"))
                                .or_else(|| v.get("enemy"))
                                .cloned()
                        };
                        if let Some(unit) = id(x).or_else(|| id(y)) {
                            detail["unit"] = unit;
                        }
                        if id(x) != id(y) {
                            detail["actual_unit"] = json!(id(y));
                        }
                        if let Some(target) = x.get("target").or_else(|| y.get("target")) {
                            detail["target"] = target.clone();
                        }
                    }
                    return Some(detail);
                }
            }
            let i = a.len().min(b.len());
            let mut detail = missing(format!("{field}[{i}]"), a.get(i), b.get(i));
            if let Some(row) = a.get(i).or_else(|| b.get(i))
                && let Some(id) = row
                    .get("id")
                    .or_else(|| row.get("unit"))
                    .or_else(|| row.get("enemy"))
            {
                detail["unit"] = id.clone();
            }
            return Some(detail);
        }
        _ => {}
    }
    Some(json!({"tick":tick,"field":field,"expected":expected,"actual":actual}))
}

fn inputs(meta: &Value, omit_model: bool) -> Value {
    let mut identity = meta["identity"].clone();
    if omit_model && let Some(id) = identity.as_object_mut() {
        id.remove("model");
        id.remove("timing_hash");
        id.remove("spawn_clock");
        id.remove("finish_clock");
    }
    json!({"identity":identity,"client_version":meta["client_version"],"input_hash":meta["input_hash"]})
}

pub(super) fn compare(reference: Rows, simulation: Rows) -> Value {
    let mut a = Trace::new(reference, Value::Null);
    let mut b = Trace::new(simulation, Value::Null);
    let mut gaps = Vec::new();
    let mut first = None;
    let mut local = false;
    let result = (|| -> Result<()> {
        b.meta = b.rows.next().context("模拟记录")?.context("模拟记录为空")?;
        check_meta(&b.meta, &mut gaps).context("模拟记录")?;
        ensure!(b.meta["source"] == "simulation", "实测值一侧应为本地模拟");
        a.meta = a.rows.next().context("参考记录")?.context("参考记录为空")?;
        check_meta(&a.meta, &mut gaps).context("参考记录")?;
        local = a.meta["source"] == "simulation";
        first = difference(None, "", &inputs(&a.meta, false), &inputs(&b.meta, !local));
        ensure!(first.is_none(), "参考记录和模拟记录未绑定同一版本与输入");
        while !a.done || !b.done {
            let tick = a.frames.min(b.frames);
            let reference = a.advance(&mut gaps);
            let simulation = b.advance(&mut gaps);
            let (x, y) = (&a.current, &b.current);
            if first.is_none() && x.is_object() && y.is_object() {
                first = if x["type"] != y["type"] {
                    difference(Some(tick), "type", &x["type"], &y["type"])
                } else if x["tick"] != y["tick"] {
                    difference(Some(tick), "tick", &x["tick"], &y["tick"])
                } else {
                    difference(x["tick"].as_u64(), "", x, y)
                };
            }
            reference.with_context(|| format!("参考记录第 {} 行", a.rows.line))?;
            simulation.with_context(|| format!("模拟记录第 {} 行", b.rows.line))?;
        }
        Ok(())
    })();
    let status = if let Err(error) = result {
        gaps.push(format!("{error:#}"));
        "insufficient"
    } else if local && first.is_none() {
        "local_only"
    } else if !gaps.is_empty() {
        "insufficient"
    } else if first.is_some() {
        "different"
    } else {
        "match"
    };
    gaps.sort_unstable();
    gaps.dedup();
    json!({"format":"dtnext-comparison-v1","status":status,"reference_source":a.meta["source"],
        "capture_id":a.meta["capture_id"],"evidence_role":a.meta["evidence_role"],
        "identity":b.meta["identity"],"client_version":b.meta["client_version"],
        "input_hash":b.meta["input_hash"],"dependencies":b.meta["dependencies"],"mechanisms":b.meta["mechanisms"],
        "gaps":gaps,"frames":a.frames.min(b.frames),"first_difference":first,"provenance":PROVENANCE})
}
