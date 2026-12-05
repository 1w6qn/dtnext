use gpui::{
    Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, rgb,
};

use super::Inspection;
use crate::{
    Desktop, Field, Page, path_text,
    window::{MUTED, SURFACE, button, card},
};

impl Desktop {
    pub(super) fn launch_releases(&self, cx: &mut Context<Self>) -> Div {
        let enabled = !self.tasks.busy() && self.service.is_none();
        let mut list = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.row(
                "资源根目录",
                Field::ReleaseRoot,
                Some(("launch-pick-resources", true)),
                cx,
            ))
            .child(
                button("launch-scan-resources", "刷新本机发布", false, enabled)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_releases(cx))),
            );
        for (i, release) in self.releases.iter().enumerate() {
            let marker = if self.selected == i { "✓  " } else { "" };
            list = list.child(
                div()
                    .id(("launch-release", i))
                    .rounded_md()
                    .p_2()
                    .bg(rgb(SURFACE))
                    .cursor_pointer()
                    .child(format!(
                        "{marker}PC {} · 资源 {} · {}",
                        release.client,
                        release.assets,
                        &release.id[..8]
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.tasks.busy() && this.service.is_none() {
                            this.select_release(i, cx);
                            this.launch.releases_open = false;
                            cx.notify();
                        }
                    })),
            );
        }
        list
    }

    pub(super) fn launch_settings(&self, cx: &mut Context<Self>) -> Div {
        let open = self.launch.settings_open;
        let busy = self.tasks.busy();
        let idle = !busy && self.service.is_none();
        let has_release = self.releases.get(self.selected).is_some();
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
        let service = card("本机服务", "端口、规程和存档选项在下次启动本机服务时生效。")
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
            .child(
                button(
                    "old-profile",
                    "复制旧桌面存档到所选版本的空档",
                    false,
                    idle && has_release,
                )
                .on_click(cx.listener(|this, _, _, cx| this.copy_old_profile(cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button(
                            "service",
                            if self.service.is_some() {
                                "正常停服"
                            } else {
                                "仅启动本机服务"
                            },
                            false,
                            !busy
                                && (self.service.is_some() || has_release)
                                && self.service.as_ref().is_none_or(|s| !s.stopping),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.local_service(cx))),
                    )
                    .child(
                        button(
                            "service-log",
                            "查看服务日志",
                            false,
                            self.service_log.is_some(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(path) = &this.service_log {
                                cx.reveal_path(path);
                            }
                        })),
                    ),
            )
            .child(self.service_status.clone())
            .when_some(self.service.as_ref(), |d, s| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child(path_text(&s.work)),
                )
            });
        settings = settings.child(service).child(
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
