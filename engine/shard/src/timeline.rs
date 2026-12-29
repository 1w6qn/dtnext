//! 只读时间轴与实际变更同帧提交。序号属于分片，玩家的相邻两条记录不一定连续。
mod battle;
mod query;

use crate::commit::PlayerWrite;
use crate::execution::Source;
use crate::storage::partitions::{AuxRows, PendingState};
use crate::{persist, ShardStore};
use anyhow::{ensure, Context, Result};
use dtnext_ops::control::timeline::{
    Battle, Change, Phase, Record, Reward, Summary, TimelineSource,
};
use dtnext_state::{ChangedPartitions, ExecutionEvidence, EXT_PARTITION};
use dtnext_store::wal::AppendDurability;
use std::panic::Location;
use std::path::Path;

const CAPACITY: u8 = 96;
const CHANGE_BUDGET: usize = 80 * 1024;
const RESPONSE_BUDGET: usize = 230 * 1024;
const ITEM_PARTITIONS: [&str; 3] = ["inventory", "status", "consumable"];

fn location(site: &Location<'_>) -> String {
    let file = Path::new(site.file());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    let relative = file.strip_prefix(root).unwrap_or(file);
    let relative = if relative.is_absolute() {
        relative.file_name().unwrap_or_default()
    } else {
        relative.as_os_str()
    };
    let relative = relative.to_string_lossy().replace('\\', "/");
    format!("{relative}:{}", site.line())
}

#[derive(Default)]
pub(crate) struct Trace {
    rules: Vec<String>,
    rewards: Vec<Reward>,
    truncated: bool,
    battle: Option<Battle>,
}

impl Trace {
    fn rule(&mut self, name: &str) {
        if !self.rules.iter().any(|rule| rule == name) {
            self.rules.push(name.to_owned());
        }
    }

    fn add(&mut self, source: impl Into<String>, id: &str, count: i64, kind: &str) {
        if !ExecutionEvidence::can_append(self.rewards.len(), id, kind) {
            self.truncated = true;
            return;
        }
        self.rewards.push(Reward {
            source: source.into(),
            id: id.to_owned(),
            count,
            kind: kind.to_owned(),
        });
    }

    fn include_evidence(&mut self, evidence: &ExecutionEvidence) {
        self.truncated |= evidence.truncated;
        for &rule in &evidence.rules {
            self.rule(rule);
        }
        // 同一批发放可能同时有战斗分类和底层物品明细，分类已覆盖的数量只展示一次。
        let mut categorized = std::collections::BTreeMap::new();
        for reward in &self.rewards {
            let count = categorized.entry((&reward.id, &reward.kind)).or_insert(0i64);
            *count = count.saturating_add(reward.count.max(0));
        }
        let mut uncovered = Vec::new();
        for grant in &evidence.grants {
            let mut count = grant.count;
            if let Some(remaining) = categorized.get_mut(&(&grant.id, &grant.kind)) {
                let overlap = count.max(0).min(*remaining);
                count -= overlap;
                *remaining -= overlap;
            }
            if count != 0 {
                uncovered.push((grant, count));
            }
        }
        for (grant, count) in uncovered {
            self.add(location(grant.site), &grant.id, count, &grant.kind);
        }
    }
}

fn capture(record: &mut Record, partitions: &ChangedPartitions) {
    let mut parts: Vec<_> = partitions
        .iter()
        .filter(|p| p.key() != EXT_PARTITION)
        .collect();
    // 登录等大批量刷新也优先保留资产变化。一个分区只能全留或整段标记缺失。
    parts.sort_by_key(|p| {
        ITEM_PARTITIONS
            .iter()
            .position(|key| *key == p.key())
            .unwrap_or(ITEM_PARTITIONS.len())
    });
    let mut budget = CHANGE_BUDGET;
    let mut scratch = Vec::new();
    for part in parts {
        record.event.partitions.push(part.key().to_owned());
        if let Some(site) = part.last_write() {
            record.writers.insert(part.key().to_owned(), location(site));
        }
        let start = record.changes.len();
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
            if serde_json::to_writer(&mut scratch, &change).is_err() || scratch.len() > remaining {
                return false;
            }
            remaining -= scratch.len();
            record.changes.push(change);
            true
        });
        if complete {
            budget = remaining;
        } else {
            record.changes.truncate(start);
            record.event.omitted.push(part.key().to_owned());
        }
    }
    record.event.change_count = record.changes.len();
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
            Some(Source::Endpoint(path)) => (TimelineSource::Endpoint, Some(path.to_owned())),
            Some(Source::Command) => (TimelineSource::Command, None),
            Some(Source::Control) => (TimelineSource::Control, None),
            Some(Source::Period) => (TimelineSource::Period, None),
            None => (TimelineSource::System, None),
        };
        let mut trace = write.trace.take().map(|trace| *trace).unwrap_or_default();
        if let PendingState::Partitions { partitions } = state {
            if let Some(evidence) = partitions.evidence() {
                trace.include_evidence(evidence);
            }
        }
        let event = Summary {
            seq: self.next_seq().to_string(),
            ts: write.now,
            op: write.operation,
            operation: persist::operation_name(write.operation),
            endpoint,
            source: Some(source),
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
            stage_id: trace.battle.as_ref().and_then(|b| b.stage_id.clone()),
            phase: trace.battle.as_ref().map(|b| b.phase),
            rewards_truncated: trace.truncated,
        };
        let mut record = Record {
            event,
            changes: Vec::new(),
            writers: Default::default(),
            rules: trace.rules,
            rewards: trace.rewards,
            battle: trace.battle,
        };
        match state {
            PendingState::Partitions { partitions } => capture(&mut record, partitions),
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
