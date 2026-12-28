//! 只读时间轴与实际变更同帧提交。序号属于分片，玩家的相邻两条记录不一定连续。
mod battle;
mod query;

use crate::commit::PlayerWrite;
use crate::execution::Source;
use crate::partition_wal::{AuxRows, PendingState};
use crate::{persist, ShardStore};
use anyhow::{ensure, Context, Result};
use dtnext_state::{ChangedPartitions, ExecutionEvidence, EXT_PARTITION};
use dtnext_store::wal::AppendDurability;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::panic::Location;

pub(super) use battle::Battle;

const CAPACITY: u8 = 96;
const CHANGE_BUDGET: usize = 80 * 1024;
const RESPONSE_BUDGET: usize = 230 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    seq: String,
    ts: i64,
    operation: String,
    op: u16,
    endpoint: Option<String>,
    #[serde(default)]
    source: String,
    command: Option<String>,
    origin: Option<String>,
    #[serde(default)]
    auxiliary: usize,
    durability: String,
    partitions: Vec<String>,
    omitted: Vec<String>,
    change_count: usize,
    snapshot: bool,
    stage_id: Option<String>,
    phase: Option<battle::Phase>,
    rewards_truncated: bool,
}

#[derive(Serialize, Deserialize)]
struct Change {
    path: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    before: Option<Value>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    after: Option<Value>,
}

// 字段不存在代表增删，显式 null 仍是可还原的值。
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

fn location(site: &Location<'_>) -> String {
    let file = site.file().replace('\\', "/");
    let relative = file.rsplit_once("crates/").map_or_else(
        || file.rsplit('/').next().unwrap_or(&file),
        |(_, relative)| relative,
    );
    format!("{relative}:{}", site.line())
}

#[derive(Serialize, Deserialize)]
struct Reward {
    source: String,
    id: String,
    count: i64,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Serialize, Deserialize)]
struct Record {
    event: Summary,
    changes: Vec<Change>,
    #[serde(default)]
    writers: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    rules: Vec<String>,
    #[serde(default)]
    rewards: Vec<Reward>,
    battle: Option<Box<Battle>>,
}

impl Record {
    fn include_evidence(&mut self, evidence: &ExecutionEvidence) {
        self.event.rewards_truncated |= evidence.truncated;
        for &rule in &evidence.rules {
            if !self.rules.iter().any(|name| name == rule) {
                self.rules.push(rule.to_owned());
            }
        }
        // 同一批发放可能同时有战斗分类和底层物品明细，分类已覆盖的数量只展示一次。
        let mut categorized = std::collections::BTreeMap::new();
        for reward in &self.rewards {
            let entry = categorized
                .entry((reward.id.clone(), reward.kind.clone()))
                .or_insert(0i64);
            *entry = entry.saturating_add(reward.count.max(0));
        }
        for grant in &evidence.grants {
            let key = (grant.id.clone(), grant.kind.clone());
            let mut count = grant.count;
            if let Some(remaining) = categorized.get_mut(&key) {
                let overlap = count.max(0).min(*remaining);
                count -= overlap;
                *remaining -= overlap;
            }
            if count == 0 {
                continue;
            }
            if self.rewards.len() == ExecutionEvidence::MAX_GRANTS {
                self.event.rewards_truncated = true;
                break;
            }
            self.rewards.push(Reward {
                source: location(grant.site),
                id: key.0,
                kind: key.1,
                count,
            });
        }
    }

    fn capture(&mut self, partitions: &ChangedPartitions) {
        if let Some(evidence) = partitions.evidence() {
            self.include_evidence(evidence);
        }
        let mut parts: Vec<_> = partitions
            .iter()
            .filter(|p| p.key() != EXT_PARTITION)
            .collect();
        // 登录等大批量刷新也优先保留资产变化。一个分区只能全留或整段标记缺失。
        parts.sort_by_key(|p| match p.key() {
            "inventory" => 0,
            "status" => 1,
            "consumable" => 2,
            _ => 3,
        });
        let mut budget = CHANGE_BUDGET;
        let mut scratch = Vec::new();
        for part in parts {
            self.event.partitions.push(part.key().to_owned());
            if let Some(site) = part.last_write() {
                self.writers.insert(part.key().to_owned(), location(site));
            }
            let start = self.changes.len();
            let mut remaining = budget;
            let complete = part.visit_changes(|path, before, after| {
                if before == after {
                    return true;
                }
                let change = Change {
                    path: path.iter().map(|s| (*s).to_owned()).collect(),
                    before,
                    after,
                };
                scratch.clear();
                if serde_json::to_writer(&mut scratch, &change).is_err()
                    || scratch.len() > remaining
                {
                    return false;
                }
                remaining -= scratch.len();
                self.changes.push(change);
                true
            });
            if complete {
                budget = remaining;
            } else {
                self.changes.truncate(start);
                self.event.omitted.push(part.key().to_owned());
            }
        }
        self.event.change_count = self.changes.len();
    }
}

