use gpui::{Context, Div, ParentElement, Styled, div};

use crate::{
    Desktop, Field,
    window::{button, card},
};

impl Desktop {
    pub(crate) fn render_inspection(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let can_query = !busy && self.service.as_ref().is_some_and(|s| !s.stopping);
        let reads = [
            ("shards", "分片"),
            ("config", "脱敏配置"),
            ("activities", "活动"),
            ("pools", "寻访"),
            ("items", "物品"),
            ("capture", "抓包摘要"),
            ("players", "玩家列表"),
        ];
        let hint = if self.external_server.is_some() {
            "只读接入仅显示公开状态。请在启动该服务的窗口查询。"
        } else if self.service.as_ref().is_none_or(|s| s.stopping) {
            "请先在本窗口启动本机服务，再执行只读查询。"
        } else {
            "此处是只读查询；结果显示在当前标签。"
        };
        card(cx, "服务查询", hint)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(reads.into_iter().map(|(key, title)| {
                        button(key, title, false, can_query).on_click(
                            cx.listener(move |this, _, _, cx| this.inspect_server(key, None, cx)),
                        )
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w(gpui::px(0.)).child(self.row(
                        "玩家 UID",
                        Field::PlayerUid,
                        None,
                        cx,
                    )))
                    .child(
                        button("player-detail", "查询玩家", false, can_query).on_click(
                            cx.listener(|this, _, _, cx| {
                                let uid = this.value(Field::PlayerUid, cx);
                                this.inspect_server("player", Some(uid), cx);
                            }),
                        ),
                    ),
            )
            .child(self.row("卫戍查询", Field::RoomKey, None, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button("stronghold-first", "卫戍房间列表", false, can_query).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.inspect_server("stronghold", None, cx)
                            }),
                        ),
                    )
                    .child(
                        button(
                            "stronghold-next",
                            "下一页",
                            false,
                            can_query && self.room_cursor.is_some(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            let cursor = this.room_cursor.clone();
                            if cursor.is_some() {
                                this.inspect_server("stronghold", cursor, cx);
                            }
                        })),
                    )
                    .child(
                        button("stronghold-room", "按房间号查详情", false, can_query).on_click(
                            cx.listener(|this, _, _, cx| {
                                let key = this.value(Field::RoomKey, cx);
                                this.inspect_server("stronghold-room", Some(key), cx);
                            }),
                        ),
                    )
                    .child(
                        button("stronghold-player", "按 UID 查所在房间", false, can_query)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let key = this.value(Field::RoomKey, cx);
                                this.inspect_server("stronghold-player", Some(key), cx);
                            })),
                    ),
            )
    }
}
