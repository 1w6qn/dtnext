use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder, rgb};

use crate::{
    Desktop, Field, path_text,
    window::{MUTED, button, card},
};

impl Desktop {
    pub(crate) fn render_launch(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let has_release = self.releases.get(self.selected).is_some();
        card(
            "本机服务",
            "仅监听 127.0.0.1。使用独立 GPUI 存档目录，默认只读。",
        )
        .child(
            button(
                "toggle-save-write",
                if self.allow_save_writes {
                    "存档管理：允许写入"
                } else {
                    "存档管理：只读（默认）"
                },
                false,
                !busy && self.service.is_none(),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if this.service.is_none() {
                    this.allow_save_writes = !this.allow_save_writes;
                    cx.notify();
                }
            })),
        )
        .child(
            button(
                "old-profile",
                "复制所选版本的旧桌面存档到空档",
                false,
                !busy && self.service.is_none() && has_release,
            )
            .on_click(cx.listener(|this, _, _, cx| this.copy_old_profile(cx))),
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
                .gap_2()
                .child(
                    button(
                        "save-mode",
                        if self.maxed {
                            "存档：满配测试"
                        } else {
                            "存档：普通"
                        },
                        false,
                        self.service.is_none(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.service.is_none() {
                            this.maxed = !this.maxed;
                            cx.notify();
                        }
                    })),
                )
                .child(
                    button(
                        "service",
                        if self.service.is_some() {
                            "正常停服"
                        } else {
                            "启动本机服务"
                        },
                        true,
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.local_service(cx))),
                )
                .child(
                    button("service-log", "查看日志文件", false, self.service.is_some())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(s) = &this.service {
                                cx.reveal_path(&s.log);
                            }
                        })),
                ),
        )
        .child(div().child(self.service_status.clone()))
        .when_some(self.service.as_ref(), |d, s| {
            d.child(div().text_color(rgb(MUTED)).child(path_text(&s.work)))
        })
    }

    pub(crate) fn render_client(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let has_release = self.releases.get(self.selected).is_some();
        card(
            "客户端",
            "只切换已有配置，不替换 DLL。私服模式要求签名与版本校验；请先正常退出游戏。",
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
        )
        .child(
            div().flex().flex_wrap().gap_2().children(
                [
                    ("client-start-private", "启动私服客户端", "private", true),
                    (
                        "client-config-private",
                        "只配置私服",
                        "configure-private",
                        true,
                    ),
                    ("client-start-official", "启动官服客户端", "official", false),
                    (
                        "client-config-official",
                        "只切回官服",
                        "configure-official",
                        false,
                    ),
                ]
                .into_iter()
                .map(|(id, label, action, needs_release)| {
                    button(
                        id,
                        label,
                        false,
                        !busy && (!needs_release || has_release),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.client_action(action, cx)))
                }),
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
    }
}
