use super::{Rows, text};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

mod autochess;

// 大量伤害事件只需时序和类别，跳过未参与审阅的明细。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    schema_version: u32,
    seq: u64,
    #[serde(rename = "type")]
    ty: String,
    observed_tick: Option<i64>,
    #[serde(default)]
    observed_time: Value,
    captured_at_ms: Option<f64>,
    #[serde(default)]
    start_observed: Value,
    kind: Option<String>,
    partial: Option<bool>,
    seed: Option<i64>,
    squad: Option<Vec<Value>>,
    truncated: Option<bool>,
    units: Option<serde::de::IgnoredAny>,
    lost: Option<u64>,
    callback_drops: Option<u64>,
    #[serde(default)]
    reason: Value,
}

#[derive(Default)]
struct Samples {
    autochess: Option<autochess::Capture>,
    records: u64,
    seq_breaks: u64,
    events: BTreeMap<String, u64>,
    missing_clock: u64,
    rewinds: u64,
    snapshots: u64,
    truncated: u64,
    last_snapshot: Option<i64>,
    max_interval: Option<i64>,
    battle_end: bool,
    aggregate: bool,
    reason: Option<Value>,
    lost: Option<u64>,
    callback_drops: Option<u64>,
}

impl Samples {
    fn next(&mut self, rows: &mut Rows) -> Result<Option<Record>> {
        if let Some(audit) = &mut self.autochess {
            return audit.next(rows, self.reason.is_some());
        }
        if !rows.read_line()? {
            return Ok(None);
        }
        ensure!(self.reason.is_none(), "结束后仍有记录");
        Ok(Some(serde_json::from_str(&rows.buffer)?))
    }

    fn read(&mut self, meta: &mut Value, rows: &mut Rows) -> Result<()> {
        ensure!(
            meta["type"] == "meta" && meta["schemaVersion"] == 2,
            "缺少 v2 meta"
        );
        let mut seq = meta["seq"].as_u64().context("meta 缺少 seq")?;
        self.seq_breaks = u64::from(seq != 1);
        self.records = 1;
        let mut last = meta["observedTick"].as_i64();
        while let Some(mut r) = self.next(rows)? {
            ensure!(r.schema_version == 2, "混入其他版本");
            self.records += 1;
            self.seq_breaks += u64::from(seq.checked_add(1) != Some(r.seq));
            seq = r.seq;
            if let Some(tick) = r.observed_tick {
                self.rewinds += u64::from(last.is_some_and(|n| tick < n));
                last = Some(tick);
            }
            match r.ty.as_str() {
                "meta_update" => {
                    if let Some(partial) = r.partial {
                        meta["partial"] = partial.into();
                    }
                    if let Some(seed) = r.seed {
                        meta["seed"] = seed.into();
                    }
                    if let Some(squad) = r.squad.take() {
                        meta["squad"] = Value::Array(squad);
                    }
                }
                "event" => {
                    self.missing_clock +=
                        u64::from(r.observed_tick.is_none() || r.captured_at_ms.is_none());
                    let kind = r
                        .kind
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .context("事件缺少 kind")?;
                    if let Some(count) = self.events.get_mut(kind) {
                        *count += 1;
                    } else {
                        self.events.insert(kind.to_owned(), 1);
                    }
                }
                "tick" => {
                    self.snapshots += 1;
                    self.truncated += u64::from(r.truncated != Some(false) || r.units.is_none());
                    if let Some(tick) = r.observed_tick {
                        if let Some(previous) = self.last_snapshot {
                            let interval = tick.saturating_sub(previous);
                            self.max_interval = Some(self.max_interval.unwrap_or(0).max(interval));
                        }
                        self.last_snapshot = Some(tick);
                    } else {
                        self.missing_clock += 1;
                    }
                }
                "battle_end" => self.battle_end = true,
                "aggregate" => self.aggregate = true,
                "end" => {
                    self.lost = r.lost;
                    self.callback_drops = r.callback_drops;
                    self.reason = Some(r.reason.take());
                }
                _ => anyhow::bail!("未知记录类型"),
            }
            if let Some(audit) = &mut self.autochess {
                audit.observe(r);
            }
        }
        Ok(())
    }
}

pub(super) fn inspect(meta: Value, rows: Rows) -> Value {
    analyze(meta, rows, true)
}

