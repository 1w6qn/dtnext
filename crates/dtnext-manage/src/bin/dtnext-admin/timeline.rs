use super::{Cli, print_json};
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Subcommand};
use serde::Deserialize;
use serde_json::Value;
use std::fmt::Write;

#[derive(Args)]
pub(super) struct Filters {
    /// 匹配物品 ID、钱包字段名或回执中的奖励。
    #[arg(long, value_name = "ID")]
    item: Option<String>,
    /// 匹配变更路径，使用绝对 JSON Pointer，例如 /status/gold。
    #[arg(long)]
    path: Option<String>,
    /// 限定提交来源。
    #[arg(long, value_parser = ["endpoint", "command", "control", "period", "system"])]
    source: Option<String>,
}

#[derive(Args)]
pub(super) struct Explain {
    /// 操作名、编号或端点，例如 OP_USE_ITEM、2 或 battleFinish。
    operation: Option<String>,
    /// 本地仅有一位玩家时可省略。
    #[arg(long)]
    uid: Option<String>,
    #[command(flatten)]
    filters: Filters,
}

#[derive(Subcommand)]
pub(super) enum Player {
    /// 从新到旧查看满足全部条件的提交。快照替换后从新快照开始。
    Timeline {
        uid: String,
        /// 操作名、编号或端点，例如 OP_USE_ITEM、2 或 battleFinish。
        #[arg(long)]
        operation: Option<String>,
        #[command(flatten)]
        filters: Filters,
    },
    /// 查看一次提交的来源、规则、奖励和字段前后值。
    Event { uid: String, seq: u64 },
    /// 查看 (from, to] 区间内的净变化，序号取自 timeline。
    Diff {
        uid: String,
        #[arg(long)]
        from: u64,
        #[arg(long)]
        to: u64,
        /// 仅比较指定路径，使用绝对 JSON Pointer，例如 /status/gold。
        #[arg(long)]
        path: Option<String>,
    },
    /// 查看指定提交后的字段值。
    Field {
        uid: String,
        /// 绝对 JSON Pointer，例如 /status/gold。
        path: String,
        #[arg(long)]
        at: u64,
    },
    /// 查看指定提交后的完整分区，例如 inventory。
    Partition {
        uid: String,
        key: String,
        #[arg(long)]
        at: u64,
    },
}

fn encode(s: &str) -> String {
    let mut encoded = String::with_capacity(s.len());
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").unwrap();
        }
    }
    encoded
}

fn parameter(query: &mut String, name: &str, value: Option<&str>) -> Result<()> {
    if let Some(value) = value {
        ensure!(!value.trim().is_empty(), "{name} 不能为空");
        query.push(if query.is_empty() { '?' } else { '&' });
        write!(query, "{name}={}", encode(value))?;
    }
    Ok(())
}

impl Filters {
    fn query(&self, operation: Option<&str>) -> Result<String> {
        let mut query = String::new();
        for (name, value) in [
            ("itemId", self.item.as_deref()),
            ("operation", operation),
            ("path", self.path.as_deref()),
            ("source", self.source.as_deref()),
        ] {
            parameter(&mut query, name, value)?;
        }
        Ok(query)
    }
}

impl Cli {
    async fn get(&self, path: &str) -> Result<Value> {
        dtnext_manage::client::request(self.addr, &self.token_file, "GET", path, None).await
    }

    async fn timeline(&self, uid: &str, query: &str) -> Result<Value> {
        let path = format!("/admin/v1/players/{}/timeline{query}", encode(uid));
        self.get(&path).await
    }
}

impl Explain {
    pub(super) async fn run(&self, cli: &Cli) -> Result<()> {
        let query = self.filters.query(self.operation.as_deref())?;
        let uid = match &self.uid {
            Some(uid) => uid.clone(),
            None => {
                let page = cli.get("/admin/v1/players?limit=1").await?;
                let players = &page["data"];
                match players["total"].as_u64().context("管理面未返回玩家总数")? {
                    0 => bail!("本机存档尚无玩家"),
                    1 => players["items"][0]["uid"]
                        .as_str()
                        .context("缺少玩家 UID")?
                        .to_owned(),
                    _ => bail!("本机有多位玩家，请用 --uid 指定要查询的玩家"),
                }
            }
        };
        let page = cli.timeline(&uid, &query).await?;
        let seq = page["data"]["items"][0]["seq"]
            .as_str()
            .with_context(|| format!("玩家 {uid} 的保留记录中没有符合条件的提交"))?
            .parse()?;
        Player::Event { uid, seq }.run(cli).await
    }
}

