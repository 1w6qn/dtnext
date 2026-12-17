//! A bounded, per-window receipt book. Never keep raw command lines, account
//! data, stderr or save contents here. Export is an independent allow-list.
use crate::{
    Desktop, Page, backend,
    window::{button, card},
};
use anyhow::{Result, ensure};
use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder};
use gpui_component::{Sizable, button::Button};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

const LIMIT: usize = 48;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Receipt,
    Report,
    Uncertain,
    Stopped,
    Refused,
    Failed,
    Context,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            Self::Receipt => "已核对回执",
            Self::Report => "已生成报告",
            Self::Uncertain => "结果待核对",
            Self::Stopped => "已取消",
            Self::Refused => "未开始",
            Self::Failed => "未完成",
            Self::Context => "页面反馈",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Issue {
    None,
    Timeout,
    Package,
    Occupied,
    Target,
    Disk,
    Missing,
    Receipt,
    Other,
}
impl Issue {
    // Only classify. Never copy the text we inspect into the shareable record.
    fn classify(input: &str) -> Self {
        let contains = |set: &[&str]| set.iter().any(|key| input.contains(key));
        if contains(&["超时", "timed out", "timeout"]) {
            Self::Timeout
        } else if contains(&["不匹配", "指纹", "摘要", "版本", "内容包", "资源包"]) {
            Self::Package
        } else if contains(&[
            "占用",
            "正在使用",
            "托管中",
            "仍在运行",
            "未停服",
            "并发",
            "锁定",
        ]) {
            Self::Occupied
        } else if contains(&[
            "切换",
            "变更",
            "失效",
            "已变化",
            "档位",
            "仅在匹配",
            "只读",
            "409",
        ]) {
            Self::Target
        } else if contains(&[
            "空间",
            "盘满",
            "磁盘",
            "permission",
            "Permission",
            "无权",
            "拒绝访问",
            "无法写入",
        ]) {
            Self::Disk
        } else if contains(&["缺少", "不存在", "未找到", "请先", "没有选择", "未安装"])
        {
            Self::Missing
        } else if contains(&["回执", "无法读取结果", "未确认", "无法解析", "不是有效"])
        {
            Self::Receipt
        } else {
            Self::Other
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Timeout => "等待超时。先刷新查看是否已生效，不要直接重发。",
            Self::Package => "版本或数据校验不匹配。请在原入口核对资源。",
            Self::Occupied => "服务或文件被占用。等当前操作结束再核对。",
            Self::Target => "目标已变化或不可写。请重新选择并预览。",
            Self::Disk => "本机文件访问未完成。请检查空间和目录权限。",
            Self::Missing => "前置条件未满足。返回操作页查看缺少的输入。",
            Self::Receipt => "回执缺失或无法识别。请核对当前状态后再操作。",
            Self::Other => "没有收到可核验的结果。请查看本次本地报告。",
        }
    }
}

struct Entry {
    seq: u64,
    at: i64,
    page: Page,
    title: &'static str,
    state: State,
    issue: Issue,
    slot: Option<String>,
    location: Option<PathBuf>,
    output: bool,
}
impl Entry {
    fn new(page: Page, title: &'static str) -> Self {
        Self {
            seq: 0,
            at: 0,
            page,
            title,
            state: State::Context,
            issue: Issue::None,
            slot: None,
            location: None,
            output: false,
        }
    }
    fn journey(&self) -> &'static str {
        match (self.page, self.title) {
            (Page::Backups, _) => "恢复原档",
            (Page::Replay, _) => "找回放",
            (Page::Planner, _) | (_, "更新设施" | "换班规划") => "换一班",
            (Page::Solve, _) | (_, "保存编队" | "核对编队") => "编队与演习",
            (Page::Versions, _) => "升级与回退",
            (Page::Client, _) => "客户端与插件",
            (Page::Official, _) => "导入副本",
            (Page::Launch | Page::Releases | Page::Server, _) => "第一次开玩",
            (_, "更新卫戍记录") => "卫戍记录",
            _ => self.page.title(),
        }
    }

    fn anonymous(&self) -> Value {
        // title is always a compile-time operation label, not a user-provided
        // file name, player name, server address or the command's response.
        json!({"route":self.journey(), "page":self.page.title(), "action":self.title, "result":self.state.label()})
    }
}

