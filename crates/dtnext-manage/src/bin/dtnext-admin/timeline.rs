use super::{print_json, Cli};
use anyhow::{bail, ensure, Context, Result};
use clap::{Args, Subcommand};
use dtnext_ops::control::timeline::{
    pointer, Change, Path, Phase, Record, Summary, TimelineSource,
};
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
    path: Option<Path>,
    /// 限定提交来源。
    #[arg(long, value_parser = TimelineSource::OPTIONS.map(|(source, _)| source.as_str()))]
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
        path: Option<Path>,
    },
    /// 查看指定提交后的字段值。
    Field {
        uid: String,
        /// 绝对 JSON Pointer，例如 /status/gold。
        path: Path,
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
            (
                "path",
                self.path.as_ref().map(ToString::to_string).as_deref(),
            ),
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

fn at_query(at: u64, path: &Path) -> String {
    format!("?at={at}&path={}", encode(&path.to_string()))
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
                parameter(
                    &mut query,
                    "path",
                    path.as_ref().map(ToString::to_string).as_deref(),
                )?;
                (uid, query)
            }
            Self::Field { uid, at, path } => (uid, at_query(*at, path)),
            Self::Partition { uid, at, key } => {
                let path = Path::partition(key.clone()).map_err(anyhow::Error::msg)?;
                (uid, at_query(*at, &path))
            }
        };
        let response = cli.timeline(uid, &query).await?;
        if cli.json || cli.compact {
            return print_json(&response, cli.compact);
        }
        let data = &response["data"];
        match self {
            Self::Timeline { .. } => {
                let items = Vec::<Summary>::deserialize(&data["items"])?;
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
                for event in &items {
                    summary(event)?;
                }
            }
            Self::Event { .. } => {
                println!("玩家 {uid}");
                let record = Record::deserialize(data)?;
                summary(&record.event)?;
                evidence(&record)?;
                changes(&record.changes);
            }
            Self::Diff { from, to, path, .. } => {
                println!("玩家 {uid} · ({from}, {to}] · {} 次提交", data["events"]);
                if let Some(path) = path {
                    println!("比较路径  {path}");
                }
                omitted(&Vec::<String>::deserialize(&data["omitted"])?);
                changes(&Vec::<Change>::deserialize(&data["changes"])?);
            }
            Self::Partition { at, .. } | Self::Field { at, .. } => {
                let path = Vec::<String>::deserialize(&data["path"])?;
                let key = pointer(&path);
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

fn omitted(keys: &[String]) {
    if !keys.is_empty() {
        println!("  未展开的分区  {}", keys.join("、"));
    }
}

fn summary(event: &Summary) -> Result<()> {
    let time = match event.ts {
        0 => "时间未记录".to_owned(),
        ts => ts.to_string(),
    };
    let mut line = format!(
        "#{}  {time}  {} ({})  {}",
        event.seq, event.operation, event.op, event.durability
    );
    for (value, label) in [
        (event.source.map(TimelineSource::as_str), "来源 "),
        (event.endpoint.as_deref(), ""),
        (event.command.as_deref(), "命令 "),
        (event.stage_id.as_deref(), "关卡 "),
    ] {
        if let Some(text) = value.filter(|s| !s.is_empty()) {
            write!(line, "  {label}{text}")?;
        }
    }
    if event.auxiliary > 0 {
        write!(line, "  {} 条辅助记录", event.auxiliary)?;
    }
    if event.snapshot {
        line.push_str("  快照起点");
    }
    println!(
        "{line}  {}  {} 项变更",
        event.partitions.join("、"),
        event.change_count
    );
    if let Some(origin) = &event.origin {
        println!("  源码  {origin}");
    }
    if event.rewards_truncated {
        println!("  奖励列表仅保留了部分记录");
    }
    omitted(&event.omitted);
    Ok(())
}

fn changes(rows: &[Change]) {
    if rows.is_empty() {
        println!("  无可展示的字段变化");
    }
    let value = |v: &Option<Value>| {
        v.as_ref()
            .map_or_else(|| "不存在".to_owned(), Value::to_string)
    };
    for change in rows {
        println!(
            "  {}  {} → {}",
            pointer(&change.path),
            value(&change.before),
            value(&change.after)
        );
    }
}

fn evidence(record: &Record) -> Result<()> {
    for (partition, writer) in &record.writers {
        println!("  最后写入  {partition}  {writer}");
    }
    for rule in &record.rules {
        println!("  规则  {rule}");
    }
    if let Some(battle) = &record.battle {
        let phase = match battle.phase {
            Phase::Start => "战斗开始",
            Phase::Finish => "战斗结算",
        };
        println!("{phase}");
        for (name, value) in battle.facts.as_object().context("缺少战斗数据")? {
            if let Some(text) = value.as_str() {
                println!("  {name}  {text}");
            } else {
                println!("  {name}  {value}");
            }
        }
    }
    for reward in &record.rewards {
        println!(
            "  奖励  {}  {} × {}  {}",
            reward.source, reward.id, reward.count, reward.kind
        );
    }
    Ok(())
}
