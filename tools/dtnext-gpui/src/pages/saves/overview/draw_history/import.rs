//! Bounded, read-only import. Project only draw fields; never open an
//! account archive, follow links from a file or combine ledgers.
use super::{DrawBatch, DrawOperator};
use crate::{backend, path_text};
use anyhow::{Context as _, Result, ensure};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_PULLS: usize = 20_000;
const MAX_POOLS: usize = 512;
const MAX_GAPS: usize = 128;

pub(super) struct Import {
    pub(super) history: Vec<DrawBatch>,
    pub(super) pools: BTreeMap<String, String>,
    pub(super) details: Vec<String>,
    pub(super) coverage: Option<(i64, i64)>,
    pub(super) gaps: Vec<(i64, i64)>,
    pub(super) uncertain_order: bool,
}

// Reject out-of-range timestamps before consulting the system time zone.
pub(super) fn valid(value: i64) -> bool {
    (1..=253_402_214_399).contains(&value)
}

pub(super) fn time(value: i64) -> Option<chrono::DateTime<chrono::Local>> {
    valid(value).then_some(())?;
    chrono::DateTime::from_timestamp(value, 0).map(|t| t.with_timezone(&chrono::Local))
}

fn stamp(v: &Value) -> Result<i64> {
    let n = v
        .as_i64()
        .or_else(|| v.as_str()?.parse().ok())
        .context("时间要用 Unix 秒或 13 位毫秒")?;
    let seconds = if (1_000_000_000_000..10_000_000_000_000).contains(&n) {
        n / 1000
    } else {
        n
    };
    ensure!(valid(seconds), "时间超出范围");
    Ok(seconds)
}

fn span(item: &Value) -> Result<(i64, i64)> {
    let a = stamp(&item["startTs"])?;
    let b = stamp(&item["endTs"])?;
    ensure!(a <= b, "时间区间起点晚于终点");
    Ok((a, b))
}

fn field(v: &Value) -> Result<String> {
    let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
        ensure!(v.is_null() || v.is_string(), "名称和编号应使用文字");
        return Ok(String::new());
    };
    ensure!(
        s.chars().count() <= 128 && !s.chars().any(char::is_control),
        "名称或编号过长或含控制字符"
    );
    Ok(s.to_owned())
}

fn actor(v: &Value) -> Result<DrawOperator> {
    let id = field(v.get("id").unwrap_or(&v["charId"]))?;
    let name = field(&v["name"])?;
    ensure!(!name.is_empty() || !id.is_empty(), "缺少干员名或编号");
    let stars = match (
        v.get("stars").filter(|n| !n.is_null()),
        v.get("rarity").filter(|n| !n.is_null()),
    ) {
        (None, None) => None,
        (Some(n), None) => Some(
            n.as_i64()
                .filter(|n| (1..=6).contains(n))
                .context("stars 需为 1–6")?,
        ),
        (None, Some(n)) => Some(
            n.as_i64()
                .filter(|n| (0..=5).contains(n))
                .context("rarity 需为 0–5")?
                + 1,
        ),
        _ => anyhow::bail!("请只保留 stars 或 rarity 其中一个星级字段"),
    };
    let is_new = match &v["isNew"] {
        value if value.is_null() || *value == false || *value == 0 => false,
        value if *value == true || *value == 1 => true,
        _ => anyhow::bail!("isNew 需为布尔值或 0/1"),
    };
    Ok(DrawOperator {
        name: if name.is_empty() { id.clone() } else { name },
        id,
        stars,
        is_new,
    })
}

fn batch(v: &Value) -> Result<DrawBatch> {
    let ts = stamp(&v["ts"])?;
    let pool_id = field(&v["poolId"])?;
    let pool_name = field(v.get("poolName").unwrap_or(&v["pool"]))?;
    ensure!(
        !pool_id.is_empty() || !pool_name.is_empty(),
        "缺少卡池名或编号"
    );
    let chars = v["chars"].as_array().context("缺少 chars 数组")?;
    ensure!((1..=10).contains(&chars.len()), "每批需含 1–10 个结果");
    Ok(DrawBatch {
        ts,
        pool_name: if pool_name.is_empty() {
            pool_id.clone()
        } else {
            pool_name
        },
        pool_id,
        chars: chars.iter().map(actor).collect::<Result<_>>()?,
    })
}