// Use the same two forms as Get-ReleaseLabel. Never copy arbitrary manifest
// values into feedback (e.g. a local branch name, path or a free-form tag).
pub(crate) fn feedback_build(info: &Value) -> Option<String> {
    let commit = info["commit"].as_str()?;
    if info["dirty"] != false || commit.len() != 40
        || !commit.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return None;
    }
    let short = &commit[..12];
    let version = info["release"].as_str()?;
    if version == format!("git-{short}") {
        return Some(version.to_owned());
    }
    let mut parts = version.strip_prefix('v')?.split('.');
    for _ in 0..3 {
        let n = parts.next()?;
        if !(1..=9).contains(&n.len()) || n.len() > 1 && n.starts_with('0')
            || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    parts.next().is_none().then(|| format!("{version} · {short}"))
}

#[derive(Default)]
pub(crate) struct Ledger {
    pub(crate) build: String,
    pub(crate) open: bool,
    next: u64,
    entries: VecDeque<Entry>,
    selected: Option<u64>,
    preview: Option<Preview>,
    active: Option<Entry>,
    exported: Option<PathBuf>,
    notice: Option<&'static str>,
}
struct Preview {
    seq: u64,
    build: String,
    fields: u8,
    rows: Vec<Value>,
    result: Value,
    group: String,
}

impl Ledger {
    fn push(&mut self, mut row: Entry) {
        self.next = self.next.wrapping_add(1);
        row.seq = self.next;
        row.at = chrono::Utc::now().timestamp();
        if self.entries.len() == LIMIT {
            self.entries.pop_back();
        }
        self.entries.push_front(row);
    }
    fn selected(&self) -> Option<&Entry> {
        self.selected
            .and_then(|seq| self.entries.iter().find(|e| e.seq == seq))
            .or_else(|| self.entries.front())
    }
    pub(crate) fn close(&mut self) {
        self.open = false;
        self.preview = None;
        self.notice = None;
    }
    pub(crate) fn confirm(
        &mut self,
        page: Page,
        title: &'static str,
        destination: Option<PathBuf>,
    ) {
        if let Some(row) = self.active.as_mut().filter(|row| row.page == page) {
            row.title = title;
            row.state = State::Receipt;
            if destination.is_some() {
                row.location = destination;
                row.output = true;
            }
        }
    }
    pub(crate) fn record_export(&mut self, title: &'static str, result: &Result<PathBuf>) {
        let mut row = Entry::new(Page::Replay, title);
        match result {
            Ok(path) => {
                row.state = State::Receipt;
                row.location = Some(path.to_owned());
                row.output = true;
            }
            Err(e) => {
                row.state = State::Failed;
                row.issue = Issue::classify(&format!("{e:#}"));
            }
        }
        self.push(row);
    }
    pub(crate) fn reject(&mut self, page: Page, message: &str) {
        let mut row = Entry::new(page, page.title());
        row.state = State::Refused;
        row.issue = Issue::classify(message);
        self.push(row);
    }
    fn prepare(&mut self) {
        let Some(target) = self.selected() else {
            return;
        };
        let rows: Vec<_> = self
            .entries
            .iter()
            .filter(|row| row.seq < target.seq && (0..=120).contains(&(target.at - row.at)))
            .take(3)
            .map(Entry::anonymous)
            .collect();
        let fields = 0b0111 | if rows.is_empty() { 0 } else { 0b1000 };
        let mut result = target.anonymous();
        if target.issue != Issue::None {
            result["reason"] = json!(target.issue.text());
        }
        self.preview = Some(Preview {
            seq: target.seq,
            build: self.build.clone(),
            fields,
            rows,
            result,
            group: format!(
                "{} / {} / {}",
                target.journey(),
                target.title,
                if target.issue == Issue::None {
                    target.state.label()
                } else {
                    target.issue.text()
                }
            ),
        });
        self.exported = None;
        self.notice = None;
    }
}
impl Preview {
    fn bytes(&self) -> Result<String> {
        let mut body = json!({"schema":"dtnext.issue/1"});
        if self.fields & 1 != 0 {
            body["version"] = json!(self.build);
        }
        if self.fields & 2 != 0 {
            body["platform"] = json!([std::env::consts::OS, std::env::consts::ARCH]);
        }
        if self.fields & 4 != 0 {
            body["subject"] = self.result.clone();
            body["group"] = json!(self.group);
        }
        if self.fields & 8 != 0 {
            body["precedingActions"] = json!(self.rows);
        }
        Ok(serde_json::to_string_pretty(&body)?)
    }
    fn write(&self, repo: &Path) -> Result<PathBuf> {
        ensure!(self.fields != 0, "至少保留一项");
        let dir = backend::subdirs(repo, &["run", "native-gpui", "feedback"])?;
        ensure!(dir == repo.join("run/native-gpui/feedback"), "反馈目录不符");
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let target = dir.join(format!("issue-{stamp}.json"));
        let data = self.bytes()?;
        let mut file = File::create_new(&target)?;
        file.write_all(data.as_bytes())?;
        file.sync_all()?;
        drop(file);
        ensure!(
            target.canonicalize()? == target
                && backend::read_limit(&target, 32 * 1024)? == data.as_bytes(),
            "反馈文件与预览不一致"
        );
        Ok(target)
    }
}
fn location_is_safe(repo: &Path, path: &Path) -> bool {
    path.starts_with(repo.join("run/native-gpui"))
        && path.canonicalize().is_ok_and(|real| real == path)
}
fn caption(directory: &Path, page: Page, write: bool) -> &'static str {
    let stem = directory
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.rsplitn(3, '-').nth(2));
    match stem {
        Some("desktop-recovery") => "备份与恢复副本",
        Some("backups") if write => "备份或导入确认",
        Some("backups") => "备份与导入预览",
        Some("squad-edit") if write => "保存编队",
        Some("squad-edit") => "核对编队",
        Some("base-room") => "更新设施",
        Some("save-stronghold") => "更新卫戍记录",
        Some("base-plan") => "换班规划",
        Some("battle-plan") => "作战方案",
        Some("official-login" | "official-sync") => "读取官服快照",
        Some("official-pools") => "导出卡池",
        Some("official-replay") => "导出录像",
        Some("client-plugins") => "插件设置",
        Some("prepare-resources") => "导入资源",
        Some("asset-audit") => "核对资源",
        Some("desktop-upgrade") => "桌面升级",
        Some("tool-versions") => "构建检查",
        _ => page.title(),
    }
}

