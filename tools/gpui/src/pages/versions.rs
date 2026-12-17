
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
    pending: Option<Change>,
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
            let mut cmd = backend::desktop_script(&self.repo, "gpui/tool-versions.ps1")?;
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
    }
    fn receive_versions(&mut self, v: &Value) -> Result<Vec<String>> {
        let list: Vec<Component> = serde_json::from_value(v["components"].clone())
            .context("未读到构建版本清单")?;
        ensure!(list.iter().all(|c| c.active.iter().chain(c.archives.iter())
            .all(|b| fingerprint(&b.build_id))), "构建清单含无效指纹");
        self.versions.items = Some(list);
        Ok(vec!["已重新读取实际生效版本和本地归档。".into()])
    }
    pub(crate) fn render_versions(&self, cx: &mut Context<Self>) -> Div {
        let idle = !self.tasks.busy();
        let editable = idle && self.service.is_none();
        let mut body = card(cx, "服务器与工具版本",
            "显示本机实际可用的构建。构建版本不是游戏资源版本。切换只影响下次启动，不修改存档。",
        ).child(button("refresh-tool-versions", "刷新版本清单", true, idle)
            .on_click(cx.listener(|ui, _, _, cx| ui.load_versions(cx))));
        if !editable && idle {
            body = body.child("切换前请正常停止本机服务。");
        }
        if let Some(items) = &self.versions.items {
            for (i, item) in items.iter().enumerate() {
                let current = item.active.as_ref();
                let mut panel = card(cx, item.label.clone(),
                    current.map(|b| b.label(&item.id)).unwrap_or_else(|| "未安装".into()),
                );
                if let Some(issue) = &item.issue {
                    panel = panel.child(div().text_sm().text_color(self.appearance.palette().muted).child(issue.clone()));
                }
                if item.managed {
                    if let Some(expected_id) = item.selection_id.as_ref().filter(|id| *id == "none" || fingerprint(id)) {
                        let effective = expected_id.clone();
                        let id = item.id.clone();
                        let stock_id = item.installed.as_ref().map(|build| build.build_id.clone());
                        panel = panel.child(
                            Button::new(("archive-tool-version", i))
                                .small().label("归档默认构建").disabled(!editable || item.installed.is_none())
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if let Some(stock_id) = stock_id.as_deref() {
                                        ui.version_job("archive", Some(&id), Some(stock_id), None, cx);
                                    }
                                })),
                        );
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
                } else {
                    panel = panel.child(div().text_sm().text_color(self.appearance.palette().muted).child(
                        if item.id == "data-package" { "随服务器成对切换。" } else { "仅显示，使用对应安装或构建入口升级。" },
                    ));
                }
                body = body.child(panel);
            }
        } else {
            body = body.child("尚未读取清单。");
        }
        body.when_some(self.versions.pending.as_ref(), |d, change| {
            d.child(
                card(cx, "确认更换构建",
                    format!("当前指纹 {} → {}。只有下次运行时才使用新构建。",
                        short(&change.expected), change.build_id.as_deref().map(short).unwrap_or_else(|| "默认构建".into())),
                ).child(button("confirm-tool-version", "确认切换", true, editable)
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if let Some(change) = ui.versions.pending.take() {
                            let action = if change.build_id.is_some() { "activate" } else { "default" };
                            ui.version_job(action, Some(&change.component), change.build_id.as_deref(),
                                Some(&change.expected), cx);
                        }
                    })))
                .child(button("cancel-tool-version", "取消", false, idle)
                    .on_click(cx.listener(|ui, _, _, cx| {ui.abandon_version_change(); cx.notify();}))),
            )
        })
    }
}