fn analyze(mut meta: Value, mut rows: Rows, details: bool) -> Value {
    let mut s = Samples {
        autochess: autochess::Capture::new(&meta, details),
        ..Samples::default()
    };
    let error = s
        .read(&mut meta, &mut rows)
        .err()
        .map(|e| format!("第 {} 行，{e:#}", rows.line));
    let squad = meta["squad"].as_array().map_or(&[][..], Vec::as_slice);
    let mut gaps = vec![
        "observedTick 是回调时的延迟观测，capturedAtMs 是墙钟，不能换算逻辑帧、帧内顺序或精确延迟",
        "缺少完整对局输入摘要、逐帧单位状态及随机结果",
    ];
    for (missing, reason) in [
        (error.is_some(), "文件损坏或格式异常"),
        (!text(&meta["stageId"]), "关卡标识缺失"),
        (!text(&meta["app"]["version"]), "客户端版本缺失"),
        (!text(&meta["resVersion"]), "资源版本缺失"),
        (meta["partial"] != false, "未确认从战斗开始记录"),
        (!meta["seed"].is_i64(), "战斗种子缺失"),
        (squad.is_empty(), "阵容缺失"),
        (
            squad.iter().any(|u| {
                !text(&u["id"])
                    || !u["level"].is_i64()
                    || !u["elitePhase"].is_i64()
                    || !u["skillIndex"].is_i64()
                    || !u["skillLevel"].is_i64()
                    || !u["potentialRank"].is_i64()
                    || !u["favorBattlePhase"].is_i64()
                    || !u["uniequipLevel"].is_i64()
            }),
            "阵容练度、技能或模组输入不完整",
        ),
        (s.seq_breaks > 0, "记录序号不连续"),
        (s.events.is_empty(), "没有事件记录"),
        (s.missing_clock > 0, "事件或快照时间戳缺失"),
        (s.rewinds > 0, "观测帧倒退"),
        (s.snapshots == 0, "没有单位快照"),
        (s.max_interval.is_some_and(|n| n > 1), "快照采样不连续"),
        (s.truncated > 0, "单位快照截断或完整性未知"),
        (!s.battle_end, "缺少 battle_end"),
        (!s.aggregate, "缺少结算汇总"),
        (s.reason.is_none(), "缺少结束记录"),
        (
            s.lost.is_none() || s.callback_drops.is_none(),
            "丢失计数未知",
        ),
        (s.lost.is_some_and(|n| n > 0), "写入记录丢失"),
        (s.callback_drops.is_some_and(|n| n > 0), "采集回调丢失"),
    ] {
        if missing {
            gaps.push(reason);
        }
    }
    let mut report = json!({"format":"battle-truth-v2","status":"insufficient","stage":meta["stageId"],
        "client_version":meta["app"]["version"],"version":meta["resVersion"],"seed":meta["seed"],
        "squad_size":squad.len(),"partial":meta["partial"],"records":s.records,"events":s.events,
        "first_observed_tick":meta["observedTick"],"clock":"deferred_observation","delay_ms":null,
        "missing_clock":s.missing_clock,"rewinds":s.rewinds,"seq_breaks":s.seq_breaks,
        "snapshots":s.snapshots,"truncated_snapshots":s.truncated,"max_snapshot_interval":s.max_interval,
        "battle_end":s.battle_end,"aggregate":s.aggregate,"close_reason":s.reason,
        "lost":s.lost,"callback_drops":s.callback_drops,"error":error,"gaps":gaps});
    if let Some(audit) = s.autochess {
        report["autochess_diagnostics"] = audit.finish(error.is_some(), s.reason.is_some());
    }
    report
}

fn one(path: &Path) -> Result<Value> {
    let mut rows = Rows::open(path)?;
    let meta = rows.next()?.context("文件为空")?;
    Ok(analyze(meta, rows, false))
}

pub(super) fn directory(path: &Path) -> Result<Value> {
    let mut files = Vec::new();
    for item in fs::read_dir(path)? {
        let entry = item?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("ark-battle-truth-")
            && name.ends_with(".jsonl")
            && entry.file_type()?.is_file()
        {
            files.push(entry.path());
        }
    }
    files.sort();
    let mut reports = Vec::with_capacity(files.len());
    let mut by_stage = BTreeMap::<String, u64>::new();
    let mut by_client_version = BTreeMap::<String, u64>::new();
    let mut by_version = BTreeMap::<String, u64>::new();
    let mut by_gap = BTreeMap::<String, u64>::new();
    let mut counts = BTreeMap::<&str, u64>::new();
    let mut autochess = autochess::Directory::default();
    for path in files {
        let r = one(&path)
            .unwrap_or_else(|e| json!({"error":format!("{e:#}"),"gaps":["文件损坏或格式异常"]}));
        for (key, groups) in [
            ("stage", &mut by_stage),
            ("client_version", &mut by_client_version),
            ("version", &mut by_version),
        ] {
            *groups
                .entry(r[key].as_str().unwrap_or("unknown").to_owned())
                .or_default() += 1;
        }
        for gap in r["gaps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            *by_gap.entry(gap.to_owned()).or_default() += 1;
        }
        for (key, yes) in [
            ("damaged", !r["error"].is_null()),
            ("partial", r["partial"] == true),
            ("aggregate", r["aggregate"] == true),
            ("battle_end", r["battle_end"] == true),
            (
                "loss_unknown",
                r["lost"].is_null() || r["callback_drops"].is_null(),
            ),
            (
                "with_snapshots",
                r["snapshots"].as_u64().is_some_and(|n| n > 0),
            ),
            (
                "loss_reported",
                ["lost", "callback_drops", "seq_breaks"]
                    .iter()
                    .any(|k| r[*k].as_u64().is_some_and(|n| n > 0)),
            ),
        ] {
            *counts.entry(key).or_default() += u64::from(yes);
        }
        let mut report = json!({"file":path.file_name().unwrap().to_string_lossy(),
            "stage":r["stage"],"client_version":r["client_version"],"version":r["version"],"records":r["records"],
            "partial":r["partial"],"snapshots":r["snapshots"],"truncated_snapshots":r["truncated_snapshots"],
            "max_snapshot_interval":r["max_snapshot_interval"],"first_observed_tick":r["first_observed_tick"],
            "lost":r["lost"],"callback_drops":r["callback_drops"],"seq_breaks":r["seq_breaks"],
            "aggregate":r["aggregate"],"battle_end":r["battle_end"],"error":r["error"],"gaps":r["gaps"]});
        if let Some(summary) = r.get("autochess_diagnostics") {
            autochess.add(summary, &r["events"]);
            report["autochess_diagnostics"] = summary.clone();
            report["autochess_diagnostics"]["events"] = r["events"].clone();
        }
        reports.push(report);
    }
    let mut result = json!({"format":"battle-truth-v2-directory","status":"insufficient","files":reports.len(),
        "counts":counts,"by_stage":by_stage,"by_client_version":by_client_version,"by_version":by_version,
        "by_gap":by_gap,"reports":reports});
    if autochess.files > 0 {
        result["autochess_diagnostics"] = json!(autochess);
    }
    Ok(result)
}
