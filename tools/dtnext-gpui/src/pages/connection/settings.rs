use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder};
use gpui_component::Disableable;

use super::Inspection;
use crate::{
    Desktop, Field, Page,
    window::{button, card},
};

impl Desktop {
    pub(super) fn launch_settings(&self, cx: &mut Context<Self>) -> Div {
        let open = self.launch.settings_open;
        let toggle = button(
            "launch-settings",
            if open {
                "▾  收起启动设置"
            } else {
                "▸  启动设置"
            },
            false,
            true,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.launch.settings_open = !this.launch.settings_open;
            cx.notify();
        }));
        let mut settings = div().flex().flex_col().gap_3().child(toggle);
        if !open {
            return settings;
        }
        settings = settings
            .child(
                card(
                    "本机服务",
                    "启停、端口、存档选项和服务日志统一在本机服务页。",
                )
                .child(
                    button("launch-server", "打开本机服务", false, true)
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Server, cx))),
                ),
            )
            .child(
                card(
                    "游戏安装",
                    "使用自动发现的安装，或选择已有的国服 PC 客户端。",
                )
                .child(self.row(
                    "游戏目录",
                    Field::GameDir,
                    Some(("launch-pick-game", true)),
                    cx,
                ))
                .child(
                    button("launch-client-options", "打开客户端与插件配置", false, true)
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Client, cx))),
                ),
            );
        settings
    }

    pub(super) fn render_service_controls(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let idle = !busy && self.service.is_none();
        let has_release = self.releases.get(self.selected).is_some();
        card("本机服务", "端口、规程和存档选项在下次启动本机服务时生效。")
            .child(self.releases.get(self.selected).map_or_else(
                || "未准备本机资源。".to_owned(),
                |release| format!("下次启动资源：PC {} / {}", release.client, release.assets),
            ))
            .child(
                button("server-resources", "管理本机资源", false, idle)
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Releases, cx))),
            )
            .child(self.row("游戏端口", Field::GamePort, None, cx))
            .child(self.row("管理端口", Field::ManagePort, None, cx))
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
            .child(div().text_color(gpui::rgb(0x9eb3ca)).child("普通、满配测试各有一个共用存档，切换资源版本不会切换存档。历史活动仍使用独立存档。"))
            .child(self.render_old_saves(idle, cx))
            .child(
                div().flex().flex_wrap().gap_2().child(
                    button(
                        "service",
                        if self.service.is_some() {
                            "正常停服"
                        } else {
                            "仅启动本机服务"
                        },
                        true,
                        !busy
                            && (self.service.is_some() || has_release)
                            && self.service.as_ref().is_none_or(|s| !s.stopping),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.local_service(cx))),
                ),
            )
    }

    fn render_old_saves(&self, idle: bool, cx: &mut Context<Self>) -> Div {
        let mut view = div().flex().flex_col().gap_2();
        if self.service.is_some() {
            return view;
        }
        let saves = match crate::service::old_saves(&self.repo, self.maxed) {
            Ok(saves) if saves.is_empty() => return view,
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
                    .child(div().text_color(gpui::rgb(0x9eb3ca)).child(path)),
            );
        }
        view
    }

    pub(crate) fn render_client(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let has_release = self.releases.get(self.selected).is_some();
        let mut view = card(
            "客户端配置",
            "先正常退出游戏。这里可以切换下次启动的连接配置，或启停已安装桥的内置插件。",
        )
        .child(self.row(
            "游戏安装目录",
            Field::GameDir,
            Some(("pick-client-dir", true)),
            cx,
        ))
        .child(
            button("client-detect", "检测客户端、桥和插件", false, !busy)
                .on_click(cx.listener(|this, _, _, cx| this.inspect_client(cx))),
        );
        match self.launch.inspection(&self.value(Field::GameDir, cx)) {
            Some(Inspection::Found(client)) => {
                view = view.child(format!(
                    "PC {} · {} · {}",
                    client.version.as_deref().unwrap_or("版本未知"),
                    client.bridge_status.label(),
                    client.path
                ))
            }
            Some(Inspection::Missing(reason)) => view = view.child(reason.clone()),
            None => {}
        }
        view.child(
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
