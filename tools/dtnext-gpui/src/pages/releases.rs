use gpui::{Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, rgb};

use crate::{
    Desktop, Field, commands::Tool,
    window::{BLUE, SURFACE, button, card},
};

impl Desktop {
    pub(crate) fn render_releases(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let has_release = self.releases.get(self.selected).is_some();
        let mut view = card(
            "本机资源",
            "通常无需手动选择，私服启动会自动匹配已安装的 PC 版本。找不到时，请选择包含 releases 子目录的资源库，不要选择游戏安装目录。手动切换只影响当前窗口。",
        )
        .child(self.row(
            "资源库目录",
            Field::ReleaseRoot,
            Some(("pick-root", true)),
            cx,
        ))
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    button("refresh", "刷新", true, !busy && self.service.is_none())
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_releases(cx))),
                )
                .child(
                    button("history", "导出历史活动", false, !busy).on_click(
                        cx.listener(|this, _, _, cx| this.run(Tool::History, cx)),
                    ),
                ),
        );
        view = view
            .child(self.row(
                "分发配置",
                Field::AssetProfile,
                Some(("pick-distribution", false)),
                cx,
            ))
            .child(
                button(
                    "asset-audit",
                    "离线检查分发",
                    false,
                    !busy && has_release,
                )
                .on_click(cx.listener(|this, _, _, cx| this.run(Tool::AssetAudit, cx))),
            );
        for (i, r) in self.releases.iter().enumerate() {
            view = view.child(
                div()
                    .id(("release", i))
                    .p_3()
                    .rounded_md()
                    .bg(rgb(if i == self.selected { BLUE } else { SURFACE }))
                    .cursor_pointer()
                    .child(format!(
                        "PC {}   ·   {}   ·   {}",
                        r.client,
                        r.assets,
                        &r.id[..8]
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_release(i, cx);
                    })),
            );
        }
        view
    }
}