impl Player {
    pub(super) async fn run(&self, cli: &Cli) -> Result<()> {
        let (uid, query) = match self {
            Self::Timeline {
                uid,
                filters,
                operation,
            } => (uid, filters.query(operation.as_deref())?),
            Self::Event { uid, seq } => (uid, format!("?seq={seq}")),
            Self::Diff {
                uid,
                from,
                to,
                path,
            } => {
                let mut query = format!("?from={from}&to={to}");
                parameter(&mut query, "path", path.as_deref())?;
                (uid, query)
            }
            Self::Field { uid, at, path } => (uid, format!("?at={at}&path={}", encode(path))),
            Self::Partition { uid, at, key } => {
                (uid, format!("?at={at}&partition={}", encode(key)))
            }
        };
        let response = cli.timeline(uid, &query).await?;
        if cli.json || cli.compact {
            return print_json(&response, cli.compact);
        }
        let data = &response["data"];
        match self {
            Self::Timeline { .. } => {
                let items = rows(data, "items")?;
                println!(
                    "玩家 {uid} · 匹配 {} 条 · 最多保留 {} 条",
                    items.len(),
                    data["capacity"]
                );
                if let (Some(first), Some(last)) =
                    (data["oldest"].as_str(), data["latest"].as_str())
                {
                    println!("保留序号 #{first} 至 #{last}");
                }
                if data["incomplete"] == true {
                    println!("保留记录中有未展开的变更或奖励，筛选结果可能不完整。");
                }
                for event in items {
                    summary(event)?;
                }
            }
            Self::Event { .. } => {
                println!("玩家 {uid}");
                summary(&data["event"])?;
                evidence(data)?;
                changes(data)?;
            }
            Self::Diff { from, to, path, .. } => {
                println!("玩家 {uid} · ({from}, {to}] · {} 次提交", data["events"]);
                if let Some(path) = path {
                    println!("比较路径  {path}");
                }
                omitted(data)?;
                changes(data)?;
            }
            Self::Partition { key, at, .. } | Self::Field { path: key, at, .. } => {
                println!("玩家 {uid} · #{at} · {key}");
                match data["exists"].as_bool() {
                    Some(true) => {
                        let value = data.get("value").context("缺少历史值")?;
                        println!("{}", serde_json::to_string_pretty(value)?);
                    }
                    Some(false) => println!("该序号下 {key} 不存在"),
                    None => bail!("未返回历史值的存在状态"),
                }
            }
        }
        Ok(())
    }
}

fn rows<'a>(data: &'a Value, key: &str) -> Result<&'a [Value]> {
    data[key]
        .as_array()
        .map(Vec::as_slice)
        .with_context(|| format!("缺少 {key} 列表"))
}

fn omitted(data: &Value) -> Result<()> {
    let keys = Vec::<&str>::deserialize(&data["omitted"])?;
    if !keys.is_empty() {
        println!("  未展开的分区  {}", keys.join("、"));
    }
    Ok(())
}

fn summary(event: &Value) -> Result<()> {
    let seq = event["seq"].as_str().context("缺少提交序号")?;
    let time = match event["ts"].as_i64().context("缺少时间戳")? {
        0 => "时间未记录".to_owned(),
        ts => ts.to_string(),
    };
    let op = event["operation"].as_str().context("缺少操作名")?;
    let durability = event["durability"].as_str().context("缺少耐久级别")?;
    let partitions = Vec::<&str>::deserialize(&event["partitions"])?;
    let mut line = format!("#{seq}  {time}  {op} ({})  {durability}", event["op"]);
    for (key, label) in [
        ("source", "来源 "),
        ("endpoint", ""),
        ("command", "命令 "),
        ("stageId", "关卡 "),
    ] {
        if let Some(text) = event[key].as_str().filter(|s| !s.is_empty()) {
            write!(line, "  {label}{text}")?;
        }
    }
    if let Some(count) = event["auxiliary"].as_u64().filter(|n| *n > 0) {
        write!(line, "  {count} 条辅助记录")?;
    }
    if event["snapshot"] == true {
        line.push_str("  快照起点");
    }
    println!(
        "{line}  {}  {} 项变更",
        partitions.join("、"),
        event["changeCount"]
    );
    if let Some(origin) = event["origin"].as_str().filter(|s| !s.is_empty()) {
        println!("  源码  {origin}");
    }
    if event["rewardsTruncated"] == true {
        println!("  奖励列表仅保留了部分记录");
    }
    omitted(event)
}

fn changes(data: &Value) -> Result<()> {
    let rows = rows(data, "changes")?;
    if rows.is_empty() {
        println!("  无可展示的字段变化");
    }
    for change in rows {
        let mut path = String::new();
        for key in Vec::<&str>::deserialize(&change["path"])? {
            path.push('/');
            path.push_str(&key.replace('~', "~0").replace('/', "~1"));
        }
        let value = |key: &str| {
            change
                .get(key)
                .map_or_else(|| "不存在".to_owned(), Value::to_string)
        };
        println!("  {path}  {} → {}", value("before"), value("after"));
    }
    Ok(())
}

fn evidence(data: &Value) -> Result<()> {
    if let Some(writers) = data["writers"].as_object() {
        for (partition, writer) in writers {
            println!("  最后写入  {partition}  {}", writer.as_str().context("分区写入位置无效")?);
        }
    }
    let battle = &data["battle"];
    // 较早记录只在战斗信息内保存规则和奖励。
    let field = |key: &str| data.get(key).or_else(|| battle.get(key));
    if let Some(rules) = field("rules") {
        for rule in Vec::<&str>::deserialize(rules)? {
            println!("  规则  {rule}");
        }
    }
    if !battle.is_null() {
        let phase = match battle["phase"].as_str() {
            Some("start") => "战斗开始",
            Some("finish") => "战斗结算",
            _ => bail!("未知战斗阶段"),
        };
        println!("{phase}");
        for (name, value) in battle["facts"].as_object().context("缺少战斗数据")? {
            if let Some(text) = value.as_str() {
                println!("  {name}  {text}");
            } else {
                println!("  {name}  {value}");
            }
        }
    }
    if let Some(rewards) = field("rewards") {
        for reward in rewards.as_array().context("奖励列表无效")? {
            let source = reward["source"].as_str().context("缺少奖励来源")?;
            let id = reward["id"].as_str().context("缺少奖励 ID")?;
            let kind = reward["type"].as_str().context("缺少奖励类型")?;
            println!("  奖励  {source}  {id} × {}  {kind}", reward["count"]);
        }
    }
    Ok(())
}
