use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};
use gpui_component::{Disableable, button::{Button, ButtonVariants}, input::Input};

use crate::{Desktop, Field, Page};

const BG: u32 = 0x0d1523;
const PANEL: u32 = 0x142136;
pub(crate) const SURFACE: u32 = 0x1d2c43;
const TEXT: u32 = 0xe6eefb;
pub(crate) const MUTED: u32 = 0x9fb3ce;
pub(crate) const BLUE: u32 = 0x3272cc;

const NAV: [(Page, &str); 10] = [
    (Page::Launch, "00　本机服务"),
    (Page::Releases, "01　资源发布"),
    (Page::Solve, "02　战斗求解"),
    (Page::Replay, "03　回放检查"),
    (Page::Planner, "04　基建规划"),
    (Page::Inspection, "05　只读诊断"),
    (Page::History, "06　历史活动"),
    (Page::Maintenance, "07　项目维护"),
    (Page::Backups, "08　存档备份"),
    (Page::Client, "09　客户端"),
];

pub(crate) fn button(
    id: &'static str,
    title: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
) -> Button {
    let button = Button::new(id).label(title).disabled(!enabled);
    if primary { button.primary() } else { button }
}
pub(crate) fn card(title: &'static str, note: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_lg()
        .bg(rgb(PANEL))
        .child(div().text_lg().child(title))
        .child(div().text_sm().text_color(rgb(MUTED)).child(note))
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
                    .text_color(rgb(MUTED))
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

impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picked = self.releases.get(self.selected);
        let badge = picked
            .map(|r| format!("PC {}  /  {}", r.client, r.assets))
            .unwrap_or_else(|| "未选资源发布".into());
        let main = match self.page {
            Page::Launch => self.render_launch(cx),
            Page::Releases => self.render_releases(cx),
            Page::Solve => self.render_solve(cx),
            Page::History => self.render_history(cx),
            Page::Replay => self.render_replay(cx),
            Page::Planner => self.render_planner(cx),
            Page::Inspection => self.render_inspection(cx),
            Page::Maintenance => self.render_maintenance(cx),
            Page::Backups => self.render_saves(cx),
            Page::Client => self.render_client(cx),
        };
        div()
            .size_full()
            .flex()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .child(
                div()
                    .w(px(210.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .bg(rgb(PANEL))
                    .child(div().text_xl().child("DoctorateNext"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .mb_4()
                            .child("GPUI 桌面控制台"),
                    )
                    .children(NAV.into_iter().enumerate().map(|(i, (page, title))| {
                        div()
                            .id(("navigation", i))
                            .p_3()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(rgb(if page == self.page { SURFACE } else { PANEL }))
                            .child(title)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.page = page;
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .id("main")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .h_full()
                    .min_w(px(0.))
                    .overflow_y_scroll()
                    .p_5()
                    .gap_3()
                    .child(div().text_sm().text_color(rgb(MUTED)).child(badge))
                    .child(main)
                    .child(
                        card("任务状态", "后台执行；原生通关与预算内未找到分别显示。")
                            .child(div().child(self.tasks.status.clone()))
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        button(
                                            "cancel",
                                            "取消本次任务",
                                            false,
                                            self.tasks.can_cancel(),
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.tasks.cancel();
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        button(
                                            "report-folder",
                                            "打开报告目录",
                                            false,
                                            self.tasks.directory.is_some(),
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.open_report(cx)),
                                        ),
                                    ),
                            )
                            .children(
                                self.tasks
                                    .lines
                                    .iter()
                                    .cloned()
                                    .map(|line| div().text_sm().text_color(rgb(MUTED)).child(line)),
                            ),
                    ),
            )
    }
}