pub(super) fn read(path: &Path) -> Result<Import> {
    let path = backend::local(&path_text(path))
        .map_err(|_| anyhow::anyhow!("请选择本机磁盘的记录文件"))?;
    ensure!(
        path.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
        "仅接受本机逐抽记录 JSON"
    );
    let doc = backend::read_json(&path, MAX_BYTES)
        .map_err(|_| anyhow::anyhow!("读取失败，请检查 JSON 格式及 4 MiB 大小限制"))?;
    for root in [&doc, &doc["data"]] {
        ensure!(
            ![
                "user", "account", "token", "secret", "password", "session", "syncData", "troop",
                "status", "cookie"
            ]
            .iter()
            .any(|key| root.get(*key).is_some()),
            "请仅选择寻访列表，不要导入账号、凭据或存档"
        );
    }
    let mut sources = [
        Some(&doc),
        doc.get("records"),
        doc.get("drawHistory"),
        doc.get("list"),
        doc.pointer("/data/list"),
    ]
    .into_iter()
    .flatten()
    .filter_map(Value::as_array);
    let rows = sources
        .next()
        .context("找不到寻访列表。支持数组、records、list、data.list 或 drawHistory")?;
    ensure!(sources.next().is_none(), "只接受单一来源的逐抽列表");
    ensure!(rows.len() <= MAX_PULLS, "文件最多包含 20,000 抽");
    let coverage = doc.get("coverage").map(span).transpose()?;
    let mut gaps = vec![];
    if let Some(declared) = doc.pointer("/coverage/gaps") {
        let list = declared.as_array().context("coverage.gaps 需要区间数组")?;
        ensure!(list.len() <= MAX_GAPS, "缺失区间过多");
        for item in list {
            let (a, b) = span(item)?;
            ensure!(
                coverage.is_some_and(|(lo, hi)| lo <= a && b <= hi),
                "缺失区间超出声明范围"
            );
            gaps.push((a, b));
        }
        gaps.sort_unstable();
        ensure!(
            gaps.windows(2).all(|pair| pair[0].1 < pair[1].0),
            "缺失区间重叠"
        );
    }
    let mut history = Vec::with_capacity(rows.len());
    let mut pulls = 0;
    let mut pools = BTreeMap::new();
    for (index, v) in rows.iter().enumerate() {
        let entry = batch(v).with_context(|| format!("第 {} 批格式不正确", index + 1))?;
        pulls += entry.chars.len();
        ensure!(pulls <= MAX_PULLS, "文件最多包含 20,000 抽");
        ensure!(
            coverage.is_none_or(|(a, b)| (a..=b).contains(&entry.ts))
                && !gaps.iter().any(|(a, b)| (*a..=*b).contains(&entry.ts)),
            "第 {} 批与声明的时间范围或缺失区间冲突",
            index + 1
        );
        pools
            .entry(super::pool_key(&entry))
            .or_insert_with(|| entry.pool_name.clone());
        ensure!(pools.len() <= MAX_POOLS, "卡池数量超限");
        history.push(entry);
    }
    // Preserve, rather than silently discard, same-second batches. A file
    // cannot establish their order, so do not derive a streak from them.
    history.sort_by_key(|row| row.ts);
    let uncertain_order = history.windows(2).any(|pair| pair[0].ts == pair[1].ts);
    let mut loaded = Import {
        history,
        pools,
        coverage,
        gaps,
        uncertain_order,
        details: Vec::new(),
    };
    loaded.details = super::coverage::details(&loaded.history, Some(&loaded));
    Ok(loaded)
}
