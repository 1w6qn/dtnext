use gpui::{Context, Div, ParentElement, Styled, div};

use crate::{Desktop, Field, backend, commands::Tool, window::{button, card}};

impl Desktop {
    pub(crate) fn render_solve(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        card(
            "原生战斗求解",
            "只用同版本原版 Worker 验证；不启动游戏、不修改存档。",
        )
        .child(self.row("关卡编号", Field::Stage, None, cx))
        .child(self.row(
            "存档 / 名单",
            Field::Roster,
            Some(("pick-roster", false)),
            cx,
        ))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1().child(self.row(
                    "LevelData",
                    Field::Levels,
                    Some(("pick-levels", true)),
                    cx,
                )))
                .child(button("pick-map", "JSON…", false, true).on_click(
                    cx.listener(|this, _, win, cx| this.choose(Field::Levels, false, win, cx)),
                )),
        )
        .child(self.row(
            "原生 Worker",
            Field::Worker,
            Some(("pick-worker", true)),
            cx,
        ))
        .child(self.row("临时目录", Field::Scratch, Some(("pick-scratch", true)), cx))
        .child(
            div()
                .flex()
                .gap_4()
                .child(
                    div()
                        .flex_1()
                        .child(self.row("候选上限", Field::Budget, None, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .child(self.row("随机种子", Field::Seed, None, cx)),
                ),
        )
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    button(
                        "goal",
                        if self.perfect {
                            "目标：满血三星零漏怪"
                        } else {
                            "目标：任意通关"
                        },
                        false,
                        !busy,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.tasks.busy() {
                            this.perfect = !this.perfect;
                            cx.notify();
                        }
                    })),
                )
                .child(
                    button("solve", "开始求解", true, !busy)
                        .on_click(cx.listener(|this, _, _, cx| this.run(Tool::Solve, cx))),
                ),
        )
    }

    pub(crate) fn render_replay(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        card(
            "战斗回放检查",
            "读取已经生成的 Journal 或原生结果，不重放、不提交结算。",
        )
        .child(self.row("JSON 文件", Field::Replay, Some(("pick-replay", false)), cx))
        .child(
            button("replay", "读取并分析", true, !busy)
                .on_click(cx.listener(|this, _, _, cx| this.replay(cx))),
        )
    }

    pub(crate) fn render_planner(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        card("离线基建规划", "用所选发布和存档快照规划，不写回存档。")
            .child(self.row("存档快照", Field::Save, Some(("pick-save", false)), cx))
            .child(self.row("可选配置", Field::Plan, Some(("pick-plan", false)), cx))
            .child(
                button("plan", "运行规划", true, !busy)
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::Plan, cx))),
            )
    }

    pub(crate) fn render_maintenance(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        card(
            "项目维护",
            "只从本地缓存构建，不启动或部署服务。日志保存在本次报告目录。",
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button(
                        "build-tools",
                        "构建服务与基建规划器",
                        true,
                        !busy && self.service.is_none(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::BuildTools, cx))),
                )
                .child(
                    button(
                        "build-solver",
                        "构建战斗求解器",
                        false,
                        !busy && self.service.is_none(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::BuildSolver, cx))),
                )
                .child(button("reveal-lua", "插件源码目录", false, true).on_click(
                    cx.listener(|this, _, _, cx| {
                        cx.reveal_path(&this.repo.join("tools/il2cpp-bridge/lua"))
                    }),
                )),
        )
        .child(self.row(
            "游戏目录",
            Field::GameDir,
            Some(("pick-maint-game", true)),
            cx,
        ))
        .child(
            button("reveal-game", "打开所选游戏目录", false, true).on_click(cx.listener(
                |this, _, _, cx| {
                    match backend::local(&this.value(Field::GameDir, cx)) {
                        Ok(path) if path.is_dir() => cx.reveal_path(&path),
                        _ => this.tasks.status = "请选择已存在的非 C 盘游戏目录。".into(),
                    }
                    cx.notify();
                },
            )),
        )
    }
}
