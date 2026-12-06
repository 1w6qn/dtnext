use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
    input::Input,
};

use crate::{Desktop, Field, Page};

pub(crate) fn button(
    id: &'static str,
    title: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
) -> Button {
    let button = Button::new(id).label(title).disabled(!enabled);
    if primary { button.primary() } else { button }
}

pub(crate) fn card(
    cx: &gpui::App,
    title: impl Into<SharedString>,
    note: impl Into<SharedString>,
) -> gpui::Div {
    let theme = gpui_component::Theme::global(cx);
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_lg()
        .bg(theme.popover)
        .border_1()
        .border_color(theme.muted)
        .child(div().text_lg().child(title.into()))
        .child(
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(note.into()),
        )
}
impl Desktop {
    pub(crate) fn row(
        &self,
        title: &'static str,
        f: Field,
        browse: Option<(&'static str, bool)>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .w_full()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(105.))
                    .flex_shrink_0()
                    .text_sm()
                    .text_color(self.appearance.palette().muted)
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(90.))
                    .child(Input::new(self.field(f))),
            )
            .when_some(browse, |d, (id, dirs)| {
                d.child(
                    button(id, "选择…", false, true).on_click(
                        cx.listener(move |this, _, win, cx| this.choose(f, dirs, win, cx)),
                    ),
                )
            })
    }
}

impl Page {
    pub(crate) fn section(self) -> Self {
        match self {
            Self::Launch | Self::History | Self::Backups | Self::Server => self,
            _ => Self::Tools,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Launch => "开始游戏",
            Self::History => "历史活动",
            Self::Backups => "存档管理",
            Self::Tools => "工具与诊断",
            Self::Solve => "战斗求解",
            Self::Replay => "回放检查",
            Self::Planner => "基建规划",
            Self::Client => "客户端与插件",
            Self::Server => "服务端",
            Self::Releases => "本机资源",
            Self::Maintenance => "项目维护",
            Self::Versions => "构建版本",
        }
    }
}

impl Desktop {
    fn tools_home(&self, cx: &mut Context<Self>) -> gpui::Div {
        let sections: [(&str, &[(Page, &str)]); 2] = [
            (
                "玩法分析",
                &[
                    (Page::Solve, "验证关卡编队与操作时间线"),
                    (Page::Replay, "读取已有的战斗记录"),
                    (Page::Planner, "比较收益，查看下一次上线的排班"),
                ],
            ),
            (
                "运行维护",
                &[
                    (Page::Releases, "查看或更换离线内容包，检查分发配置"),
                    (Page::Client, "查看客户端状态、日志与插件"),
                    (Page::Versions, "查看、归档和切换服务器及工具构建"),
                    (Page::Maintenance, "离线构建服务和原生工具"),
                ],
            ),
        ];
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_xl().child(Page::Tools.title()))
            .children(sections.into_iter().map(|(label, tools)| {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .rounded_lg()
                    .bg(self.appearance.palette().panel)
                    .child(div().text_lg().child(label))
                    .children(tools.iter().map(|&(page, detail)| {
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(
                                Button::new(page.title())
                                    .label(page.title())
                                    .w(px(128.))
                                    .on_click(
                                        cx.listener(move |ui, _, _, cx| ui.navigate(page, cx)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(self.appearance.palette().muted)
                                    .child(detail),
                            )
                    }))
            }))
    }

    fn appearance_picker(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.appearance.palette();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .pt_3()
            .border_t_1()
            .border_color(p.border)
            .child(div().px_2().text_xs().text_color(p.muted).child("界面主题"))
            .child(
                div().flex().flex_wrap().gap_1().children(
                    crate::appearance::Appearance::OPTIONS
                        .into_iter()
                        .enumerate()
                        .map(|(i, (label, appearance))| {
                            let selected = self.appearance == appearance;
                            Button::new(("appearance", i))
                                .label(if selected {
                                    format!("✓ {label}")
                                } else {
                                    label.into()
                                })
                                .when(selected, |b| b.primary())
                                .on_click(cx.listener(move |ui, _, window, cx| {
                                    if ui.appearance == appearance && !ui.appearance_error {
                                        return;
                                    }
                                    ui.appearance = appearance;
                                    ui.appearance_error =
                                        crate::appearance::save(&ui.repo, appearance).is_err();
                                    appearance.apply(cx);
                                    window.refresh();
                                    cx.notify();
                                }))
                        }),
                ),
            )
            .when(self.appearance_error, |pane| {
                pane.child(
                    div()
                        .text_xs()
                        .text_color(p.warning)
                        .child("已切换，无法保存。可再点一次重试。"),
                )
            })
    }

    fn task_bar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let relevant = self.tasks.busy() || self.tasks.origin.is_none_or(|page| page == self.page);
        let status = if !relevant || self.tasks.status.is_empty() {
            "当前没有运行中的任务"
        } else {
            &self.tasks.status
        };
        let label = self
            .tasks
            .origin
            .filter(|_| relevant)
            .map(Page::title)
            .unwrap_or("运行状态");
        div()
            .flex_none()
            .flex()
            .flex_col()
            .bg(self.appearance.palette().panel)
            .border_t_1()
            .border_color(self.appearance.palette().border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(self.appearance.palette().muted)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .child(status.to_owned()),
                    )
                    .when(self.tasks.can_cancel(), |bar| {
                        bar.child(
                            button("cancel", "取消任务", false, true).on_click(cx.listener(
                                |ui, _, _, cx| {
                                    ui.launch.cancel_guided();
                                    ui.tasks.cancel();
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        button(
                            "task-detail",
                            if self.task_details {
                                "收起详情"
                            } else {
                                "任务详情"
                            },
                            false,
                            relevant,
                        )
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.task_details = !ui.task_details;
                            cx.notify();
                        })),
                    ),
            )
            .when(self.task_details && relevant, |bar| {
                bar.child(
                    div()
                        .id("task-log")
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .px_4()
                        .pb_3()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().child(status.to_owned()))
                        .children(self.tasks.lines.iter().map(|line| {
                            div()
                                .text_sm()
                                .text_color(self.appearance.palette().muted)
                                .child(line.clone())
                        }))
                        .when(self.tasks.directory.is_some(), |log| {
                            log.child(
                                button("report-folder", "打开本次报告目录", false, true)
                                    .on_click(cx.listener(|ui, _, _, cx| ui.open_report(cx))),
                            )
                        }),
                )
            })
    }
}

impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = match self.page {
            Page::Launch => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(self.render_launch(cx))
                .child(self.render_remote_launch(cx)),
            Page::Tools => self.tools_home(cx),
            Page::Releases => self.render_releases(cx),
            Page::Solve => self.render_solve(cx),
            Page::History => self.render_history(cx),
            Page::Replay => self.render_replay(cx),
            Page::Planner => self.render_planner(cx),
            Page::Maintenance => self.render_maintenance(cx),
            Page::Versions => self.render_versions(cx),
            Page::Backups => self.render_saves(cx),
            Page::Client => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(self.render_client_live(cx))
                .child(self.render_client(cx)),
            Page::Server => self.render_server(cx),
        };
        let section = self.page.section();
        let p = self.appearance.palette();
        let sidebar = div()
            .id("navigation")
            .w(px(180.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .p_3()
            .gap_2()
            .bg(p.panel)
            .border_r_1()
            .border_color(p.border)
            .overflow_y_scroll()
            .child(
                div()
                    .px_2()
                    .py_3()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xs().text_color(p.accent).child("桌面控制台"))
                    .child(div().whitespace_nowrap().text_lg().child("DoctorateNext")),
            )
            .children(
                [
                    Page::Launch,
                    Page::History,
                    Page::Backups,
                    Page::Server,
                    Page::Tools,
                ]
                .into_iter()
                .enumerate()
                .map(|(index, page)| {
                    let active = section == page;
                    div()
                        .rounded_md()
                        .when(active, |row| {
                            row.bg(p.selected).border_l_2().border_color(p.accent)
                        })
                        .child(
                            Button::new(page.title())
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(if active { p.accent } else { p.muted })
                                                .child(format!("{:02}", index + 1)),
                                        )
                                        .child(page.title()),
                                )
                                .ghost()
                                .justify_start()
                                .w_full()
                                .on_click(cx.listener(move |ui, _, _, cx| ui.navigate(page, cx))),
                        )
                }),
            )
            .child(div().flex_1().min_h(px(12.)))
            .child(self.appearance_picker(cx));
        let content = div()
            .id(("workspace-page", self.page as usize))
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .overflow_y_scroll()
            .when(section != self.page, |view| {
                view.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            button("back-tools", "返回工具与诊断", false, true)
                                .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Tools, cx))),
                        )
                        .when_some(self.releases.get(self.selected), |row, r| {
                            row.child(
                                div()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_sm()
                                    .text_color(self.appearance.palette().muted)
                                    .child(format!("PC {} · {}", r.client, r.assets)),
                            )
                        }),
                )
            })
            .when_some(
                self.tasks.results.get(&self.page).and_then(|r| r.visual.as_ref()),
                |view, visual| view.child(visual.render(p, cx)),
            )
            .child(main)
            .when_some(self.tasks.results.get(&self.page), |view, result| {
                view.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .p_4()
                        .rounded_lg()
                        .bg(self.appearance.palette().panel)
                        .child(div().text_lg().child("本次结果"))
                        .child(
                            div()
                                .text_sm()
                                .text_color(self.appearance.palette().muted)
                                .child(result.status.clone()),
                        )
                        .when_some(result.directory.clone(), |panel, dir| {
                            panel.child(
                                button("tool-report", "打开报告目录", false, true)
                                    .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&dir))),
                            )
                        })
                        .children(
                            result
                                .lines
                                .iter()
                                .map(|line| div().text_sm().child(line.clone())),
                        ),
                )
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(self.appearance.palette().background)
            .text_color(self.appearance.palette().text)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .child(sidebar)
                    .child(content),
            )
            .child(self.task_bar(cx))
    }
}
