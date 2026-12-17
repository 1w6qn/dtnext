//! Inventory reads are independent of downloads and editors. Only matching, fresh
//! returns may replace the projection. A cancelled or failed read never unlocks writes.
use super::*;
use super::timing::{Outcome, ReadTrace};
use crate::reports::Output;
use crate::tasks::{Tasks, Update};
use std::{cell::Cell, time::Instant};

#[derive(Default)]
pub(super) struct Refresh {
    cancel: Option<Rc<Cell<bool>>>,
    pub(super) error: Option<String>,
    pub(super) trace: Option<ReadTrace>,
    pub(super) trace_open: bool,
}

impl Refresh {
    pub(super) fn active(&self) -> bool { self.cancel.is_some() }
    pub(super) fn cancel(&self) {
        if let Some(token) = &self.cancel { token.set(true); }
    }
    pub(super) fn stale(&self) -> bool { self.active() || self.error.is_some() }

    pub(super) fn begin_trace(&mut self, live: bool) -> Option<String> {
        self.trace = live.then(ReadTrace::new);
        self.trace.as_ref().map(|t| t.id.clone())
    }

    pub(super) fn fail_trace(&mut self) {
        if let Some(trace) = &mut self.trace { trace.finish(Outcome::Failed, None); }
    }
}

impl Drop for Refresh {
    fn drop(&mut self) { self.cancel(); }
}

impl Desktop {
    pub(crate) fn record_save_art_trace(&mut self, id: &str, sample: crate::assets::exact::DecodeTiming) {
        if self.matches_save_source()
            && let Some(trace) = self.saves.library.reader.trace.as_mut()
            && trace.id == id && trace.outcome != Outcome::Cancelled
        {
            trace.artwork = sample;
            if let crate::assets::exact::DecodeTiming::Measured(decode_us) = sample {
                dtnext_log::debug!(trace_id = %trace.id, decode_us, "desktop save artwork decoding");
            }
        }
    }

    pub(super) fn start_overview_read(&mut self, command: TaskCommand, cx: &mut Context<Self>) {
        let mut reader = Tasks::default();
        let cancel = Rc::new(Cell::new(false));
        if !reader.try_start(command.with_read_timeout(Duration::from_secs(12)), Page::SaveLibrary) {
            self.saves.library.reader.error = Some("另一项存档读取正在结束，请重试。".into());
            self.saves.library.reader.fail_trace();
            cx.notify();
            return;
        }
        self.saves.library.reader.cancel = Some(cancel.clone());
        cx.notify();
        let exec = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = loop {
                exec.timer(Duration::from_millis(90)).await;
                if cancel.get() { reader.cancel(); }
                match reader.poll() {
                    Update::Pending => continue,
                    Update::Changed if reader.busy() => continue,
                    Update::Changed => break Err(anyhow::anyhow!("{}", reader.status)),
                    Update::Complete { output: Output::Json(Report::OnSuccess(apply)), report, status }
                        if status.success() =>
                    {
                        break report.unwrap_or_else(|| Err(anyhow::anyhow!("无存档回执")))
                            .map(|json| (apply, json));
                    }
                    Update::Complete { .. } => {
                        break Err(anyhow::anyhow!("读取失败，请核对本机服务与存档版本"));
                    }
                }
            };
            let _ = this.update(cx, |ui, cx| {
                let state = &mut ui.saves.library.reader;
                if !state.cancel.as_ref().is_some_and(|token| Rc::ptr_eq(token, &cancel)) {
                    return;
                }
                state.cancel = None;
                let (mut trace, trace_open) = (state.trace.take(), state.trace_open);
                if !ui.matches_save_source() {
                    ui.saves.library.invalidate();
                    ui.ensure_save_overview(cx);
                    cx.notify();
                    return;
                }
                let mut apply_started = None;
                let receipt = if cancel.get() {
                    Err(anyhow::anyhow!("已停止本次读取"))
                } else {
                    result.and_then(|(apply, data)| {
                        if let Some(trace) = &mut trace {
                            trace.receive(&data);
                            apply_started = Some(Instant::now());
                        }
                        apply(ui, &data)
                    })
                };
                if let Some(trace) = &mut trace {
                    trace.finish(if cancel.get() { Outcome::Cancelled } else if receipt.is_ok() {
                        Outcome::Applied
                    } else {
                        Outcome::Failed
                    }, apply_started);
                }
                // Accepting a report invalidates the old projection and its reader;
                // restore only the trace collected with this very same request.
                ui.saves.library.reader.trace = trace;
                ui.saves.library.reader.trace_open = trace_open;
                ui.saves.library.reader.error = receipt.err()
                    .map(|e| dtnext_log::sanitize(&format!("{e:#}")).chars().take(150).collect());
                cx.notify();
            });
        }).detach();
    }
}

impl Library {
    pub(super) fn refresh_label(&self) -> Option<String> {
        let view = self.overview.as_ref()?;
        if !view.found || view.source == "template" { return None; }
        let age = chrono::Local::now().signed_duration_since(view.read_at?).num_seconds().max(0);
        let ago = match age {
            0..=59 => "刚刚".to_owned(),
            60..=3599 => format!("{} 分钟前", age / 60),
            3600..=86399 => format!("{} 小时前", age / 3600),
            _ => format!("{} 天前", age / 86400),
        };
        let suffix = if self.reader.active() { " · 正在刷新，旧快照只读" }
            else if self.reader.error.is_some() { " · 上次成功快照，只读" }
            else { "" };
        Some(format!("{ago}读取{suffix}"))
    }
}