impl Desktop {
    pub(crate) fn begin_receipt(&mut self) {
        let (Some(page), Some(path)) = (self.tasks.origin, self.tasks.directory.as_ref()) else {
            return;
        };
        let write = !self.tasks.can_cancel();
        let mut row = Entry::new(page, caption(path, page, write));
        row.location = Some(path.clone());
        if write {
            row.state = State::Uncertain;
        }
        if matches!(
            page,
            Page::SaveLibrary | Page::Backups | Page::Launch | Page::Planner | Page::Solve
        ) {
            row.slot = Some(self.profiles.active().id.clone());
        }
        self.workspace.ledger.active = Some(row);
    }
    pub(crate) fn end_receipt(&mut self) {
        let Some(mut row) = self.workspace.ledger.active.take() else {
            return;
        };
        let status = &self.tasks.status;
        if status.starts_with("已取消") {
            row.state = State::Stopped;
        } else if status == crate::reports::REPORT_READY || status == "离线构建完成。" {
            if row.state == State::Context {
                row.state = State::Report;
            }
            if row.state == State::Uncertain {
                row.issue = Issue::Receipt;
            }
        } else {
            if row.state != State::Uncertain {
                row.state = State::Failed;
            }
            row.issue = Issue::classify(status);
        }
        self.workspace.ledger.push(row);
    }

    pub(crate) fn toggle_ledger(&mut self, cx: &mut Context<Self>) {
        let book = &mut self.workspace.ledger;
        if book.open {
            book.close();
        } else {
            book.open = true;
            book.selected = None;
            if book.entries.is_empty() {
                book.push(Entry::new(self.page, self.page.title()));
            }
            self.task_details = false;
        }
        cx.notify();
    }

