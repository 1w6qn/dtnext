use super::PluginHost;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const TEXT_LIMIT: usize = 4000;

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub seq: u64,
    pub at_ms: u64,
    pub plugin: String,
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    pub limit: Option<usize>,
    pub since: Option<u64>,
    pub plugin: Option<String>,
    pub kind: Option<String>,
}

impl EventFilter {
    fn matches(&self, event: &Event) -> bool {
        self.plugin
            .as_deref()
            .map_or(true, |name| event.plugin.eq_ignore_ascii_case(name))
            && self
                .kind
                .as_deref()
                .map_or(true, |kind| event.kind.eq_ignore_ascii_case(kind))
    }
}

pub(super) struct EventLog {
    capacity: usize,
    ring: Mutex<Ring>,
}

#[derive(Default)]
struct Ring {
    events: VecDeque<Event>,
    emitted: u64,
    dropped: u64,
}

pub(super) struct Page {
    pub events: Vec<Event>,
    pub cursor: u64,
    dropped: u64,
    emitted: u64,
}

impl EventLog {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            ring: Mutex::default(),
        }
    }

    fn append(&self, plugin: String, kind: String, text: String) {
        let mut ring = self.ring.lock().unwrap_or_else(|p| p.into_inner());
        ring.emitted += 1;
        let seq = ring.emitted;
        let at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0);
        let evicted = if ring.events.len() == self.capacity {
            ring.dropped += 1;
            ring.events.pop_front()
        } else {
            None
        };
        ring.events.push_back(Event {
            seq,
            at_ms,
            plugin,
            kind,
            text,
        });
        drop(ring);
        drop(evicted);
    }

    pub(super) fn page(
        &self,
        since: Option<u64>,
        limit: usize,
        matches: impl Fn(&Event) -> bool,
    ) -> Page {
        let ring = self.ring.lock().unwrap_or_else(|p| p.into_inner());
        let mut cursor = ring.emitted;
        let events = match since {
            Some(since) => {
                let start = ring.events.partition_point(|e| e.seq <= since);
                let events: Vec<_> = ring
                    .events
                    .range(start..)
                    .filter(|e| matches(e))
                    .take(limit)
                    .cloned()
                    .collect();
                // 满页时后面可能还有匹配项，不能把游标推进到环尾。
                if events.len() == limit {
                    cursor = events.last().map_or(since, |event| event.seq);
                }
                events
            }
            None => {
                let mut tail: Vec<_> = ring
                    .events
                    .iter()
                    .rev()
                    .filter(|e| matches(e))
                    .take(limit)
                    .cloned()
                    .collect();
                tail.reverse();
                tail
            }
        };
        Page {
            events,
            cursor,
            dropped: ring.dropped,
            emitted: ring.emitted,
        }
    }
}

fn event_text(text: &str) -> String {
    if text.len() <= TEXT_LIMIT {
        return text.to_owned();
    }
    let mut end = TEXT_LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

impl PluginHost {
    pub fn event_capacity(&self) -> usize {
        self.events.capacity
    }

    pub fn emit(&self, plugin: &str, kind: &str, text: impl AsRef<str>) {
        self.events.append(
            plugin.to_owned(),
            kind.to_owned(),
            event_text(text.as_ref()),
        );
    }

    pub fn events(&self, filter: EventFilter) -> (Vec<Event>, u64, u64, u64) {
        let limit = filter.limit.unwrap_or(100).min(1000);
        let page = self
            .events
            .page(filter.since, limit, |event| filter.matches(event));
        (page.events, page.cursor, page.dropped, page.emitted)
    }
}
