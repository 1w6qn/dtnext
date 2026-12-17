//! Inventory reads are independent of downloads and editors. Only matching, fresh
//! returns may replace the projection. A cancelled or failed read never unlocks writes.
use super::*;
use crate::reports::Output;
use crate::tasks::{Tasks, Update};
use std::cell::Cell;

#[derive(Default)]
pub(super) struct Refresh {
    cancel: Option<Rc<Cell<bool>>>,
    pub(super) error: Option<String>,
}

impl Refresh {
    pub(super) fn active(&self) -> bool { self.cancel.is_some() }
    pub(super) fn cancel(&self) {
        if let Some(token) = &self.cancel { token.set(true); }
    }
    pub(super) fn stale(&self) -> bool { self.active() || self.error.is_some() }
}

impl Drop for Refresh {
    fn drop(&mut self) { self.cancel(); }
}

impl Desktop {
    pub(super) fn start_overview_read(&mut self, command: TaskCommand, cx: &mut Context<Self>) {
        let mut reader = Tasks::default();
        let cancel = Rc::new(Cell::new(false));
        if !reader.try_start(command.with_read_timeout(Duration::from_secs(12)), Page::SaveLibrary) {
            self.saves.library.reader.error = Some("另一项存档读取正在结束，请重试。".into());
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
                if !ui.matches_save_source() {
                    ui.saves.library.invalidate();
                    ui.ensure_save_overview(cx);
                    cx.notify();
                    return;
                }
                let receipt = if cancel.get() {
                    Err(anyhow::anyhow!("已停止本次读取"))
                } else {
                    result.and_then(|(apply, data)| apply(ui, &data))
                };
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
