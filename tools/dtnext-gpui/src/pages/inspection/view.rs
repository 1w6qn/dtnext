use gpui::{Context, Div, ParentElement, Styled, div};

use crate::{Desktop, Field, window::{button, card}};

impl Desktop {
    pub(crate) fn render_inspection(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let can_query = !busy && self.service.as_ref().is_some_and(|s| !s.stopping);
        let reads = [
            ("overview", "服务概览"),
            ("shards", "分片"),
            ("config", "脱敏配置"),
            ("activities", "活动"),
            ("pools", "寻访"),
            ("items", "物品"),
            ("capture", "抓包摘要"),
            ("players", "玩家列表"),
        ];
        card(
            "只读诊断",
            "客户端桥和插件清单不会改文件。服务查询仅限本窗口启动的实例。",
        )
        .child(self.row("游戏目录", Field::GameDir, Some(("pick-game", true)), cx))
        .child(
            button("client-read", "检测客户端／桥／配置", true, !busy)
                .on_click(cx.listener(|this, _, _, cx| this.inspect_client(cx))),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(reads.into_iter().map(|(key, title)| {
                    button(key, title, false, can_query).on_click(
                        cx.listener(move |this, _, _, cx| this.inspect(key, None, cx)),
                    )
                })),
        )
        .child(self.row("玩家 UID", Field::PlayerUid, None, cx))
        .child(
            button("player-detail", "按 UID 查玩家", false, can_query).on_click(
                cx.listener(|this, _, _, cx| {
                    let uid = this.value(Field::PlayerUid, cx);
                    this.inspect("player", Some(uid), cx);
                }),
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
                        cx.listener(|this, _, _, cx| this.inspect("stronghold", None, cx)),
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
                            this.inspect("stronghold", cursor, cx);
                        }
                    })),
                )
                .child(
                    button("stronghold-room", "按房间号查详情", false, can_query).on_click(
                        cx.listener(|this, _, _, cx| {
                            let key = this.value(Field::RoomKey, cx);
                            this.inspect("stronghold-room", Some(key), cx);
                        }),
                    ),
                )
                .child(
                    button("stronghold-player", "按 UID 查所在房间", false, can_query)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let key = this.value(Field::RoomKey, cx);
                            this.inspect("stronghold-player", Some(key), cx);
                        })),
                ),
        )
    }
}
