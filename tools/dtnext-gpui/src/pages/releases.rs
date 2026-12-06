use gpui::{Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder};

use crate::{
    Desktop, Field, commands::Tool,
    window::{button, card},
};

impl Desktop {
    pub(crate) fn render_releases(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let has_release = self.releases.get(self.selected).is_some();
        let mut view = card(cx, "本机资源",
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
        let has_equivalent = self.releases.iter().any(|r| r.group != r.id);
        view = view.when(has_equivalent, |view| view.child(
            button("show-equivalent-releases",
                if self.show_equivalent_releases { "收起内容相同的发布" } else { "展开同内容的发布指纹" },
                false, true,
            ).on_click(cx.listener(|ui, _, _, cx| {
                ui.show_equivalent_releases = !ui.show_equivalent_releases;
                cx.notify();
            })),
        ));
        let selected_group = self.releases.get(self.selected).map(|r| &r.group);
        for (i, r) in self.releases.iter().enumerate() {
            let same_group = selected_group == Some(&r.group);
            if !self.show_equivalent_releases &&
                ((same_group && i != self.selected) || (!same_group && r.group != r.id))
            { continue; }
            let count = self.releases.iter().filter(|x| x.group == r.group).count();
            view = view.child(
                div()
                    .id(("release", i))
                    .p_3()
                    .rounded_md()
                    .bg(if i == self.selected { self.appearance.palette().selected } else { self.appearance.palette().surface })
                    .cursor_pointer()
                    .child(format!(
                        "PC {}   ·   {}   ·   {}{}",
                        r.client,
                        r.assets,
                        &r.id[..8],
                        if count > 1 { format!("   ·   {count} 份相同内容") } else { String::new() },
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_release(i, cx);
                    })),
            );
        }
        view
    }
}