#[derive(Default)]
struct Window {
    next: u8,
    len: u8,
}

impl Window {
    fn slots(&self) -> impl Iterator<Item = u8> + '_ {
        (1..=self.len).map(|offset| (self.next + CAPACITY - offset) % CAPACITY)
    }
}

fn slot_key(uid: &str, slot: u8) -> String {
    format!("timeline:{slot}:{uid}")
}

impl ShardStore {
    fn history_window(&self, uid: &str) -> Result<Window> {
        let Some(bytes) = self.aux_get(&format!("timeline:head:{uid}"))? else {
            return Ok(Window::default());
        };
        let [next, len] = bytes.as_slice() else {
            anyhow::bail!("时间轴游标损坏")
        };
        ensure!(*next < CAPACITY && *len <= CAPACITY, "时间轴游标越界");
        Ok(Window {
            next: *next,
            len: *len,
        })
    }

    pub(super) fn prepare_history(
        &self,
        uid: &str,
        write: &mut PlayerWrite,
        state: &PendingState,
        rows: &mut AuxRows,
    ) -> Result<()> {
        if matches!(state, PendingState::Auxiliary) && !self.has_player(uid)? {
            return Ok(());
        }
        let mut window = self.history_window(uid)?;
        let (source, endpoint) = match self.request.map(|request| request.source) {
            Some(Source::Endpoint(path)) => ("endpoint", Some(path.to_owned())),
            Some(Source::Command) => ("command", None),
            Some(Source::Control) => ("control", None),
            Some(Source::Period) => ("period", None),
            None => ("system", None),
        };
        let event = Summary {
            seq: self.next_seq().to_string(),
            ts: write.now,
            op: write.operation,
            operation: persist::operation_name(write.operation),
            endpoint,
            source: source.to_owned(),
            command: self.request.map(|request| request.command.to_owned()),
            origin: Some(location(write.origin)),
            auxiliary: rows.len(),
            durability: match write.durability {
                AppendDurability::Flush => "Flush",
                AppendDurability::Sync => "Sync",
            }
            .to_owned(),
            partitions: Vec::new(),
            omitted: Vec::new(),
            change_count: 0,
            snapshot: matches!(state, PendingState::Snapshot { .. }),
            stage_id: write.battle.as_ref().and_then(|b| b.stage_id.clone()),
            phase: write.battle.as_ref().map(|b| b.phase),
            rewards_truncated: write.battle.as_ref().is_some_and(|b| b.truncated),
        };
        let mut battle = write.battle.take();
        let (rules, rewards) = battle
            .as_mut()
            .map(|trace| {
                (
                    std::mem::take(&mut trace.rules),
                    std::mem::take(&mut trace.rewards),
                )
            })
            .unwrap_or_default();
        let mut record = Record {
            event,
            changes: Vec::new(),
            writers: Default::default(),
            rules,
            rewards,
            battle,
        };
        match state {
            PendingState::Partitions { partitions } => record.capture(partitions),
            PendingState::Snapshot { snapshot } => {
                // 导入和备份恢复会整体替换存档，旧账号的差异不能用于新基线。
                for slot in window.slots() {
                    rows.insert(slot_key(uid, slot), None);
                }
                window = Window::default();
                record.event.partitions = snapshot
                    .keys()
                    .filter(|key| *key != EXT_PARTITION)
                    .map(str::to_owned)
                    .collect();
            }
            PendingState::Auxiliary => {}
        }
        let mut body = serde_json::to_vec(&record)?;
        while body.len() > RESPONSE_BUDGET && !record.rewards.is_empty() {
            record.event.rewards_truncated = true;
            record.rewards.truncate(record.rewards.len() / 2);
            body.clear();
            serde_json::to_writer(&mut body, &record)?;
        }
        rows.insert(slot_key(uid, window.next), Some(body));
        rows.insert(
            format!("timeline:head:{uid}"),
            Some(vec![
                (window.next + 1) % CAPACITY,
                (window.len + 1).min(CAPACITY),
            ]),
        );
        Ok(())
    }

    fn history_row(&self, uid: &str, slot: u8) -> Result<Vec<u8>> {
        self.aux_get(&slot_key(uid, slot))?
            .context("缺少时间轴记录")
    }
}
