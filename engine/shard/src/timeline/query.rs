use super::*;
use crate::{validate_control_token, ControlError, ControlResult, ShardWorker};
use dtnext_data::Package;
use dtnext_ops::control::{TimelineQuery, TimelineResult};
use dtnext_rules::item::{item_type_name, wallet_currency, wallet_item_type};
use dtnext_state::WalletCurrency;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, value::RawValue, Value};
use std::collections::{BTreeMap, BTreeSet};

impl ShardWorker {
    pub(crate) fn control_timeline(
        &mut self,
        uid: &str,
        query: TimelineQuery,
    ) -> ControlResult<TimelineResult> {
        validate_control_token(uid, "uid")?;
        let storage_error = |e: anyhow::Error| ControlError::new(format!("读取时间轴失败：{e:#}"));
        if !self.known_player(uid).map_err(storage_error)? {
            return Ok(Ok(None));
        }
        if let Some(path) = query.path() {
            let partition = &path[0];
            if partition == EXT_PARTITION {
                return Ok(Err("时间轴不记录服务端扩展分区".into()));
            }
            validate_control_token(partition, "partition")?;
        }
        let current = if let TimelineQuery::At { path, .. } = &query {
            let root = self
                .player_mut(uid)
                .map_err(storage_error)?
                .player
                .get(&[&path[0]]);
            descend(root, &path[1..])
        } else {
            None
        };
        let Some(store) = &self.store else {
            return Ok(Err("内存分片未启用持久化时间轴".into()));
        };
        let window = store.history_window(uid).map_err(storage_error)?;
        let rows = window.slots().map(|slot| store.history_row(uid, slot));
        let value = match query {
            TimelineQuery::List {
                item_id,
                operation,
                path,
                source,
            } => {
                let item = item_id
                    .as_deref()
                    .map(|id| Item::new(id, self.resources.package.as_deref()));
                list(
                    rows,
                    item.as_ref(),
                    operation.as_deref(),
                    path.as_deref(),
                    source,
                )
            }
            TimelineQuery::Event(seq) => event(rows, seq),
            TimelineQuery::Diff { from, to, path } => diff(rows, from, to, path.as_deref()),
            TimelineQuery::At { seq, path } => at(rows, seq, &path, current),
        };
        Ok(value
            .and_then(|body| {
                if serde_json::to_vec(&body)?.len() > RESPONSE_BUDGET {
                    anyhow::bail!("历史结果过大，请缩小比较范围或改查单次变更");
                }
                Ok(Some(body))
            })
            .map_err(|error| error.to_string()))
    }
}

fn missing(seq: u64) -> anyhow::Error {
    anyhow::anyhow!("序号 {seq} 不在该玩家当前保留的历史中，请刷新时间轴")
}

// 常规列表只读摘要。筛选、比较和历史还原按需解码各部分。
#[derive(Deserialize)]
struct Row<'a> {
    event: Summary,
    #[serde(borrow)]
    changes: &'a RawValue,
    #[serde(borrow)]
    writers: Option<&'a RawValue>,
    #[serde(borrow)]
    rules: Option<&'a RawValue>,
    #[serde(borrow)]
    rewards: Option<&'a RawValue>,
    #[serde(borrow)]
    battle: Option<&'a RawValue>,
}

fn decode<T: DeserializeOwned + Default>(raw: Option<&RawValue>) -> Result<T> {
    Ok(match raw {
        Some(raw) => serde_json::from_str(raw.get())?,
        None => T::default(),
    })
}

impl<'a> Row<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self> {
        let mut row: Self = serde_json::from_slice(bytes)?;
        // 早期时间轴将规则和奖励放在战斗详情，读取时统一成顶层字段。
        if let (None, Some(battle)) = (row.rewards, row.battle) {
            #[derive(Deserialize)]
            struct Legacy<'a> {
                #[serde(borrow)]
                rules: &'a RawValue,
                #[serde(borrow)]
                rewards: &'a RawValue,
                truncated: bool,
            }
            let details: Legacy = serde_json::from_str(battle.get())?;
            row.rules = Some(details.rules);
            row.rewards = Some(details.rewards);
            row.event.rewards_truncated |= details.truncated;
        }
        Ok(row)
    }

    fn changes(&self) -> Result<Vec<Change>> {
        Ok(serde_json::from_str(self.changes.get())?)
    }

    fn record(self) -> Result<Record> {
        Ok(Record {
            changes: self.changes()?,
            event: self.event,
            writers: decode(self.writers)?,
            rules: decode(self.rules)?,
            rewards: decode(self.rewards)?,
            battle: decode(self.battle)?,
        })
    }
}

fn event(rows: impl Iterator<Item = Result<Vec<u8>>>, seq: u64) -> Result<Value> {
    let key = seq.to_string();
    for row in rows {
        let bytes = row?;
        let row = Row::read(&bytes)?;
        if row.event.seq == key {
            return serde_json::to_value(row.record()?).context("无法读取该条记录");
        }
    }
    Err(missing(seq))
}

