use super::{Cli, print_json};
use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;
use serde::Deserialize;
use serde_json::Value;
use std::fmt::Write;

#[derive(Subcommand)]
pub(super) enum Player {
    /// 按提交序号从新到旧查看最近的记录。快照替换后从新快照开始。
    Timeline {
        uid: String,
        /// 匹配物品 ID、钱包字段名或战斗回执中的奖励。
        #[arg(long, value_name = "ID")]
        item: Option<String>,
        /// 按操作筛选，例如 battleFinish。
        #[arg(long)]
        operation: Option<String>,
    },
    /// 查看一次提交的前后值、战斗规则及奖励来源。
    Event { uid: String, seq: u64 },
    /// 查看 (from, to] 区间内的净变化，序号取自 timeline。
    Diff {
        uid: String,
        #[arg(long)]
        from: u64,
        #[arg(long)]
        to: u64,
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

fn filters(item: Option<&str>, operation: Option<&str>) -> Result<String> {
    let mut query = String::new();
    for (name, value) in [("itemId", item), ("operation", operation)] {
        if let Some(value) = value {
            ensure!(!value.trim().is_empty(), "{name} 不能为空");
            query.push(if query.is_empty() { '?' } else { '&' });
            write!(query, "{name}={}", encode(value))?;
        }
    }
    Ok(query)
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

pub(super) async fn explain(cli: &Cli, operation: &str, uid: Option<&str>) -> Result<()> {
    let uid = match uid {
        Some(uid) => uid.to_owned(),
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
    let page = cli.timeline(&uid, &filters(None, Some(operation))?).await?;
    let seq = page["data"]["items"][0]["seq"]
        .as_str()
        .with_context(|| format!("玩家 {uid} 的保留记录中没有 {operation} 提交"))?
        .parse()?;
    Player::Event { uid, seq }.run(cli).await
}

impl Player {
    pub(super) async fn run(&self, cli: &Cli) -> Result<()> {
        let (uid, query) = match self {
            Self::Timeline {
                uid,
                item,
                operation,
            } => (uid, filters(item.as_deref(), operation.as_deref())?),
            Self::Event { uid, seq } => (uid, format!("?seq={seq}")),
            Self::Diff { uid, from, to } => (uid, format!("?from={from}&to={to}")),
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
                    println!("保留记录中有未展开的变更，物品追溯可能不完整。");
                }
                for event in items {
                    summary(event)?;
                }
            }
            Self::Event { .. } => {
                println!("玩家 {uid}");
                summary(&data["event"])?;
                if !data["battle"].is_null() {
                    battle(&data["battle"])?;
                }
                changes(data)?;
            }
            Self::Diff { from, to, .. } => {
                println!("玩家 {uid} · ({from}, {to}] · {} 次提交", data["events"]);
                omitted(data)?;
                changes(data)?;
            }
            Self::Partition { key, at, .. } => {
                println!("玩家 {uid} · #{at} · {key}");
                match data["exists"].as_bool() {
                    Some(true) => println!(
                        "{}",
                        serde_json::to_string_pretty(
                            data.get("value").context("缺少历史分区内容")?
                        )?
                    ),
                    Some(false) => println!("该序号下分区不存在"),
                    None => bail!("未返回历史分区状态"),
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
    if let Some(path) = event["endpoint"].as_str() {
        write!(line, "  {path}")?;
    }
    if let Some(id) = event["stageId"].as_str() {
        write!(line, "  关卡 {id}")?;
    }
    if event["snapshot"] == true {
        line.push_str("  快照起点");
    }
    println!(
        "{line}  {}  {} 项变更",
        partitions.join("、"),
        event["changeCount"]
    );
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

fn battle(data: &Value) -> Result<()> {
    let phase = match data["phase"].as_str() {
        Some("start") => "战斗开始",
        Some("finish") => "战斗结算",
        _ => bail!("未知战斗阶段"),
    };
    println!("{phase}");
    for rule in Vec::<&str>::deserialize(&data["rules"])? {
        println!("  {rule}");
    }
    for (name, value) in data["facts"].as_object().context("缺少战斗数据")? {
        if let Some(text) = value.as_str() {
            println!("  {name}  {text}");
        } else {
            println!("  {name}  {value}");
        }
    }
    for reward in rows(data, "rewards")? {
        let source = reward["source"].as_str().context("缺少奖励来源")?;
        let id = reward["id"].as_str().context("缺少奖励 ID")?;
        let kind = reward["type"].as_str().context("缺少奖励类型")?;
        println!("  {source}  {id} × {}  {kind}", reward["count"]);
    }
    Ok(())
}
