use super::*;
use dtnext_ops::official_observation::{MAX_RECORDS, SafeRecord, Source};
use std::collections::BTreeMap;

mod filters;
use filters::Filters;

const PAGE_SIZE: usize = 100;

#[derive(Default)]
pub(super) struct Records {
    rows: BTreeMap<u64, SafeRecord>,
    serial: u64,
    selected: Option<u64>,
    filters: Filters,
    offset: usize,
}

impl Records {
    pub(super) fn clear(&mut self) {
        self.rows.clear();
        self.selected = None;
        self.offset = 0;
    }

    pub(super) fn retain_imported(&mut self) {
        self.rows.retain(|_, r| r.source != Source::LiveOfficial);
    }

    pub(super) fn selected(&self) -> Option<&SafeRecord> {
        self.selected.and_then(|id| self.rows.get(&id))
    }

    pub(super) fn add(&mut self, r: SafeRecord) {
        if r.source == Source::LiveOfficial {
            if let Some((_, old)) = self
                .rows
                .iter_mut()
                .rev()
                .find(|(_, old)| old.source == r.source && old.seq == r.seq)
            {
                if old.updated_seq <= r.updated_seq {
                    *old = r;
                }
                return;
            }
        }
        self.serial += 1;
        self.rows.insert(self.serial, r);
        while self.rows.len() > MAX_RECORDS {
            self.rows.pop_first();
        }
    }

    fn visible(&self) -> Vec<(u64, &SafeRecord)> {
        let mut rows = self
            .rows
            .iter()
            .filter(|(_, record)| self.filters.matches(record))
            .map(|(id, record)| (*id, record))
            .collect::<Vec<_>>();
        rows.sort_by_key(|(id, r)| (r.at_ms, *id));
        if !self.filters.oldest_first {
            rows.reverse();
        }
        rows
    }

    pub(super) fn completed(&self) -> Vec<SafeRecord> {
        self.visible()
            .into_iter()
            .filter(|(_, row)| row.completed())
            .map(|(_, row)| row.clone())
            .collect()
    }

    pub(super) fn panel(&self, p: Palette, cx: &Context<Desktop>) -> Div {
        let filters = self.filters.buttons(p, cx);
        let rows = self.visible();
        let count = rows.len();
        let offset = self
            .offset
            .min(count.saturating_sub(1) / PAGE_SIZE * PAGE_SIZE);
        let mut list = panel(p)
            .p(px(12.))
            .gap(px(4.))
            .child(filters)
            .child(pagination(count, offset, p, cx));
        for (id, record) in rows.into_iter().skip(offset).take(PAGE_SIZE) {
            let row = div()
                .w_full()
                .p(px(7.))
                .rounded(px(5.))
                .when(self.selected == Some(id), |d| d.bg(p.selected))
                .child(msg(summary(record), p));
            list = list.child(click(("obs-row", id as usize), row, cx, move |a, _, _| {
                a.observation.records.selected = Some(id)
            }));
        }
        list
    }
}

fn pagination(count: usize, offset: usize, p: Palette, cx: &Context<Desktop>) -> Div {
    row()
        .gap(px(10.))
        .child(msg(
            tr_format!("匹配 {count} 条 · 第 {} 页", "Matches: {count} · Page {}", offset / PAGE_SIZE + 1),
            p,
        ))
        .child(click(
            "obs-prev",
            secondary("", tr("上一页"), p),
            cx,
            |a, _, _| {
                a.observation.records.offset =
                    a.observation.records.offset.saturating_sub(PAGE_SIZE)
            },
        ))
        .child(click(
            "obs-next",
            secondary("", tr("下一页"), p),
            cx,
            move |a, _, _| {
                if offset + PAGE_SIZE < count {
                    a.observation.records.offset = offset + PAGE_SIZE
                }
            },
        ))
}

fn summary(r: &SafeRecord) -> String {
    let time = chrono::DateTime::from_timestamp_millis(r.at_ms as i64)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M:%S%.3f")
                .to_string()
        })
        .unwrap_or_default();
    format!(
        "{time} · {} · {} · {} · {}{}",
        match r.source {
            Source::LiveOfficial => tr("官服"),
            Source::Imported => tr("导入"),
        },
        r.protocol.label(),
        tr(r.state.label()),
        r.subject(),
        r.status.map(|s| format!(" · {s}")).unwrap_or_default()
    )
}