fn list(
    rows: impl Iterator<Item = Result<Vec<u8>>>,
    item: Option<&Item<'_>>,
    operation: Option<&str>,
    path: Option<&[String]>,
    source: Option<TimelineSource>,
) -> Result<Value> {
    let (mut oldest, mut latest) = (None, None);
    let mut incomplete = false;
    let mut items = Vec::new();
    for row in rows {
        let bytes = row?;
        let row = Row::read(&bytes)?;
        let event = &row.event;
        latest.get_or_insert_with(|| event.seq.clone());
        oldest = Some(event.seq.clone());
        if source.is_some_and(|s| event.source != Some(s))
            || operation.is_some_and(|op| !matches_operation(event, op))
        {
            continue;
        }
        if let Some(path) = path {
            if event.omitted.contains(&path[0]) {
                incomplete = true;
                continue;
            }
            if !event.partitions.contains(&path[0]) {
                continue;
            }
        }
        incomplete |= (item.is_some() || path.is_none())
            && (event.rewards_truncated
                || event
                    .omitted
                    .iter()
                    .any(|key| ITEM_PARTITIONS.contains(&key.as_str())));
        if item.is_some() || path.is_some() {
            let changes = row.changes()?;
            if let Some(item) = item {
                if !item.touches(&changes) && !item.rewarded(&decode::<Vec<Reward>>(row.rewards)?) {
                    continue;
                }
            }
            if path.is_some_and(|p| {
                !changes
                    .into_iter()
                    .any(|change| within(change, p).is_some())
            }) {
                continue;
            }
        }
        items.push(row.event);
    }
    let currency = item.and_then(|item| item.currency);
    Ok(json!({
        "items": items, "capacity": CAPACITY, "oldest": oldest, "latest": latest, "incomplete": incomplete,
        "sources": TimelineSource::OPTIONS, "walletFields": WalletCurrency::ALL.map(WalletCurrency::status_field),
        "itemField": currency.map(WalletCurrency::status_field),
        "itemType": currency.and_then(wallet_item_type),
    }))
}

fn matches_operation(event: &Summary, name: &str) -> bool {
    if let Ok(op) = name.parse::<u16>() {
        return event.op == op;
    }
    let normalize = |s: &str| s.replace('_', "").to_ascii_lowercase();
    let key = normalize(name);
    match (key.as_str(), event.phase) {
        ("battlestart", Some(phase)) => return phase == Phase::Start,
        ("battlefinish", Some(phase)) => return phase == Phase::Finish,
        _ => {}
    }
    normalize(&event.operation).contains(&key)
        || [event.endpoint.as_deref(), event.command.as_deref()]
            .into_iter()
            .flatten()
            .any(|name| normalize(name).contains(&key))
}

struct Item<'a> {
    id: &'a str,
    currency: Option<WalletCurrency>,
}

impl<'a> Item<'a> {
    fn new(id: &'a str, package: Option<&Package>) -> Self {
        let currency = match id {
            dtnext_rules::battle::GOLD_ID => Some(WalletCurrency::Gold),
            dtnext_rules::battle::CAMPAIGN_DIAMOND_ID => Some(WalletCurrency::DiamondShard),
            _ => WalletCurrency::from_status_field(id)
                .or_else(|| wallet_currency(id))
                .or_else(|| wallet_currency(&item_type_name(package?, id)?)),
        };
        Self { id, currency }
    }

    fn rewarded(&self, rewards: &[Reward]) -> bool {
        rewards.iter().any(|reward| {
            reward.id == self.id
                || self
                    .currency
                    .is_some_and(|currency| wallet_currency(&reward.kind) == Some(currency))
        })
    }

    fn touches(&self, changes: &[Change]) -> bool {
        changes.iter().any(|change| {
            let id = match (change.path[0].as_str(), self.currency) {
                ("inventory" | "consumable", _) => self.id,
                ("status", Some(currency)) => currency.status_field(),
                _ => return false,
            };
            match change.path.get(1) {
                Some(key) => key == id,
                None => {
                    change.before.as_ref().and_then(|v| v.get(id))
                        != change.after.as_ref().and_then(|v| v.get(id))
                }
            }
        })
    }
}

fn descend(mut value: Option<Value>, path: &[String]) -> Option<Value> {
    let mut node = value.as_mut()?;
    for key in path {
        node = match node {
            Value::Array(items) => {
                if key.starts_with('+') || (key.len() > 1 && key.starts_with('0')) {
                    return None;
                }
                items.get_mut(key.parse::<usize>().ok()?)?
            }
            other => other.get_mut(key.as_str())?,
        };
    }
    Some(node.take())
}

// 数组、整段增删等只记录祖先。投影后同一数组其他元素的变化不计入所选字段。
fn within(change: Change, path: &[String]) -> Option<Change> {
    if change.path.starts_with(path) {
        return Some(change);
    }
    let suffix = path.strip_prefix(change.path.as_slice())?;
    let before = descend(change.before, suffix);
    let after = descend(change.after, suffix);
    (before != after).then(|| Change {
        path: path.to_vec(),
        before,
        after,
    })
}

