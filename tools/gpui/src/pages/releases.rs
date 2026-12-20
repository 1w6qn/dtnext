use anyhow::Context as _;
use gpui::{
    Context, Div, Entity, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled,
    Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use std::path::{Path, PathBuf};

use crate::{
    Desktop, Field, backend,
    commands::Tool,
    input, path_text,
    catalog::resources::{registry::Registry, usage},
    window::{button, card, page_tabs},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ResourceTab {
    #[default]
    Versions,
    Library,
    Recycle,
    Audit,
}

pub(crate) struct ResourcePage {
    pub registry: Registry,
    pub scanned_root: Option<PathBuf>,
    pub recycled: Vec<crate::catalog::resources::Release>,
    query: Entity<InputState>,
    name: Entity<InputState>,
    edit: Option<(String, bool)>,
    dependency_preview: Option<usage::Preview>,
    choosing: bool,
    details_open: bool,
    importing: bool,
    note: Option<String>,
}

impl ResourcePage {
    pub(crate) fn new(repo: &Path, window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let (registry, note) = match Registry::load(repo) {
            Ok(registry) => (registry, None),
            Err(error) => (Registry::default(), Some(format!("{error:#}"))),
        };
        let query = input(window, cx, "筛选名称、版本或指纹", String::new());
        cx.subscribe(&query, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            registry,
            scanned_root: None,
            recycled: Vec::new(),
            query,
            name: input(window, cx, "显示名称（留空恢复默认）", String::new()),
            edit: None,
            dependency_preview: None,
            choosing: false,
            details_open: false,
            importing: false,
            note,
        }
    }
}

impl Desktop {
    pub(crate) fn remember_resource_usage(&mut self, result: &serde_json::Value, source: &str) {
        if result["found"] != true || !matches!(source, "live" | "snapshot") {
            return;
        }
        let slot = self.profiles.active();
        let live = self.service.as_ref()
            .filter(|s| source == "live" && s.work == slot.work_dir(&self.repo))
            .map(|s| s.release_id.as_str());
        if let Err(e) = usage::remember(&self.repo, slot, live, result) {
            self.resources.note = Some(format!("无法更新录像依赖，先保留旧资源：{e:#}"));
        }
    }

    fn inspect_removal(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.resource_idle() { return; }
        let Some(row) = self.releases.get(self.selected).filter(|r| r.id == id) else { return; };
        let Some(package) = row.package.file_name().and_then(|s| s.to_str()).map(str::to_owned) else { return; };
        let aliases = self.releases.iter().filter(|r| r.group == row.group)
            .map(|r| r.id.clone()).collect();
        let repo = self.repo.clone();
        let slots = self.profiles.slots.clone();
        let id = id.to_owned();
        let root = self.resources.scanned_root.clone();
        self.resources.dependency_preview = None;
        self.resources.edit = Some((id.clone(), true));
        let scan = cx.background_executor().spawn(async move {
            let roots = match crate::launch_path("HISTORYROOT")? {
                Some(path) => vec![path],
                None => vec![repo.join("run/activity-history"), repo.join("run/native-gui/history")],
            };
            usage::preview(&repo, &slots, &aliases, &package, &roots)
        });
        cx.spawn(async move |weak, cx| {
            let result = scan.await;
            let _ = weak.update(cx, |ui, cx| {
                if ui.resources.edit.as_ref() != Some(&(id.clone(), true))
                    || root != ui.resources.scanned_root { return; }
                ui.resources.dependency_preview = Some(result.unwrap_or_else(|e| usage::Preview {
                    lines: vec![format!("无法核对依赖，已保留原发布：{e:#}")],
                    protected: true,
                }));
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn resource_idle(&self) -> bool {
        !self.tasks.busy() && self.service.is_none() && !self.resources.importing
    }

    pub(crate) fn scan_and_save_resource_library(&mut self, cx: &mut Context<Self>) {
        if !self.resource_idle() {
            return;
        }
        self.resources.note = None;
        self.resources.edit = None;
        self.refresh_releases(cx);
        let result = (|| {
            let root = backend::local(&self.value(Field::ReleaseRoot, cx))?;
            anyhow::ensure!(
                self.resources.scanned_root.as_ref() == Some(&root),
                "当前目录未通过资源扫描"
            );
            self.resources.registry.edit(&self.repo, &root, |_| Ok(()))
        })();
        self.resource_result(result, "已保存资源库目录", cx);
    }

    fn resource_result(
        &mut self,
        result: anyhow::Result<()>,
        success: &str,
        cx: &mut Context<Self>,
    ) {
        self.resources.note = Some(match result {
            Ok(()) => success.into(),
            Err(err) => format!("{err:#}"),
        });
        cx.notify();
    }

    fn resource_root_for_edit(&self, cx: &Context<Self>) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(self.resource_idle(), "请先停止本机服务或等待当前任务完成");
        let root = backend::local(&self.value(Field::ReleaseRoot, cx))?;
        anyhow::ensure!(
            self.resources.scanned_root.as_ref() == Some(&root),
            "目录已改变，请先扫描并保存"
        );
        Ok(root)
    }

    fn pin_resource(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        let result = (|| {
            let root = self.resource_root_for_edit(cx)?;
            let index = if let Some(id) = id {
                Some(
                    self.releases
                        .iter()
                        .position(|row| row.id == id)
                        .context("资源已不在列表")?,
                )
            } else {
                None
            };
            self.resources.registry.edit(&self.repo, &root, |lib| {
                lib.selected = id.map(str::to_owned);
                Ok(())
            })?;
            if let Some(index) = index {
                self.select_release(index, cx);
                self.launch.resource_pinned = true;
                self.resources.choosing = false;
            } else {
                self.refresh_releases(cx);
            }
            Ok(())
        })();
        self.resource_result(
            result,
            if id.is_some() {
                "已保存该资源选择"
            } else {
                "已恢复跟随游戏目录"
            },
            cx,
        );
    }

    fn edit_resource_entry(&mut self, id: &str, action: &str, cx: &mut Context<Self>) {
        let result = (|| {
            let root = self.resource_root_for_edit(cx)?;
            let rows = crate::catalog::resources::releases(&root)?.all;
            let release = rows
                .iter()
                .find(|row| row.id == id)
                .context("资源已不在目录中")?;
            let name = self.resources.name.read(cx).value().trim().to_owned();
            self.resources.registry.edit(&self.repo, &root, |library| {
                match action {
                    "rename" => library.rename(release, &rows, &name)?,
                    "hide" => {
                        anyhow::ensure!(self.resources.dependency_preview.as_ref().is_some_and(|p| !p.protected),
                            "请先核对存档和录像引用。");
                        library.hide(release, &rows);
                    }
                    _ => library.restore(release, &rows),
                }
                Ok(())
            })?;
            self.resources.edit = None;
            self.refresh_releases(cx);
            Ok(())
        })();
        self.resource_result(
            result,
            match action {
                "rename" => "已保存显示名称",
                "hide" => "已移入回收区，原资源文件未改动",
                _ => "已恢复资源",
            },
            cx,
        );
    }

    fn pick_resource_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = match self.resource_root_for_edit(cx) {
            Ok(root) => root,
            Err(error) => {
                self.resource_result(Err(error), "", cx);
                return;
            }
        };
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择完整发布目录（含 release.json）".into()),
        });
        let owner = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let Ok(Ok(Some(paths))) = picker.await else {
                    return;
                };
                let Some(path) = paths.first().cloned() else {
                    return;
                };
                let requested_root = root.clone();
                let prepared = cx
                    .update(|_, cx| {
                        owner.update(cx, |ui, cx| {
                            if ui.resource_root_for_edit(cx).ok().as_ref() != Some(&requested_root)
                            {
                                return None;
                            }
                            ui.resources.importing = true;
                            ui.resources.note = Some("正在校验并导入资源…".into());
                            cx.notify();
                            let root = requested_root.clone();
                            Some(cx.background_executor().spawn(async move {
                                let source = backend::local(&path_text(&path))?;
                                crate::catalog::resources::import_release(&root, &source)
                            }))
                        })
                    })
                    .ok()
                    .and_then(Result::ok)
                    .flatten();
                let Some(work) = prepared else {
                    return;
                };
                let result = work.await;
                let _ = cx.update(|_, cx| {
                    owner.update(cx, |ui, cx| {
                        ui.resources.importing = false;
                        match result {
                            Ok(id) => {
                                let visible = (|| -> anyhow::Result<()> {
                                    let root = ui.resource_root_for_edit(cx)?;
                                    anyhow::ensure!(
                                        root == requested_root,
                                        "导入已完成；资源库目录已切换，请返回原目录查看"
                                    );
                                    let rows = crate::catalog::resources::releases(&root)?.all;
                                    let row = rows
                                        .iter()
                                        .find(|row| row.id == id)
                                        .context("导入结果未通过资源扫描")?;
                                    ui.resources.registry.edit(&ui.repo, &root, |lib| {
                                        lib.restore(row, &rows);
                                        Ok(())
                                    })?;
                                    ui.refresh_releases(cx);
                                    ui.resource_tab = ResourceTab::Versions;
                                    Ok(())
                                })();
                                ui.resource_result(visible, "资源已加入，重复内容复用原发布", cx);
                            }
                            Err(error) => ui.resource_result(Err(error), "", cx),
                        }
                    })
                });
            })
            .detach();
    }
}

impl Desktop {
    pub(crate) fn render_releases(&self, cx: &mut Context<Self>) -> Div {
        let tab = self.resource_tab;
        let panel = match tab {
            ResourceTab::Versions => self.render_release_versions(cx),
            ResourceTab::Library => self.render_resource_library(cx),
            ResourceTab::Recycle => self.render_recycle(cx),
            ResourceTab::Audit => self.render_resource_audit(cx),
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.))
            .gap_3()
            .child(page_tabs(
                [
                    (ResourceTab::Versions, "resource-versions", "选择版本"),
                    (ResourceTab::Library, "resource-library", "导入与目录"),
                    (ResourceTab::Recycle, "resource-recycle", "回收区"),
                    (ResourceTab::Audit, "resource-audit", "分发检查"),
                ],
                tab, true, cx, |ui, item, cx| {
                    ui.resource_tab = item;
                    cx.notify();
                },
            ))
            .child(
                div()
                    .id(("resources-panel", tab as usize))
                    .w_full()
                    .min_w(px(0.))
                    .child(panel),
            )
    }

    fn render_release_versions(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let idle = self.resource_idle();
        let selected = self.releases.get(self.selected);
        let root = self.resources.scanned_root.as_ref();
        let library = root
            .map(|p| self.resources.registry.library(p))
            .unwrap_or_default();
        let query = self.resources.query.read(cx).value().trim().to_lowercase();
        let mut list = div()
            .id("resource-release-list")
            .max_h(px(240.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        let count = self.releases.iter().filter(|r| r.group == r.id).count();
        let choosing = selected.is_none() || self.resources.choosing;
        let mut shown = 0;
        for (i, r) in self.releases.iter().enumerate().take(if choosing { self.releases.len() } else { 0 }) {
            let same_group = selected.is_some_and(|s| s.group == r.group);
            // An exact historical fingerprint (or a useful prefix) must be
            // selectable even if the normal list folds it into another row.
            let by_id = query.len() >= 8 && query.len() <= 64
                && query.bytes().all(|c| c.is_ascii_hexdigit()) && r.id.starts_with(&query);
            if !by_id && ((same_group && i != self.selected) || (!same_group && r.group != r.id)) {
                continue;
            }
            let custom = library.name(&r.group, &self.releases);
            let title = format!("PC {} · {} · {}", r.client, r.assets, &r.id[..8]);
            let matches = [title.as_str(), r.id.as_str(), custom.unwrap_or_default()];
            if !query.is_empty()
                && !matches
                    .iter()
                    .any(|text| text.to_lowercase().contains(&query))
            {
                continue;
            }
            shown += 1;
            let aliases = self.releases.iter().filter(|x| x.group == r.group).count();
            let active = i == self.selected;
            let id = r.id.clone();
            let display = custom.map_or_else(|| title.clone(), |name| format!("{name} · {title}"));
            list = list.child(
                Button::new(("release", i))
                    .w_full()
                    .justify_start()
                    .disabled(!idle)
                    .when(active, |b| b.primary())
                    .label(format!(
                        "{}{display}{}",
                        if active { "✓ " } else { "" },
                        if aliases > 1 {
                            format!(" · 合并 {aliases} 份")
                        } else {
                            String::new()
                        }
                    ))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.resources.edit = None;
                        ui.pin_resource(Some(&id), cx);
                    })),
            );
        }
        let detail = selected.filter(|_| self.resources.details_open).map(|r| {
            let folder = r.directory.clone();
            let rename = r.id.clone();
            let remove = r.id.clone();
            let display_name = library.name(&r.group, &self.releases).unwrap_or_default().to_owned();
            let current_edit = self.resources.edit.as_ref().filter(|(id, _)| id == &r.id);
            let id = r.id.clone();
            let detail = div().flex().flex_col().gap_2()
                .child(div().text_xs().text_color(p.muted).child(format!("指纹 · {}", r.id)))
                .when(current_edit.is_none(), |d| d.child(div().flex().flex_wrap().gap_2()
                    .child(button("resource-reveal", "打开目录", false, true).on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&folder))))
                    .child(button("resource-rename", "改名", false, idle).on_click(cx.listener(move |ui, _, win, cx| {
                        ui.resources.name.update(cx, |input, cx| input.set_value(display_name.clone(), win, cx));
                        ui.resources.edit = Some((rename.clone(), false)); cx.notify();
                    })))
                    .child(button("resource-remove", "移除…", false, idle).on_click(cx.listener(move |ui, _, _, cx| {
                        ui.inspect_removal(&remove, cx);
                    })))
                    .child(button("history", "导出活动目录", false, !self.tasks.busy()).on_click(cx.listener(|ui, _, _, cx| {
                        ui.resource_tab = ResourceTab::Audit; ui.run(Tool::History, cx);
                    })))));
            if let Some((_, removing)) = current_edit {
                let removing = *removing;
                detail.child(div().flex().flex_col().gap_2()
                    .when(removing, |row| {
                        let Some(preview) = &self.resources.dependency_preview else {
                            return row.child("正在核对存档、历史活动和录像…");
                        };
                        row.child(if preview.protected { "有旧档、活动或录像依赖此资源。已保留，暂不移除。" }
                            else { "只移入回收区，原文件不删除。对应的折叠版本会一起移出。" })
                            .child(div().id("resource-dependencies").max_h(px(132.)).overflow_y_scroll()
                                .children(preview.lines.iter().map(|line| div().text_sm().child(line.clone()))))
                    })
                    .when(!removing, |row| row.child(Input::new(&self.resources.name)))
                    .child(div().flex().flex_wrap().gap_2()
                        .child(button("resource-apply-edit", if removing {"移入回收区"} else {"保存名称"}, true,
                            idle && (!removing || self.resources.dependency_preview.as_ref().is_some_and(|p| !p.protected)))
                            .on_click(cx.listener(move |ui, _, _, cx| ui.edit_resource_entry(&id, if removing {"hide"} else {"rename"}, cx))))
                        .child(button("resource-cancel-edit", "取消", false, true)
                            .on_click(cx.listener(|ui, _, _, cx| { ui.resources.edit = None; cx.notify(); })))))
            } else { detail }
        });
        let editing = self.resources.edit.as_ref().is_some_and(|(id, _)| selected.is_some_and(|r| &r.id == id));
        let title = selected.map_or_else(|| "选择资源版本".to_owned(), |r| {
            let mode = if self.launch.resource_pinned { "已固定" } else { "自动匹配" };
            let name = library.name(&r.group, &self.releases).unwrap_or_default();
            if name.is_empty() { format!("PC {} · {mode}", r.client) }
            else { format!("{name} · PC {} · {mode}", r.client) }
        });
        let hint = if let Some(r) = selected {
            format!("资源 {} · 指纹 {}", r.assets, &r.id[..8])
        } else if count == 0 {
            "尚未找到可用资源。请在「导入与目录」读取游戏资源或导入发布。".to_owned()
        } else { String::new() };
        card(cx, title, hint)
            .child(div().flex().flex_wrap().items_center().gap_2()
                .when(selected.is_some(), |row| row.child(
                    button("resource-choose", if choosing { "收起列表" } else { "更换版本" }, !choosing, !editing)
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.resources.choosing = !ui.resources.choosing;
                            ui.resources.details_open = false;
                            cx.notify();
                        }))))
                .when(self.launch.resource_pinned && root.is_some(), |row| row.child(
                    button("automatic-install-resources", "跟随游戏目录", false, idle && !editing)
                        .on_click(cx.listener(|ui, _, _, cx| ui.pin_resource(None, cx)))))
                .when(selected.is_some(), |row| row.child(
                    button("resource-details", if self.resources.details_open { "收起版本管理" } else { "管理此版本" },
                        false, !editing)
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.resources.details_open = !ui.resources.details_open;
                            ui.resources.choosing = false;
                            cx.notify();
                        }))))
                .when(count == 0, |row| row.child(
                    button("resource-open-library", "导入资源", true, idle)
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.resource_tab = ResourceTab::Library;
                            cx.notify();
                        }))))
                .child(button("refresh", "重新扫描", false, idle)
                    .on_click(cx.listener(|ui, _, _, cx| ui.refresh_releases(cx)))))
            .when_some(detail, |d, detail| d.child(detail))
            .when_some(self.resources.note.as_ref(), |d, note| {
                d.child(div().text_sm().text_color(p.muted).child(note.clone()))
            })
            .when_some(self.tasks.results.get(&crate::Page::Releases), |d, result| {
                d.child(div().text_sm().text_color(p.muted).child(result.status.clone()))
            })
            .when(selected.is_none() && self.launch.resource_pinned, |d| {
                d.child("固定的发布不可用。请恢复原发布、另选版本或恢复自动匹配。")
            })
            .when(selected.is_none() && !self.launch.resource_pinned && count > 0, |d| {
                d.child("没有与当前游戏匹配的发布。可以从首页准备资源，或点选版本手动固定。")
            })
            .when(choosing && count > 0, |d| d
                .child(div().text_sm().text_color(p.muted).child("选中版本后，下次启动会继续使用它。"))
                .child(div().flex().items_center().gap_2()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.resources.query)))
                    .child(div().text_sm().text_color(p.muted).child(format!("{shown} / {count}"))))
                .child(list))
            .when(choosing && count > 0 && shown == 0, |d| d.child("没有匹配的发布。"))
    }

    fn render_recycle(&self, cx: &mut Context<Self>) -> Div {
        let idle = self.resource_idle();
        let library = self.resources.scanned_root.as_ref()
            .map(|root| self.resources.registry.library(root)).unwrap_or_default();
        let raw = &self.resources.recycled;
        let mut panel = card(
            cx,
            "回收区",
            if raw.is_empty() {
                "没有已移除的发布。"
            } else {
                "原始资源文件仍在，恢复不会覆盖其他发布。"
            },
        );
        for (i, r) in raw.iter().filter(|r| r.id == r.group).enumerate() {
            let id = r.id.clone();
            let name = library
                .name(&r.group, raw)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("PC {} · {} · {}", r.client, r.assets, &r.id[..8]));
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().text_sm().child(name))
                    .child(
                        Button::new(("restore-resource", i))
                            .label("恢复")
                            .disabled(!idle)
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.edit_resource_entry(&id, "restore", cx)
                            })),
                    ),
            );
        }
        panel.when_some(self.resources.note.as_ref(), |d, note| d.child(div().text_sm().child(note.clone())))
    }

    fn render_resource_library(&self, cx: &mut Context<Self>) -> Div {
        let idle = self.resource_idle();
        let ready = idle && self.resources.scanned_root.is_some();
        let game = self.installed_resource_versions(cx);
        div().flex().flex_col().gap_3()
            .child(card(cx, "导入资源", if self.resources.scanned_root.is_none() {
                "请先在下方选择并扫描资源库。".to_owned()
            } else if let Some((client, assets)) = &game {
                format!("本机 PC {client} · {assets}")
            } else { "可导入已有的资源发布。".to_owned() })
                .child(div().flex().flex_wrap().gap_2()
                    .when(game.is_some(), |row| row.child(
                        button("prepare-game-resources", "从游戏读取", true, ready)
                            .on_click(cx.listener(|ui, _, _, cx| ui.run(Tool::PrepareResources, cx)))))
                    .child(button("resource-import", "导入发布…", game.is_none(), ready)
                        .on_click(cx.listener(|ui, _, win, cx| ui.pick_resource_import(win, cx)))))
                .when_some(self.resources.note.as_ref(), |d, note| d.child(div().text_sm().child(note.clone()))))
            .child(card(cx, "资源库目录", "选择包含 releases 子目录的文件夹。")
                .child(self.row("目录", Field::ReleaseRoot, Some(("pick-root", true)), cx))
                .child(div().flex().child(button("scan-library", "扫描并保存目录", true, idle)
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.scan_and_save_resource_library(cx);
                        ui.resource_tab = ResourceTab::Versions;
                        cx.notify();
                    })))))
    }

    fn render_resource_audit(&self, cx: &mut Context<Self>) -> Div {
        let enabled = !self.tasks.busy() && self.releases.get(self.selected).is_some();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                card(cx, "离线检查分发", "只检查当前选中版本，不应用分发配置。")
                    .child(self.row(
                        "分发配置",
                        Field::AssetProfile,
                        Some(("pick-distribution", false)),
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .child(button("asset-audit", "运行检查", true, enabled).on_click(
                                cx.listener(|ui, _, _, cx| ui.run(Tool::AssetAudit, cx)),
                            )),
                    ),
            )
            .when_some(
                self.tasks.results.get(&crate::Page::Releases),
                |d, result| {
                    d.child(
                        card(cx, "本次结果", result.status.clone())
                            .when_some(result.directory.clone(), |r, dir| {
                                r.child(
                                    div().flex().child(
                                        button("resource-report", "打开报告目录", false, true)
                                            .on_click(
                                                cx.listener(move |_, _, _, cx| {
                                                    cx.reveal_path(&dir)
                                                }),
                                            ),
                                    ),
                                )
                            })
                            .child(
                                div()
                                    .id("resource-result-lines")
                                    .max_h(px(160.))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .children(
                                        result
                                            .lines
                                            .iter()
                                            .map(|line| div().text_sm().child(line.clone())),
                                    ),
                            ),
                    )
                },
            )
    }
}
