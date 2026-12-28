use super::*;
use crate::{validate_control_token, ControlError, ControlResult, ShardWorker};
use dtnext_ops::control::{TimelineQuery, TimelineResult};
use dtnext_state::WalletCurrency;
use serde_json::json;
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
        let current = if let TimelineQuery::At { partition, .. } = &query {
            validate_control_token(partition, "partition")?;
            if partition == EXT_PARTITION {
                return Ok(Err("时间轴不记录服务端扩展分区".into()));
            }
            self.player_mut(uid)
                .map_err(storage_error)?
                .player
                .get(&[partition])
        } else {
            None
        };
        let Some(store) = &self.store else {
            return Ok(Err("内存分片未启用持久化时间轴".into()));
        };
        let window = store.history_window(uid).map_err(storage_error)?;
        let rows = window.slots().map(|slot| store.history_row(uid, slot));
        let value = match query {
            TimelineQuery::List { item_id, operation } => {
                list(rows, item_id.as_deref(), operation.as_deref())
            }
            TimelineQuery::Event(seq) => event(rows, seq),
            TimelineQuery::Diff { from, to } => diff(rows, from, to),
            TimelineQuery::At { seq, partition } => at(rows, seq, &partition, current),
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

fn event(rows: impl Iterator<Item = Result<Vec<u8>>>, seq: u64) -> Result<Value> {
    let key = seq.to_string();
    for row in rows {
        let bytes = row?;
        if header(&bytes)?.seq == key {
            return dtnext_json::from_slice(&bytes).context("无法读取该条记录");
        }
    }
    Err(missing(seq))
}

fn header(bytes: &[u8]) -> Result<Summary> {
    #[derive(Deserialize)]
    struct Header {
        event: Summary,
    }
    Ok(serde_json::from_slice::<Header>(bytes)?.event)
}

fn list(
    rows: impl Iterator<Item = Result<Vec<u8>>>,
    item: Option<&str>,
    operation: Option<&str>,
) -> Result<Value> {
    let (mut oldest, mut latest) = (None, None);
    let mut incomplete = false;
    let mut items = Vec::new();
    for row in rows {
        let bytes = row?;
        let (event, matches) = if let Some(id) = item {
            let record: Record = dtnext_json::from_slice(&bytes)?;
            let matches = record.touches(id);
            (record.event, matches)
        } else {
            (header(&bytes)?, true)
        };
        latest.get_or_insert_with(|| event.seq.clone());
        oldest = Some(event.seq.clone());
        incomplete |= event.rewards_truncated
            || event
                .omitted
                .iter()
                .any(|key| matches!(key.as_str(), "inventory" | "consumable" | "status"));
        if matches && operation.map_or(true, |op| event.matches(op)) {
            items.push(event);
        }
    }
    Ok(
        json!({ "items":items, "capacity":CAPACITY, "oldest":oldest, "latest":latest, "incomplete":incomplete }),
    )
}

impl Summary {
    fn matches(&self, name: &str) -> bool {
        let normalize = |s: &str| s.replace('_', "").to_ascii_lowercase();
        let key = normalize(name);
        match key.as_str() {
            "battlestart" => return self.phase == Some(battle::Phase::Start),
            "battlefinish" => return self.phase == Some(battle::Phase::Finish),
            _ => {}
        }
        self.op.to_string() == name
            || normalize(&self.operation).contains(&key)
            || self
                .endpoint
                .as_ref()
                .is_some_and(|path| normalize(path).contains(&key))
    }
}

impl Record {
    fn touches(&self, id: &str) -> bool {
        self.battle
            .as_ref()
            .is_some_and(|b| b.rewards.iter().any(|r| r.id == id))
            || self.changes.iter().any(|change| {
                let partition = change.path[0].as_str();
                let id = match partition {
                    "inventory" | "consumable" => id,
                    "status" if id == dtnext_rules::battle::GOLD_ID => {
                        WalletCurrency::Gold.status_field()
                    }
                    "status" if id == dtnext_rules::battle::CAMPAIGN_DIAMOND_ID => {
                        WalletCurrency::DiamondShard.status_field()
                    }
                    "status" if WalletCurrency::from_status_field(id).is_some() => id,
                    _ => return false,
                };
                match change.path.get(1) {
                    Some(key) => key == id,
                    None => change
                        .before
                        .iter()
                        .chain(&change.after)
                        .any(|v| v.get(id).is_some()),
                }
            })
    }
}

fn at(
    rows: impl Iterator<Item = Result<Vec<u8>>>,
    seq: u64,
    key: &str,
    mut value: Option<Value>,
) -> Result<Value> {
    let target = seq.to_string();
    for row in rows {
        let bytes = row?;
        let event = header(&bytes)?;
        if event.seq == target {
            let mut result = json!({"at":target, "partition":key, "exists":value.is_some()});
            if let Some(value) = value {
                result["value"] = value;
            }
            return Ok(result);
        }
        if !event.partitions.iter().any(|name| name == key) {
            continue;
        }
        ensure!(
            !event.omitted.iter().any(|name| name == key),
            "序号 {} 的 {key} 分区变化过大，无法准确还原更早的内容",
            event.seq
        );
        let row: Record = dtnext_json::from_slice(&bytes)?;
        for change in row.changes.into_iter().filter(|c| c.path[0] == key) {
            replace(&mut value, &change.path[1..], change.before)?;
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
fn diff(rows: impl Iterator<Item = Result<Vec<u8>>>, from: u64, to: u64) -> Result<Value> {
    let (start, end) = (from.to_string(), to.to_string());
    let mut interval = Vec::<Record>::new();
    for row in rows {
        let bytes = row?;
        let seq = header(&bytes)?.seq;
        if interval.is_empty() && seq != end {
            continue;
        }
        if seq == start {
            return net_changes(&interval, from, to);
        }
        interval.push(dtnext_json::from_slice(&bytes)?);
    }
    Err(missing(if interval.is_empty() { to } else { from }))
}

fn net_changes(interval: &[Record], from: u64, to: u64) -> Result<Value> {
    let omitted: BTreeSet<_> = interval.iter().flat_map(|r| &r.event.omitted).collect();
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
