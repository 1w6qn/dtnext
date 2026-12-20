//! A local save refresh has a single opaque ID, but independent non-additive clocks.
use super::*;
use crate::assets::exact::DecodeTiming;
use std::{
    cell::Cell,
    collections::{BTreeMap, hash_map::RandomState},
    hash::BuildHasher,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

const PARTITIONS: [(&str, &str); 9] = [
    ("status", "状态"), ("troop", "干员"), ("inventory", "仓库"), ("shop", "商店"),
    ("buildingOverview", "基建"), ("rlv2Overview", "集成战略"), ("replayIndex", "录像"),
    ("gachaHistory", "寻访记录"), ("journeyOverview", "出战与收支"),
];

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(tag = "state", content = "micros", rename_all = "camelCase")]
enum Phase {
    Measured(u64),
    NotRun,
    #[default]
    Unmeasured,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Partition {
    id: String,
    queue_us: Option<u64>,
    shard_us: Option<u64>,
    response_json_us: Option<u64>,
    #[serde(default)]
    database: Phase,
    #[serde(default)]
    rules: Phase,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    id: String,
    version: u8,
    http_wall_us: Option<u64>,
    desktop_json_us: Option<u64>,
    projection_us: Option<u64>,
    partitions: BTreeMap<String, Partition>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Outcome {
    #[default]
    Reading,
    Applied,
    Failed,
    Cancelled,
}

pub(super) struct ReadTrace {
    pub(super) id: String,
    pub(super) artwork: DecodeTiming,
    pub(super) outcome: Outcome,
    started: Instant,
    handoff_us: Option<u64>,
    apply_us: Option<u64>,
    render_us: Cell<Option<u64>>,
    receipt: Option<Receipt>,
}

fn micros(start: Instant) -> u64 {
    start.elapsed().as_micros().try_into().unwrap_or(u64::MAX)
}

impl ReadTrace {
    pub(super) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        // Hash a local serial with an independently seeded key; the displayed ID reveals
        // neither a save/profile identifier nor clock, installation or machine data.
        let id = format!("{:016x}", RandomState::new().hash_one(serial));
        Self {
            id, artwork: DecodeTiming::Unknown, outcome: Outcome::Reading,
            started: Instant::now(), handoff_us: None, apply_us: None,
            render_us: Cell::new(None), receipt: None,
        }
    }

    pub(super) fn receive(&mut self, data: &Value) {
        self.receipt = Receipt::deserialize(&data["readTrace"]).ok()
            .filter(|row| row.id == self.id && row.version == 1)
            .map(|mut row| {
                row.partitions.retain(|key, part| part.id == self.id
                    && PARTITIONS.iter().any(|(known, _)| key.as_str() == *known));
                row
            });
    }

    pub(super) fn finish(&mut self, outcome: Outcome, apply_started: Option<Instant>) {
        self.handoff_us = Some(micros(self.started));
        self.apply_us = apply_started.map(micros);
        self.outcome = outcome;
        dtnext_log::debug!(
            trace_id = %self.id, handoff_us = ?self.handoff_us, apply_us = ?self.apply_us, ?outcome,
            "desktop save read handoff"
        );
    }

    pub(super) fn start_render(&self) -> Option<Instant> {
        (self.outcome == Outcome::Applied && self.render_us.get().is_none()).then(Instant::now)
    }

    pub(super) fn finish_render(&self, started: Option<Instant>) {
        if let Some(start) = started {
            let build_us = micros(start);
            self.render_us.set(Some(build_us));
            dtnext_log::debug!(trace_id = %self.id, build_us, "desktop save view built");
        }
    }

    fn details(&self) -> Vec<String> {
        let status = match self.outcome {
            Outcome::Reading => "读取中",
            Outcome::Applied => "已交给界面",
            Outcome::Failed => "本次读取未应用",
            Outcome::Cancelled => "已停止",
        };
        let artwork = match self.artwork {
            DecodeTiming::Unknown => "未测".into(),
            DecodeTiming::NotRun => "本次未解码".into(),
            DecodeTiming::Pending => "解码中".into(),
            DecodeTiming::Measured(us) => elapsed(Some(us)),
        };
        let receipt = self.receipt.as_ref();
        vec![
            format!("编号 {} · {status} · 读取总耗时 {}", self.id, elapsed(self.handoff_us)),
            format!("接口批次 {} · 桌面 JSON 解码 {} · 本地整理 {}",
                elapsed(receipt.and_then(|r| r.http_wall_us)),
                elapsed(receipt.and_then(|r| r.desktop_json_us)),
                elapsed(receipt.and_then(|r| r.projection_us))),
            format!("分片排队 {} · 目标档查库 {} · 投影规则 {}",
                peak(receipt, |r| sample(r.queue_us)),
                peak(receipt, |r| r.database),
                peak(receipt, |r| r.rules)),
            format!("分片处理 {} · 服务 JSON 解码 {}",
                peak(receipt, |r| sample(r.shard_us)),
                peak(receipt, |r| sample(r.response_json_us))),
            format!("发行图片解码 {artwork} · 存档应用 {} · 界面构建 {}",
                elapsed(self.apply_us), elapsed(self.render_us.get())),
            format!("{} / {} 个分区有回执。各列取各自最长分区；并行与包含项不相加。卫戍接口仅计入接口批次；界面构建不含 GPU。",
                receipt.map_or(0, |r| r.partitions.len()), PARTITIONS.len()),
        ]
    }
}

fn sample(micros: Option<u64>) -> Phase { micros.map_or(Phase::Unmeasured, Phase::Measured) }

fn elapsed(us: Option<u64>) -> String {
    match us {
        None => "未测".into(),
        Some(0) => "<1 µs".into(),
        Some(us @ 1..=999) => format!("{us} µs"),
        Some(us) => format!("{:.1} ms", us as f64 / 1000.),
    }
}

fn peak(receipt: Option<&Receipt>, phase: impl Fn(&Partition) -> Phase) -> String {
    let mut maximum = None;
    let mut unknown = 0;
    for (key, label) in PARTITIONS {
        match receipt.and_then(|r| r.partitions.get(key)).map_or(Phase::Unmeasured, &phase) {
            Phase::Measured(us) => {
                if maximum.is_none_or(|(peak, _)| us > peak) { maximum = Some((us, label)); }
            }
            Phase::NotRun => {}
            Phase::Unmeasured => unknown += 1,
        }
    }
    match maximum {
        Some((us, label)) if unknown > 0 => format!("{}（{label}，{unknown} 项未测）", elapsed(Some(us))),
        Some((us, label)) => format!("{}（{label}）", elapsed(Some(us))),
        None if unknown == 0 => "未执行".into(),
        None if unknown < PARTITIONS.len() => "已回报均未执行，部分未测".into(),
        None => "未测".into(),
    }
}

impl Desktop {
    pub(super) fn render_overview_timing(&self, cx: &Context<Self>) -> Option<Div> {
        let reader = &self.saves.library.reader;
        let trace = reader.trace.as_ref().filter(|_| self.matches_save_source())?;
        let p = self.appearance.palette();
        Some(div().min_w_0().flex().flex_col().gap_1().items_start()
            .child(button("save-refresh-timing", if reader.trace_open { "收起读取诊断" } else { "读取诊断" }, false, true)
                .ghost().on_click(cx.listener(|ui, _, _, cx| {
                    let reader = &mut ui.saves.library.reader;
                    reader.trace_open = !reader.trace_open;
                    cx.notify();
                })))
            .when(reader.trace_open, |row| row.child(div().w_full().min_w_0().rounded(px(20.)).bg(p.panel)
                .px_3().py_2().text_xs().text_color(p.muted).flex().flex_col().gap_1()
                .children(trace.details().into_iter().map(|line| div().min_w_0().child(line))))))
    }
}
