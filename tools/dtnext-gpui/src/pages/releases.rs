use gpui::{
    Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};
use gpui_component::Disableable;

use crate::{
    Desktop, Field,
    commands::Tool,
    window::{button, card},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ResourceTab {
    #[default]
    Versions,
    Library,
    Audit,
}

impl Desktop {
    pub(crate) fn render_releases(&self, cx: &mut Context<Self>) -> Div {
        let tab = self.resource_tab;
        let panel = match tab {
            ResourceTab::Versions => self.render_release_versions(cx),
            ResourceTab::Library => self.render_resource_library(cx),
            ResourceTab::Audit => self.render_resource_audit(cx),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.))
            .gap_3()
            .child(div().flex_none().text_xl().child("本机资源"))
            .child(
                div().flex().flex_none().gap_2().children(
                    [
                        (ResourceTab::Versions, "resource-versions", "版本"),
                        (ResourceTab::Library, "resource-library", "资源库"),
                        (ResourceTab::Audit, "resource-audit", "分发检查"),
                    ]
                    .map(|(item, id, label)| {
                        button(id, label, tab == item, true).on_click(cx.listener(
                            move |ui, _, _, cx| {
                                ui.resource_tab = item;
                                cx.notify();
                            },
                        ))
                    }),
                ),
            )
            .child(
                div()
                    .id(("resources-panel", tab as usize))
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(panel),
            )
    }

    fn render_release_versions(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let busy = self.tasks.busy();
        let idle = !busy && self.service.is_none();
        let selected = self.releases.get(self.selected);
        let has_equivalent = self.releases.iter().any(|r| r.group != r.id);
        let selected_group = selected.map(|r| &r.group);
        let mut list = div()
            .id("resource-release-list")
            .max_h(px(210.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        for (i, r) in self.releases.iter().enumerate() {
            let same_group = selected_group == Some(&r.group);
            if !self.show_equivalent_releases
                && ((same_group && i != self.selected) || (!same_group && r.group != r.id))
            {
                continue;
            }
            let count = self.releases.iter().filter(|x| x.group == r.group).count();
            let active = i == self.selected;
            let title = format!("PC {} · {} · {}", r.client, r.assets, &r.id[..8]);
            list = list.child(
                gpui_component::button::Button::new(("release", i))
                    .w_full()
                    .justify_start()
                    .disabled(!idle && !active)
                    .when(active, |b| {
                        use gpui_component::button::ButtonVariants;
                        b.primary()
                    })
                    .label(format!(
                        "{}{title}{}",
                        if active { "✓ " } else { "" },
                        if count > 1 && !self.show_equivalent_releases {
                            format!(" · {count} 份同内容")
                        } else {
                            String::new()
                        }
                    ))
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                        if !ui.tasks.busy() && ui.service.is_none() {
                            ui.select_release(i, cx);
                            ui.launch.resource_pinned = true;
                            cx.notify();
                        }
                    })),
            );
        }
        let detail =
            selected.map(|r| {
                let folder = r.package.parent().unwrap_or(&r.package).to_owned();
                card(
                    cx,
                    "当前选中",
                    "手动选择只影响本窗口，不切换存档，也不修改全局发布。",
                )
                .child(
                    div()
                        .text_sm()
                        .child(format!("PC {} · {}", r.client, r.assets)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.muted)
                        .child(format!("指纹 · {}", r.id)),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            button("resource-reveal", "打开资源目录", false, true)
                                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&folder))),
                        )
                        .child(button("history", "导出活动目录", false, !busy).on_click(
                            cx.listener(|ui, _, _, cx| {
                                ui.resource_tab = ResourceTab::Audit;
                                ui.run(Tool::History, cx);
                            }),
                        )),
                )
            });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().text_sm().text_color(p.muted).child(
                        if self.releases.is_empty() {
                            "尚未找到可用版本。".to_owned()
                        } else {
                            format!("发现 {} 份发布", self.releases.len())
                        },
                    ))
                    .child(
                        button("refresh", "重新扫描", false, idle)
                            .on_click(cx.listener(|ui, _, _, cx| ui.refresh_releases(cx))),
                    )
                    .when(self.using_default_resource_root(cx), |row| row.child(
                        button("automatic-install-resources", "跟随游戏目录", !self.launch.resource_pinned, idle)
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.launch.resource_pinned = false;
                                cx.notify();
                            })),
                    ))
                    .when(has_equivalent, |row| {
                        row.child(
                            button(
                                "show-equivalent-releases",
                                if self.show_equivalent_releases {
                                    "合并同内容"
                                } else {
                                    "展开同内容"
                                },
                                false,
                                true,
                            )
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.show_equivalent_releases = !ui.show_equivalent_releases;
                                cx.notify();
                            })),
                        )
                    }),
            )
            .when(!self.releases.is_empty(), |d| d.child(list))
            .when_some(detail, |d, detail| d.child(detail))
    }

    fn render_resource_library(&self, cx: &mut Context<Self>) -> Div {
        let idle = !self.tasks.busy() && self.service.is_none();
        card(
            cx,
            "资源库目录",
            "请选择包含 releases 子目录的资源库，不是游戏安装目录。",
        )
        .child(self.row(
            "资源库目录",
            Field::ReleaseRoot,
            Some(("pick-root", true)),
            cx,
        ))
        .child(div().flex().child(
            button("scan-library", "扫描并查看版本", true, idle).on_click(cx.listener(
                |ui, _, _, cx| {
                    ui.refresh_releases(cx);
                    ui.resource_tab = ResourceTab::Versions;
                    cx.notify();
                },
            )),
        ))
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
