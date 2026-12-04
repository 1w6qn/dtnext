use gpui::{Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, rgb};

use crate::{
    Desktop, Field, commands::Tool,
    window::{SURFACE, button, card},
};

impl Desktop {
    pub(crate) fn render_history(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let mut view = card("历史活动", "从所选发布读取目录。离线检查只读取现有槽和已缓存的清单，不下载资源、不启动游戏。")
            .child(self.row("名称或 ID", Field::HistorySearch, None, cx))
            .child(div().flex().gap_2()
                .child(button("history-load", "加载目录", true, !busy && self.history_package().is_ok())
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::History, cx))))
                .child(button("history-filter", "筛选", false, !self.history.results.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.history.filter = this.value(Field::HistorySearch, cx).to_lowercase();
                        cx.notify();
                    }))))
            .child(self.row("活动 ID", Field::HistoryActivity, None, cx))
            .child(self.row("存档槽", Field::HistorySlot, None, cx))
            .child(self.row("活动日", Field::HistoryDay, None, cx))
            .child(div().flex().flex_wrap().gap_2()
                .child(button("history-root", if self.history.standalone { "存档：独立历史入口" } else { "存档：旧桌面入口" }, false, !busy)
                    .on_click(cx.listener(|this, _, _, cx| { this.history.standalone = !this.history.standalone; cx.notify(); })))
                .child(button("history-phase", if self.history.rewards { "时段：领奖期" } else { "时段：活动进行期" }, false, !busy)
                    .on_click(cx.listener(|this, _, _, cx| { this.history.rewards = !this.history.rewards; cx.notify(); })))
                .child(button("history-check", "检查所选活动", true, !busy && self.history_package().is_ok())
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::HistoryCheck, cx)))))
            .child(self.row("游戏安装目录", Field::GameDir, Some(("pick-history-game", true)), cx))
            .child(div().flex().flex_wrap().gap_2()
                .child(button("history-roster", if self.history.starting_roster { "新槽：初始阵容" } else { "新槽：沿用主档阵容" }, false, !busy)
                    .on_click(cx.listener(|this, _, _, cx| { this.history.starting_roster = !this.history.starting_roster; cx.notify(); })))
                .child(button("history-enter", "进入已检查的历史活动", true,
                        !busy && self.verified_history(cx).is_ok())
                    .on_click(cx.listener(|this, _, _, cx| this.enter_history(cx)))));
        let matching = self.history.results.iter().filter(|(id, name)| {
            id.to_lowercase().contains(&self.history.filter)
                || name.to_lowercase().contains(&self.history.filter)
        });
        if !self.history.results.is_empty() {
            view = view.child(format!(
                "匹配 {} 项，最多显示前 20 项。",
                matching.clone().count()
            ));
        }
        for (i, (id, name)) in matching.take(20).enumerate() {
            let chosen = id.clone();
            view = view.child(
                div()
                    .id(("history-result", i))
                    .p_2()
                    .rounded_md()
                    .bg(rgb(SURFACE))
                    .cursor_pointer()
                    .child(format!("{name} · {id}"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.tasks.busy() {
                            this.history.activity.update(cx, |input, cx| {
                                input.set_value(chosen.clone(), window, cx)
                            });
                            cx.notify();
                        }
                    })),
            );
        }
        view
    }
}