fn at(
    rows: impl Iterator<Item = Result<Vec<u8>>>,
    seq: u64,
    path: &[String],
    mut value: Option<Value>,
) -> Result<Value> {
    let target = seq.to_string();
    let key = &path[0];
    for row in rows {
        let bytes = row?;
        let row = Row::read(&bytes)?;
        let event = &row.event;
        if event.seq == target {
            let mut result =
                json!({"at":target, "partition":key, "path":path, "exists":value.is_some()});
            if let Some(value) = value {
                result["value"] = value;
            }
            return Ok(result);
        }
        if !event.partitions.contains(key) {
            continue;
        }
        ensure!(
            !event.omitted.contains(key),
            "序号 {} 的 {key} 分区变化过大，无法准确还原更早的内容",
            event.seq
        );
        for change in row.changes()?.into_iter().filter_map(|c| within(c, path)) {
            replace(&mut value, &change.path[path.len()..], change.before)?;
        }
    }
    Err(missing(seq))
}

fn replace(root: &mut Option<Value>, path: &[String], value: Option<Value>) -> Result<()> {
    let Some((key, parents)) = path.split_last() else {
        *root = value;
        return Ok(());
    };
    let mut node = root.as_mut().context("时间轴中缺少分区")?;
    for segment in parents {
        node = node.get_mut(segment).context("时间轴中缺少父对象")?;
    }
    let parent = node.as_object_mut().context("历史路径的父级不是对象")?;
    match value {
        Some(v) => {
            parent.insert(key.clone(), v);
        }
        None => {
            parent.remove(key);
        }
    }
    Ok(())
}

// 行按新到旧保存。只合并 (from, to] 内的实际字段，不依赖此后是否仍有完整分区。
fn diff(
    rows: impl Iterator<Item = Result<Vec<u8>>>,
    from: u64,
    to: u64,
    path: Option<&[String]>,
) -> Result<Value> {
    let (start, end) = (from.to_string(), to.to_string());
    let mut interval = Vec::new();
    let mut reached_end = false;
    for row in rows {
        let bytes = row?;
        let row = Row::read(&bytes)?;
        let event = &row.event;
        reached_end |= event.seq == end;
        if !reached_end {
            continue;
        }
        if event.seq == start {
            return net_changes(&interval, from, to);
        }
        if path.is_some_and(|p| !event.partitions.contains(&p[0])) {
            continue;
        }
        let mut changes = row.changes()?;
        let mut omitted = row.event.omitted;
        if let Some(path) = path {
            omitted.retain(|key| key == &path[0]);
            changes = changes
                .into_iter()
                .filter_map(|c| within(c, path))
                .collect();
            if changes.is_empty() && omitted.is_empty() {
                continue;
            }
        }
        interval.push(Edits { changes, omitted });
    }
    Err(missing(if reached_end { from } else { to }))
}

struct Edits {
    changes: Vec<Change>,
    omitted: Vec<String>,
}

fn net_changes(interval: &[Edits], from: u64, to: u64) -> Result<Value> {
    let omitted: BTreeSet<_> = interval.iter().flat_map(|r| &r.omitted).collect();
    let edits = || {
        interval
            .iter()
            .rev()
            .flat_map(|r| &r.changes)
            .filter(|c| !omitted.contains(&c.path[0]))
    };
    // 同一路径可能先修改子键再整体替换。以期间最短的变更路径为根，向两端还原。
    let paths: BTreeSet<_> = edits().map(|c| &c.path).collect();
    let mut groups = BTreeMap::<&Vec<String>, Vec<&Change>>::new();
    for path in paths {
        if !groups
            .last_key_value()
            .is_some_and(|(root, _)| path.starts_with(root))
        {
            groups.insert(path, Vec::new());
        }
    }
    for change in edits() {
        let (_, group) = groups
            .range_mut::<&Vec<String>, _>(..=&change.path)
            .next_back()
            .expect("change has a root");
        group.push(change);
    }
    let mut changes = Vec::new();
    for (path, group) in groups {
        let at_root = |c: &&Change| c.path == *path;
        let first = group.iter().position(at_root).expect("root change present");
        let last = group
            .iter()
            .rposition(at_root)
            .expect("root change present");
        let mut before = group[first].before.clone();
        let mut after = group[last].after.clone();
        for c in group[..first].iter().rev() {
            replace(&mut before, &c.path[path.len()..], c.before.clone())?;
        }
        for c in &group[last + 1..] {
            replace(&mut after, &c.path[path.len()..], c.after.clone())?;
        }
        if before != after {
            changes.push(Change {
                path: path.clone(),
                before,
                after,
            });
        }
    }
    Ok(json!({
        "from":from.to_string(), "to":to.to_string(), "events":interval.len(),
        "changes":changes, "omitted":omitted,
    }))
}
