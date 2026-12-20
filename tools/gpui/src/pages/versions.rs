
use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder};
use gpui_component::{Disableable, Sizable, button::Button};
use serde::Deserialize;
use serde_json::Value;

use crate::{Desktop, Page, backend, reports::Report, tasks::TaskCommand, window::{button, card}};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Build {
    build_id: String,
    #[serde(default)]
    files: Vec<Artifact>,
}

#[derive(Deserialize)]
struct Artifact {
    id: String,
    version: Option<String>,
    commit: Option<String>,
    dirty: Option<bool>,
}
impl Build {
    fn label(&self, id: &str) -> String {
        let artifact = self.files.iter().find(|f| f.id == id);
        let mut line = artifact.and_then(|f| f.version.clone()).unwrap_or_else(|| "旧构建 · 未记录版本".into());
        if let Some(commit) = artifact.and_then(|f| f.commit.as_ref()) {
            line.push_str(&format!(" · 源码 {}", short(commit)));
        }
        if artifact.is_some_and(|f| f.dirty == Some(true)) {
            line.push_str(" · 含未提交修改");
        }
        line.push_str(&format!(" · 指纹 {}", short(&self.build_id)));
        line
    }
}
fn short(s: &str) -> String { s.chars().take(12).collect() }
fn fingerprint(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Component {
    id: String,
    label: String,
    managed: bool,
    active: Option<Build>,
    installed: Option<Build>,
    #[serde(default)]
    selected: bool,
    selection_id: Option<String>,
    issue: Option<String>,
    #[serde(default)]
    archives: Vec<Build>,
}
#[derive(Default)]
pub(crate) struct VersionsPage {
    items: Option<Vec<Component>>,
    expanded: Option<String>,
    pending: Option<Change>,
    desktop: Option<DesktopUpdate>,
    archive: Option<std::path::PathBuf>,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct DesktopUpdate {
    state: String,
    message: String,
    rollback: bool,
    old_version: String,
    new_version: String,
    sha256: String,
    commit: String,
}

struct Change {
    component: String,
    build_id: Option<String>,
    expected: String,
}

impl Desktop {
    fn version_job(
        &mut self, action: &'static str, component: Option<&str>,
        build_id: Option<&str>, expected: Option<&str>, cx: &mut Context<Self>,
    ) {
        if self.tasks.busy() || self.page != Page::Versions || (action != "list" && self.service.is_some()) {
            return;
        }
        let prepared = (|| -> Result<_> {
            let mut cmd = backend::desktop_job(&self.repo, "tool-versions")?;
            cmd.args(["-Action", action]);
            if let Some(c) = component { cmd.args(["-Component", c]); }
            if let Some(id) = build_id { cmd.args(["-BuildId", id]); }
            if let Some(id) = expected { cmd.args(["-ExpectedActiveId", id]); }
            let dir = backend::report_dir(&self.repo, "tool-versions")?;
            Ok(if action == "list" {
                TaskCommand::json(cmd, dir, Report::OnSuccess(Self::receive_versions))
            } else {
                TaskCommand::mutation(cmd, dir).with_report(Report::OnSuccess(Self::receive_versions))
            })
        })();
        self.start_task(prepared, cx);
    }
    pub(crate) fn load_versions(&mut self, cx: &mut Context<Self>) {
        self.version_job("list", None, None, None, cx)
    }

    pub(crate) fn ensure_versions(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Versions && self.versions.items.is_none() {
            self.load_versions(cx);
        }
    }

    pub(crate) fn invalidate_versions(&mut self) {
        self.versions.items = None;
    }

    pub(crate) fn abandon_version_change(&mut self) {
        self.versions.pending = None;
        self.versions.desktop = None;
        self.versions.archive = None;
    }
    fn receive_versions(&mut self, v: &Value) -> Result<Vec<String>> {
        let list: Vec<Component> = serde_json::from_value(v["components"].clone())
            .context("未读到构建版本清单")?;
        ensure!(list.iter().all(|c| c.active.iter().chain(c.archives.iter())
            .all(|b| fingerprint(&b.build_id))), "构建清单含无效指纹");
        self.versions.items = Some(list);
        Ok(vec!["已重新读取实际生效版本和本地归档。".into()])
    }
    fn choose_desktop_upgrade(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.service.is_some() { return; }
        let choose = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true, directories: false, multiple: false,
            prompt: Some("选择桌面 ZIP，旁边应有同版 SHA256SUMS.txt".into()),
        });
        let weak = cx.weak_entity();
        window.spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = choose.await else { return; };
            let Some(path) = paths.into_iter().next() else { return; };
            let _ = cx.update(|_, cx| weak.update(cx, |ui, cx| {
                if ui.page != Page::Versions || ui.tasks.busy() || ui.service.is_some() { return; }
                ui.versions.archive = Some(path);
                ui.desktop_update("preview", cx);
            }));
        }).detach();
    }

    fn desktop_update(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.page != Page::Versions || self.service.is_some() { return; }
        let prepared = (|| -> Result<_> {
            ensure!(self.repo.join(crate::tool_catalog::LAUNCHER).is_file(), "此操作仅适用于独立桌面包。");
            let mut cmd = backend::desktop_job(&self.repo, "desktop-update")?;
            cmd.args(["-Action", action]);
            if matches!(action, "preview" | "queue") {
                let path = self.versions.archive.as_ref().context("请先选择升级包")?;
                let local = backend::local(&crate::path_text(path))?;
                ensure!(local.is_file(), "请选择完整桌面 ZIP。");
                cmd.arg("-Archive").arg(crate::path_text(&local));
            }
            if matches!(action, "queue" | "rollback") {
                let plan = self.versions.desktop.as_ref().context("请重新预览")?;
                ensure!(plan.state == "preview" && plan.rollback == (action == "rollback")
                    && backend::hex64(&plan.sha256), "此预览已过期，请重新核对。");
                cmd.args(["-ExpectedSha", &plan.sha256]);
            }
            let dir = backend::report_dir(&self.repo, "desktop-upgrade")?;
            let receipt = Report::OnSuccess(Self::receive_desktop_update);
            Ok(if matches!(action, "preview" | "previous") {
                TaskCommand::json(cmd, dir, receipt).with_read_timeout(std::time::Duration::from_secs(300))
            } else {
                TaskCommand::mutation(cmd, dir).with_report(receipt)
            })
        })();
        self.versions.desktop = None;
        self.start_task(prepared, cx);
    }

    fn receive_desktop_update(&mut self, value: &Value) -> Result<Vec<String>> {
        let report: DesktopUpdate = serde_json::from_value(value.clone())?;
        ensure!(matches!(report.state.as_str(), "preview" | "queued" | "cancelled"), "未知的升级状态");
        ensure!(report.state == "cancelled" || (backend::hex64(&report.sha256) && report.commit.len() == 40),
            "升级回执不完整");
        let message = report.message.clone();
        self.versions.desktop = Some(report);
        Ok(vec![message])
    }

    fn desktop_switch_card(&self, editable: bool, cx: &mut Context<Self>) -> Div {
        let pending = self.repo.join(".desktop-update/pending.json").is_file();
        let previous = self.repo.join(".desktop-update/previous.json").is_file();
        let mut view = card(cx, "桌面升级与回退", "只切换程序。存档、资源、插件配置和快捷键保留在原位置。");
        if pending {
            return view.child("已安排下次启动切换。正常退出游戏和桌面，再双击原入口。")
                .child(button("desktop-cancel", "取消切换", false, editable)
                    .on_click(cx.listener(|ui, _, _, cx| ui.desktop_update("cancel", cx))));
        }
        view = view.child(div().flex().flex_wrap().gap_2()
            .child(button("desktop-zip", "选择升级包…", true, editable)
                .on_click(cx.listener(|ui, _, window, cx| ui.choose_desktop_upgrade(window, cx))))
            .when(previous, |row| row.child(button("desktop-previous", "退回上一版…", false, editable)
                .on_click(cx.listener(|ui, _, _, cx| ui.desktop_update("previous", cx))))));
        if let Some(plan) = &self.versions.desktop {
            if plan.state == "preview" {
                let action = if plan.rollback { "rollback" } else { "queue" };
                view = view.child(div().text_sm().child(format!("{} → {} · 提交 {} · SHA-256 {}",
                    plan.old_version, plan.new_version, short(&plan.commit), short(&plan.sha256))))
                    .child(div().text_sm().child("请确认来源可信，切换前会逐文件复核；启动失败将恢复上一版程序。"))
                    .child(button("desktop-queue", "确认，下次启动切换", false, editable)
                        .on_click(cx.listener(move |ui, _, _, cx| ui.desktop_update(action, cx))));
            } else {
                view = view.child(plan.message.clone());
            }
        }
        view
    }

    pub(crate) fn render_versions(&self, cx: &mut Context<Self>) -> Div {
        let idle = !self.tasks.busy();
        let editable = idle && self.service.is_none();
        let p = self.appearance.palette();
        let mut body = card(cx, "服务器与工具", "切换从下次启动生效，存档保持不变。")
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(button("refresh-tool-versions", "刷新清单", false, idle)
                    .on_click(cx.listener(|ui, _, _, cx| ui.load_versions(cx))))
                .when(self.service.is_some(), |row| row.child(
                    div().text_sm().text_color(p.warning).child("切换前请先停服。"))));
        if let Some(items) = &self.versions.items {
            for (i, item) in items.iter().enumerate() {
                let open = self.versions.expanded.as_ref() == Some(&item.id);
                let target = item.id.clone();
                let mut panel = div().flex().flex_col().gap_2().border_t_1().border_color(p.border.opacity(0.35)).pt_3()
                    .child(div().flex().items_center().gap_2()
                        .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(item.label.clone()))
                            .child(div().text_sm().text_color(p.muted).child(
                                item.active.as_ref().map(|b| b.label(&item.id)).unwrap_or_else(|| "未安装".into()))))
                        .when(item.managed && (item.installed.is_some() || !item.archives.is_empty()) && item.selection_id.as_deref().is_some_and(|id| id == "none" || fingerprint(id)),
                            |row| row.child(Button::new(("manage-build", i)).small().rounded_full()
                                .label(if open { "收起" } else { "管理版本" })
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.versions.pending = None;
                                    ui.versions.expanded = (!open).then(|| target.clone());
                                    cx.notify();
                                })))))
                    .when_some(item.issue.as_ref(), |d, issue| d.child(
                        div().text_sm().text_color(p.warning).child(issue.clone())));
                if item.managed && open {
                    if let Some(expected_id) = item.selection_id.as_ref().filter(|id| *id == "none" || fingerprint(id)) {
                        let effective = expected_id.clone();
                        let id = item.id.clone();
                        let stock_id = item.installed.as_ref().map(|build| build.build_id.clone());
                        panel = panel.child(div().flex().child(
                            Button::new(("archive-tool-version", i))
                                .small().label("归档默认构建").disabled(!editable || item.installed.is_none())
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if let Some(stock_id) = stock_id.as_deref() {
                                        ui.version_job("archive", Some(&id), Some(stock_id), None, cx);
                                    }
                                })),
                        ));
                        if item.selected && item.installed.is_some() {
                            let id = item.id.clone();
                            let expected = effective.clone();
                            panel = panel.child(
                                Button::new(("reset-tool-version", i)).small()
                                    .label("恢复使用默认构建…").disabled(!editable)
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        if ui.tasks.busy() || ui.service.is_some() { return; }
                                        ui.versions.pending = Some(Change {
                                            component: id.clone(), build_id: None, expected: expected.clone(),
                                        });
                                        cx.notify();
                                    })),
                            );
                        }
                        for (j, build) in item.archives.iter().enumerate() {
                            let id = item.id.clone();
                            let selected = build.build_id.clone();
                            let expected = effective.clone();
                            let same = selected == expected;
                            panel = panel.child(
                                div().flex().flex_wrap().items_center().gap_2()
                                    .child(div().text_sm().text_color(self.appearance.palette().muted).child(build.label(&item.id)))
                                    .child(Button::new(("switch-tool-version", i * 100_000 + j))
                                        .small().label(if same { "当前指纹" } else { "选用此构建…" })
                                        .disabled(!editable || same)
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            if ui.tasks.busy() || ui.service.is_some() { return; }
                                            ui.versions.pending = Some(Change {
                                                component: id.clone(),
                                                build_id: Some(selected.clone()),
                                                expected: expected.clone(),
                                            });
                                            cx.notify();
                                        }))),
                            );
                        }
                    }
                    if let Some(change) = self.versions.pending.as_ref().filter(|c| c.component == item.id) {
                        panel = panel.child(div().flex().flex_col().gap_2().p_3().bg(p.surface).rounded(gpui::px(16.))
                            .child(format!("确认更换{}？", item.label))
                            .child(div().text_sm().child(format!("当前指纹 {} → {}。下次运行时生效。",
                                short(&change.expected),
                                change.build_id.as_deref().map(short).unwrap_or_else(|| "默认构建".into()))))
                            .child(div().flex().flex_wrap().gap_2()
                                .child(button("confirm-tool-version", "确认切换", true, editable)
                                    .on_click(cx.listener(|ui, _, _, cx| {
                                        if let Some(change) = ui.versions.pending.take() {
                                            let action = if change.build_id.is_some() { "activate" } else { "default" };
                                            ui.version_job(action, Some(&change.component), change.build_id.as_deref(),
                                                Some(&change.expected), cx);
                                        }
                                    })))
                                .child(button("cancel-tool-version", "取消", false, idle)
                                    .on_click(cx.listener(|ui, _, _, cx| { ui.versions.pending = None; cx.notify(); })))));
                    }
                } else if !item.managed {
                    panel = panel.child(div().text_sm().text_color(p.muted).child(
                        if item.id == "data-package" { "随服务器成对切换。" } else { "请从对应安装或构建入口升级。" },
                    ));
                }
                body = body.child(panel);
            }
        } else {
            body = body.child(if idle { "尚未读取清单。" } else { "正在读取清单…" });
        }
        div().flex().flex_col().gap_3()
            .when(self.repo.join(crate::tool_catalog::LAUNCHER).is_file(), |view| {
                view.child(self.desktop_switch_card(editable, cx))
            })
            .child(body)
    }
}