    fn follow_receipt(&mut self, seq: u64, cx: &mut Context<Self>) {
        let Some(row) = self.workspace.ledger.selected().filter(|r| r.seq == seq) else {
            return;
        };
        if self.tasks.busy()
            || row
                .slot
                .as_deref()
                .is_some_and(|s| s != self.profiles.active().id)
            || (self.management_only && !self.sections().contains(&row.page))
        {
            return;
        }
        let (page, title) = (row.page, row.title);
        self.workspace.ledger.close();
        if page == Page::Backups {
            self.saves.review_receipt(title == "导入存档");
        }
        if page == Page::SaveLibrary && matches!(title, "核对编队" | "保存编队") {
            self.open_save_section(crate::pages::saves::Section::Squads, cx);
        } else {
            self.navigate(page, cx);
        }
        // Navigation is deliberately not a retry of a committed command.
    }

    fn reveal_receipt(&mut self, path: &Path, cx: &mut Context<Self>) {
        if location_is_safe(&self.repo, path) {
            cx.reveal_path(path);
        } else {
            self.workspace.ledger.notice = Some("原位置已移动或不可用，未打开其他目录。");
            cx.notify();
        }
    }

    pub(crate) fn render_ledger(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let book = &self.workspace.ledger;
        let body = div().flex().flex_col().min_w_0().gap_2();
        if let Some(preview) = &book.preview {
            let seq = preview.seq;
            let mask = preview.fields;
            let exact = preview.bytes().unwrap_or_default();
            return body.child(card(cx,"脱敏诊断预览","只导出下方 JSON，不发送。可去掉任意字段组；不含账号、存档、路径、操作号和日志。")
                .child(div().flex().flex_wrap().items_center().gap_2()
                    .children([(1u8,"版本"),(2,"平台"),(4,"问题与分类"),(8,"前两分钟最多三条操作")]
                        .into_iter().filter(|(bit,_)| *bit!=8 || !preview.rows.is_empty()).map(|(bit,label)| {
                            Button::new(("feedback-field",bit as usize))
                                .label(format!("{} {label}", if mask&bit!=0 {"✓"} else {"＋"}))
                                .on_click(cx.listener(move |ui,_,_,cx|{
                                    let book=&mut ui.workspace.ledger;
                                    if let Some(p)=book.preview.as_mut().filter(|p| p.seq==seq && p.fields==mask) {
                                        p.fields^=bit;
                                        book.exported=None;
                                        book.notice=None;
                                        cx.notify();
                                    }
                                }))
                        })))
                .child(div().flex().flex_wrap().gap_2().items_center()
                    .child(button("receipt-export","导出到本机",true,mask!=0 && !exact.is_empty() && book.exported.is_none())
                        .on_click(cx.listener(move |ui,_,_,cx|{
                            let book=&mut ui.workspace.ledger;
                            let Some(p)=book.preview.as_ref().filter(|p| p.seq==seq && p.fields==mask) else {return;};
                            if book.exported.is_some(){return;}
                            match p.write(&ui.repo) {
                                Ok(path) => {book.exported=Some(path);book.notice=Some("已按预览导出，未上传。");}
                                Err(_) => {book.notice=Some("未确认导出。检查磁盘空间和反馈目录权限后重试。");}
                            }
                            cx.notify();
                        })))
                    .when_some(book.exported.clone(),|bar,path|bar.child(
                        button("receipt-reveal-feedback","显示诊断文件",false,true).on_click(
                            cx.listener(move|ui,_,_,cx|ui.reveal_receipt(&path,cx)))))
                    .child(button("receipt-return","回到记录",false,true).on_click(cx.listener(|ui,_,_,cx|{
                        ui.workspace.ledger.preview=None;
                        ui.workspace.ledger.notice=None;
                        cx.notify();
                    }))))
                .when_some(book.notice,|d,note|d.child(div().text_sm().text_color(p.muted).child(note)))
                .child(div().rounded_md().bg(p.surface).p_2().text_sm().child(exact)));
        }
        let Some(row) = book.selected() else {
            return body.child("本次未留下操作记录。");
        };
        let seq = row.seq;
        let at = book.entries.iter().position(|e| e.seq == seq).unwrap_or(0);
        let prev = book.entries.get(at + 1).map(|r| r.seq);
        let next = at
            .checked_sub(1)
            .and_then(|i| book.entries.get(i))
            .map(|r| r.seq);
        let mismatch = row
            .slot
            .as_deref()
            .is_some_and(|id| id != self.profiles.active().id);
        let allowed = !mismatch
            && !self.tasks.busy()
            && (!self.management_only || self.sections().contains(&row.page));
        let time = chrono::DateTime::from_timestamp(row.at, 0)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_default();
        let mut panel = card(
            cx,
            row.title,
            format!("{time} · {} · {}", row.page.title(), row.state.label()),
        );
        if row.issue != Issue::None {
            panel = panel.child(
                div()
                    .text_sm()
                    .text_color(p.warning)
                    .child(row.issue.text()),
            );
        }
        if let Some(slot) = &row.slot {
            let tag = slot.get(slot.len().saturating_sub(6)..).unwrap_or(slot);
            panel = panel.child(div().text_sm().text_color(p.muted).child(format!(
                "档位 #{tag} · {}",
                if mismatch {
                    "已切档，请先回到原档。"
                } else {
                    "仅返回原入口，不自动重发操作。"
                }
            )));
        }
        let destination = row.location.clone();
        let label = if row.output {
            "显示保存位置"
        } else {
            "显示报告目录"
        };
        panel = panel
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button(
                            "receipt-return-action",
                            if matches!(row.state, State::Failed | State::Refused | State::Stopped)
                            {
                                "回原页重试"
                            } else {
                                "回到操作页"
                            },
                            true,
                            allowed,
                        )
                        .on_click(cx.listener(move |ui, _, _, cx| ui.follow_receipt(seq, cx))),
                    )
                    .when_some(destination, |bar, path| {
                        bar.child(button("receipt-location", label, false, true).on_click(
                            cx.listener(move |ui, _, _, cx| ui.reveal_receipt(&path, cx)),
                        ))
                    })
                    .child(
                        button("receipt-prepare", "预览脱敏诊断", false, true).on_click(
                            cx.listener(move |ui, _, _, cx| {
                                let book = &mut ui.workspace.ledger;
                                if book.selected().is_some_and(|row| row.seq == seq) {
                                    book.prepare();
                                    cx.notify();
                                }
                            }),
                        ),
                    ),
            )
            .when_some(book.notice, |d, note| {
                d.child(div().text_sm().text_color(p.warning).child(note))
            });
        let start = at / 5 * 5;
        body.child(panel)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().text_sm().text_color(p.muted).child(format!(
                        "本次打开 · {} / {} · 最多保留 {LIMIT} 条",
                        at + 1,
                        book.entries.len()
                    )))
                    .children(
                        [
                            ("receipt-newer", "较新", next),
                            ("receipt-older", "较早", prev),
                        ]
                        .map(|(key, label, target)| {
                            button(key, label, false, target.is_some())
                                .small()
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if let Some(seq) = target {
                                        ui.workspace.ledger.selected = Some(seq);
                                        ui.workspace.ledger.notice = None;
                                        cx.notify();
                                    }
                                }))
                        }),
                    ),
            )
            .children(
                book.entries
                    .iter()
                    .enumerate()
                    .skip(start)
                    .take(5)
                    .map(|(i, item)| {
                        let id = item.seq;
                        let time = chrono::DateTime::from_timestamp(item.at, 0)
                            .map(|t| {
                                t.with_timezone(&chrono::Local)
                                    .format("%H:%M:%S")
                                    .to_string()
                            })
                            .unwrap_or_default();
                        Button::new(("receipt-select", i))
                            .w_full()
                            .label(format!("{time} · {} · {}", item.title, item.state.label()))
                            .when(id == seq, |b| b.bg(p.selected).text_color(p.accent))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.workspace.ledger.selected = Some(id);
                                ui.workspace.ledger.notice = None;
                                cx.notify();
                            }))
                    }),
            )
    }
}
