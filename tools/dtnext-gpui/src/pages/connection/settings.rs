use gpui::{
    Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder,
};
use gpui_component::Disableable;

use super::{ClientJob, Inspection};
use crate::{
    Desktop, Field, Page,
    window::{button, card},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    Connections,
    Install,
    Appearance,
    Maintenance,
}

impl Desktop {
    pub(crate) fn open_maintenance_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_tab = SettingsTab::Maintenance;
        self.navigate(Page::Settings, cx);
    }

    pub(crate) fn render_settings(&self, cx: &mut Context<Self>) -> Div {
        let tab = self.settings_tab;
        let panel = match tab {
            SettingsTab::Connections => self.render_connections(cx),
            SettingsTab::Install => card(cx, "游戏安装", "")
                .child(self.render_game_directory(cx))
                .child(
                    div().flex().child(
                        button("launch-client-options", "客户端与插件", false, true)
                            .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Client, cx))),
                    ),
                ),
            SettingsTab::Appearance => self.appearance_picker(cx),
            SettingsTab::Maintenance => card(cx, "维护", "").child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        ("maint-server", "服务端", Page::Server),
                        ("maint-resources", "本机资源", Page::Releases),
                        ("maint-saves", "存档与备份", Page::Backups),
                        ("maint-client", "客户端与插件", Page::Client),
                        ("maint-versions", "构建版本", Page::Versions),
                        ("maint-build", "项目维护", Page::Maintenance),
                    ]
                    .map(|(id, title, page)| {
                        button(id, title, false, true)
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if page == Page::Backups {
                                    ui.open_save_overview(cx);
                                } else {
                                    ui.navigate(page, cx);
                                }
                            }))
                    }),
                ),
            ),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h(gpui::px(0.))
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().text_xl().child("设置"))
                    .child(
                        button("settings-back-launch", "返回开始游戏", false, true)
                            .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Launch, cx))),
                    ),
            )
            .child(
                div().flex().flex_none().gap_2().children(
                    [
                        (SettingsTab::Connections, "settings-connections", "服务器"),
                        (SettingsTab::Install, "settings-install", "游戏安装"),
                        (SettingsTab::Appearance, "settings-appearance", "外观"),
                        (SettingsTab::Maintenance, "settings-maintenance", "维护"),
                    ]
                    .map(|(item, id, label)| {
                        button(id, label, tab == item, true).on_click(cx.listener(
                            move |ui, _, _, cx| {
                                ui.settings_tab = item;
                                cx.notify();
                            },
                        ))
                    }),
                ),
            )
            .child(
                div()
                    .id(("settings-panel", tab as usize))
                    .flex_1()
                    .min_h(gpui::px(0.))
                    .overflow_y_scroll()
                    .child(panel),
            )
    }

    pub(super) fn render_service_controls(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let idle = !busy && self.service.is_none();
        card(cx, "启动设置", "改动在下次启动本机服务时生效。")
            .child(div().flex().gap_3()
                .child(div().flex_1().min_w(gpui::px(0.)).child(self.row("游戏端口", Field::GamePort, None, cx)))
                .child(div().flex_1().min_w(gpui::px(0.)).child(self.row("管理端口", Field::ManagePort, None, cx))))
            .child(self.row(
                "卫戍规程",
                Field::Regulation,
                Some(("pick-regulation", false)),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button(
                            "toggle-save-write",
                            if self.allow_save_writes {
                                "存档管理 · 可写"
                            } else {
                                "存档管理 · 只读"
                            },
                            false,
                            idle,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.tasks.busy() && this.service.is_none() {
                                this.allow_save_writes = !this.allow_save_writes;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        button(
                            "save-mode",
                            if self.maxed {
                                "存档 · 满配测试"
                            } else {
                                "存档 · 普通"
                            },
                            false,
                            idle,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.tasks.busy() && this.service.is_none() {
                                this.maxed = !this.maxed;
                                cx.notify();
                            }
                        })),
                    ),
            )
            .child(div().text_color(self.appearance.palette().muted).child("普通、满配测试各有一个共用存档，切换资源版本不会切换存档。历史活动仍使用独立存档。"))
            .child(div().flex().child(
                button("toggle-old-saves", if self.server_page.old_saves_open { "收起旧存档" } else { "迁移旧存档…" }, false, self.service.is_none())
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.server_page.old_saves_open = !ui.server_page.old_saves_open;
                        cx.notify();
                    })),
            ))
            .when(self.server_page.old_saves_open, |panel| panel.child(self.render_old_saves(idle, cx)))
    }

    fn render_old_saves(&self, idle: bool, cx: &mut Context<Self>) -> Div {
        let mut view = div().flex().flex_col().gap_2();
        if self.service.is_some() {
            return view;
        }
        let saves = match crate::service::old_saves(&self.repo, self.maxed) {
            Ok(saves) if saves.is_empty() => return view.child("没有需要迁移的旧存档。"),
            Ok(saves) => saves,
            Err(error) => return view.child(format!("无法读取旧存档列表：{error}")),
        };
        view = view
            .child("迁移旧存档")
            .child("先退出游戏并停服。只复制所选的一个存档，保留原档，不覆盖，不合并。");
        for (i, save) in saves.into_iter().enumerate() {
            let version = self
                .releases
                .iter()
                .find(|r| r.id == save.release)
                .map(|r| format!("PC {} · 资源 {}", r.client, r.assets))
                .unwrap_or_else(|| format!("资源 {}", &save.release[..12]));
            let source = if save.kind == "gpui" {
                "GPUI"
            } else {
                "旧桌面控制台"
            };
            let path = crate::path_text(&save.folder);
            let (kind, release) = (save.kind, save.release);
            view = view.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        gpui_component::button::Button::new(("copy-old-save", i))
                            .label(format!("迁移：{source} · {version}"))
                            .disabled(!idle)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.copy_old_profile(kind, &release, cx)
                            })),
                    )
                    .child(
                        div()
                            .text_color(self.appearance.palette().muted)
                            .child(path),
                    ),
            );
        }
        view
    }

    pub(crate) fn render_game_directory(&self, cx: &mut Context<Self>) -> Div {
        let input = self.value(Field::GameDir, cx);
        let idle = !self.tasks.busy();
        let (title, path) = match self.launch.inspection(&input) {
            Some(Inspection::Found(client)) => (
                format!(
                    "PC {} · {}",
                    client.version.as_deref().unwrap_or("版本未知"),
                    client.source
                ),
                Some(client.path.clone()),
            ),
            Some(Inspection::Missing(reason)) => (reason.clone(), None),
            None if matches!(self.launch.job, Some(ClientJob::Inspect)) => {
                ("正在查找游戏…".into(), None)
            }
            None => ("尚未检测游戏".into(), None),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_sm().child(title))
            .when_some(path, |d, path| {
                d.child(div().text_sm().text_color(self.appearance.palette().muted).child(path))
            })
            .child(
                div().flex().flex_wrap().gap_2()
                    .child(button("game-detect-auto", "自动检测", false, idle).on_click(
                        cx.listener(|ui, _, window, cx| {
                            ui.set_game_directory(String::new(), window, cx);
                        }),
                    ))
                    .child(button("game-directory-browse", "选择目录…", false, idle).on_click(
                        cx.listener(|ui, _, window, cx| ui.choose(Field::GameDir, true, window, cx)),
                    )),
            )
            .when(input.is_empty() && matches!(self.launch.inspection(&input), Some(Inspection::Missing(_))), |d| {
                d.children(self.launch.candidates.iter().cloned().enumerate().map(|(index, path)| {
                    div().flex().items_center().gap_2()
                        .child(div().flex_1().min_w(gpui::px(0.)).text_sm().child(path.clone()))
                        .child(
                            gpui_component::button::Button::new(("game-candidate", index))
                                .label("使用此目录")
                                .disabled(!idle)
                                .on_click(cx.listener(move |ui, _, window, cx| {
                                    ui.set_game_directory(path.clone(), window, cx);
                                }))
                        )
                }))
            })
    }

    pub(crate) fn render_client(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let has_release = self.releases.get(self.selected).is_some();
        card(
            cx,
            "客户端配置",
            "先正常退出游戏。这里可以切换下次启动的连接配置，或启停已安装桥的内置插件。",
        )
        .child(self.render_game_directory(cx))
        .when_some(
            match self.launch.inspection(&self.value(Field::GameDir, cx)) {
                Some(Inspection::Found(client)) => Some(client.bridge_status.label()),
                _ => None,
            },
            |view, bridge| view.child(div().text_sm().child(bridge)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button(
                        "client-config-private",
                        "配置本机私服",
                        false,
                        !busy && has_release,
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.client_action("configure-private", cx)),
                    ),
                )
                .child(
                    button("client-config-official", "恢复官服配置", false, !busy).on_click(
                        cx.listener(|this, _, _, cx| this.client_action("configure-official", cx)),
                    ),
                ),
        )
        .child(self.row("内置插件 ID", Field::PluginId, None, cx))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button("client-enable-plugin", "启用内置插件", false, !busy).on_click(
                        cx.listener(|this, _, _, cx| this.client_action("enable-plugin", cx)),
                    ),
                )
                .child(
                    button("client-disable-plugin", "停用内置插件", false, !busy).on_click(
                        cx.listener(|this, _, _, cx| this.client_action("disable-plugin", cx)),
                    ),
                ),
        )
        .when(!self.launch.status.is_empty(), |d| {
            d.child(self.launch.status.clone())
        })
    }
}
