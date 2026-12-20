use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    ScrollHandle, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::Input,
    menu::{DropdownMenu, PopupMenuItem},
    scroll::ScrollableElement,
};

use crate::{Desktop, Field, Page};

#[derive(IntoElement)]
struct PrimaryLabel(SharedString);

impl gpui::RenderOnce for PrimaryLabel {
    fn render(self, _: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        div().flex_none().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD)
            .text_color(gpui_component::Theme::global(cx).primary_foreground)
            .child(self.0)
    }
}

pub(crate) fn button(
    id: &'static str,
    title: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
) -> Button {
    let button = Button::new(id).compact().rounded_full().px_3()
        .border_0().disabled(!enabled);
    if primary && enabled {
        button.primary().child(PrimaryLabel(title.into()))
    } else {
        button.label(title).when(primary, |b| b.primary())
    }
}

pub(crate) fn choice(button: Button, selected: bool, cx: &gpui::App) -> Button {
    let theme = gpui_component::Theme::global(cx);
    button.ghost().border_0().rounded(px(12.)).text_color(theme.muted_foreground)
        .when(selected, |b| b.rounded_full().bg(theme.selection).text_color(theme.link)
            .font_weight(FontWeight::SEMIBOLD))
}

pub(crate) fn page_title(title: impl Into<SharedString>) -> gpui::Div {
    div().flex_none().whitespace_nowrap().text_size(px(26.)).font_weight(FontWeight::BOLD).child(title.into())
}

pub(crate) fn section_heading(p: crate::appearance::Palette, title: &'static str) -> gpui::Div {
    div().text_lg().text_color(p.text).font_weight(FontWeight::SEMIBOLD).child(title)
}

pub(crate) fn page_tabs<T: Copy + PartialEq + 'static, L: Into<SharedString>>(
    tabs: impl IntoIterator<Item = (T, &'static str, L)>,
    current: T,
    enabled: bool,
    cx: &Context<Desktop>,
    select: impl Fn(&mut Desktop, T, &mut Context<Desktop>) + Copy + 'static,
) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .min_w_0()
        .gap_1()
        .gap_y_1()
        .children(tabs.into_iter().map(|(tab, id, label)| {
            choice(button(id, label, false, enabled), tab == current, cx)
                .h(px(36.))
                .on_click(cx.listener(move |ui, _, _, cx| select(ui, tab, cx)))
        }))
}

/// Compact secondary navigation. Popup rows may scroll; the workspace never widens to fit them.
pub(crate) fn secondary_menu<T: Clone + PartialEq + 'static>(
    id: &'static str,
    label: impl Into<SharedString>,
    choices: Vec<(T, String, bool)>,
    selected: Option<T>,
    cx: &Context<Desktop>,
    apply: impl Fn(&mut Desktop, T, &mut Window, &mut Context<Desktop>) + Clone + 'static,
) -> impl IntoElement {
    let active = selected.as_ref().is_some_and(|value| choices.iter().any(|(key, _, _)| key == value));
    let label = label.into();
    let trigger = Button::new(id)
        .compact().rounded_full().px_3().border_0()
        .label(label.trim_end_matches(" ▾").to_owned())
        .when(active, |button| button.font_weight(FontWeight::SEMIBOLD));
    menu_with_trigger(trigger, choices, selected, cx, apply)
}

pub(crate) fn menu_with_trigger<T: Clone + PartialEq + 'static>(
    trigger: Button,
    choices: Vec<(T, String, bool)>,
    selected: Option<T>,
    cx: &Context<Desktop>,
    apply: impl Fn(&mut Desktop, T, &mut Window, &mut Context<Desktop>) + Clone + 'static,
) -> impl IntoElement {
    let owner = cx.weak_entity();
    trigger.dropdown_caret(true).dropdown_menu(move |menu, _, _| {
        let mut menu = menu.scrollable(true).max_h(px(255.)).max_w(px(320.));
        for (value, title, enabled) in &choices {
            let checked = selected.as_ref() == Some(value);
            let (owner, apply, value) = (owner.clone(), apply.clone(), value.clone());
            menu = menu.item(PopupMenuItem::new(title.clone()).checked(checked).disabled(!*enabled)
                .on_click(move |_, window, cx| {
                    let _ = owner.update(cx, |ui, cx| {
                        apply(ui, value.clone(), window, cx);
                        cx.notify();
                    });
                }));
        }
        menu
    })
}

/// Keep paged content in a local scrolling region; the caller puts controls beneath it.
pub(crate) fn bounded_results(id: (&'static str, usize), list: gpui::Div) -> impl IntoElement {
    div().id(id).min_w(px(0.)).child(div().max_h(px(248.))
        .flex_col().child(list.flex_none().w_full()).overflow_y_scrollbar())
}

pub(crate) fn card(
    cx: &gpui::App,
    title: impl Into<SharedString>,
    note: impl Into<SharedString>,
) -> gpui::Div {
    let theme = gpui_component::Theme::global(cx);
    let note = note.into();
    div()
        .flex()
        .flex_col()
        .min_w(px(0.))
        .gap_4()
        .p_5()
        .rounded(px(24.))
        .bg(theme.popover)
        .child(div().flex().flex_col().gap_1()
            .child(div().flex().items_center().gap_2().text_xl().font_weight(FontWeight::SEMIBOLD)
                .child(title.into()))
            .when(!note.is_empty(), |header| header.child(
                div().text_sm().text_color(theme.muted_foreground).child(note),
            )))
}
impl Desktop {
    pub(crate) fn row(
        &self,
        title: &'static str,
        f: Field,
        browse: Option<(&'static str, bool)>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        if let Some(field) = self.render_search_select(title, f, browse, cx) {
            return field;
        }
        div()
            .flex()
            .w_full()
            .min_w(px(0.))
            .flex_wrap()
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
                    .child(Input::new(self.field(f)).w_full()),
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
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Launch => "启动游戏",
            Self::History => "历史活动",
            Self::Backups => "备份与导入",
            Self::SaveLibrary => "我的存档",
            Self::Official => "官服账号",
            Self::Solve => "战斗规划",
            Self::Replay => "回放",
            Self::Planner => "基建规划",
            Self::Story => "剧情阅读",
            Self::Friends => "好友",
            Self::Client => "客户端与插件",
            Self::Server => "服务端",
            Self::Connections => "服务器列表",
            Self::Install => "游戏安装",
            Self::Appearance => "外观",
            Self::Releases => "本机资源",
            Self::Maintenance => "项目维护",
            Self::Versions => "构建版本",
        }
    }
}

impl Desktop {
    pub(crate) fn apply_appearance(
        &mut self,
        next: crate::appearance::Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.appearance = next;
        self.appearance_error = crate::appearance::save(&self.repo, next).is_err();
        next.apply(cx);
        window.refresh();
        cx.notify();
    }

    pub(crate) fn appearance_picker(&self, cx: &mut Context<Self>) -> gpui::Div {
        use crate::appearance::Appearance;
        let p = self.appearance.palette();
        let custom = matches!(self.appearance, Appearance::Custom(_));
        card(cx, "界面主题", "")
            .child(
                div().flex().flex_wrap().gap_2().children(
                    Appearance::OPTIONS
                        .into_iter()
                        .enumerate()
                        .map(|(i, (label, theme))| {
                            let active = self.appearance == theme;
                            let sample = theme.palette();
                            Button::new(("appearance", i))
                                .ghost().h(px(64.)).px_4().rounded(px(20.)).bg(sample.surface)
                                .when(active, |b| b.border_2().border_color(p.accent))
                                .child(div().flex().items_center().gap_1()
                                    .children([sample.primary, sample.secondary_container, sample.tertiary_container]
                                        .map(|color| div().size(px(16.)).rounded_full().bg(color))))
                                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(sample.text).child(label))
                                .when(active, |b| b.child(crate::game_ui::glyph("icons/check.svg", sample.accent, 18.)))
                                .on_click(cx.listener(move |ui, _, window, cx| {
                                    ui.theme_feedback = None;
                                    ui.theme_editor = false;
                                    ui.apply_appearance(theme, window, cx);
                                }))
                        }),
                ),
            )
            .child(div().flex().flex_wrap().gap_2().items_center()
                .child(button("edit-theme", if self.theme_editor { "收起配色" } else { "自定义配色" }, false, true)
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.theme_editor = !ui.theme_editor;
                        cx.notify();
                    })))
                .when(custom, |row| row.child(div().text_sm().text_color(p.accent).child("正在使用自定义配色"))))
            .when(self.theme_editor, |d| d.child(self.theme_controls(cx)))
            .when(self.appearance_error, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(p.warning)
                        .child("主题已切换，但未能保存当前选择。"),
                )
            })
    }

    fn theme_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
        use crate::appearance::{self, Appearance, CustomColors};
        let p = self.appearance.palette();
        let fields = [
            ("背景", Field::ThemeBackground),
            ("面板", Field::ThemePanel),
            ("文字", Field::ThemeText),
            ("强调", Field::ThemeAccent),
        ];
        let draft = fields.map(|(_, field)| appearance::parse_color(&self.value(field, cx)));
        let preview = match draft {
            [Some(background), Some(panel), Some(text), Some(accent)] => {
                let colors = CustomColors {
                    background,
                    panel,
                    text,
                    accent,
                };
                colors.valid().then_some(colors)
            }
            _ => None,
        };
        div().flex().flex_col().gap_3().border_t_1().border_color(p.border).pt_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(fields.into_iter().map(|(label, field)| {
                        div()
                            .w(px(130.))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(p.muted).child(label))
                            .child(Input::new(self.field(field)))
                    })),
            )
            .when_some(preview, |d, colors| {
                let t = Appearance::Custom(colors).palette();
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .bg(t.background)
                        .text_color(t.text)
                        .child(div().text_sm().child("预览"))
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .text_sm()
                                .bg(t.panel)
                                .child("面板文字"),
                        )
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .text_sm()
                                .bg(t.primary)
                                .text_color(t.on_primary)
                                .child("强调色"),
                        ),
                )
            })
            .when(preview.is_none(), |d| {
                d.child(
                    div().text_sm().text_color(p.warning).child(
                        "请输入六位十六进制颜色。文字需与背景、面板分别达到 4.5:1 的对比度。",
                    ),
                )
            })
            .child(div().flex().child(
                button("apply-custom-theme", "保存并应用", true, preview.is_some()).on_click(
                    cx.listener(move |ui, _, window, cx| {
                        let Some(colors) = preview else {
                            return;
                        };
                        match appearance::save_custom(&ui.repo, colors) {
                            Ok(()) => {
                                ui.theme_feedback = None;
                                ui.apply_appearance(Appearance::Custom(colors), window, cx);
                            }
                            Err(_) => {
                                ui.theme_feedback = Some("无法保存自定义颜色，主题未改变。".into());
                                cx.notify();
                            }
                        }
                    }),
                ),
            ))
            .when_some(self.theme_feedback.as_ref(), |d, text| {
                d.child(div().text_sm().text_color(p.warning).child(text.clone()))
            })
    }

    fn task_bar(&self, log_height: gpui::Pixels, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.appearance.palette();
        let status = &self.tasks.status;
        let label = self.tasks.origin.map(Page::title).unwrap_or("运行状态");
        div()
            .flex_none()
            .flex()
            .flex_col()
            .mx(px(self.workspace.inset())).mb_2()
            .rounded(px(20.)).bg(p.panel)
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
                            .rounded_full().px_3().py_1()
                            .bg(p.secondary_container).text_xs().font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.on_secondary_container)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .text_sm().line_clamp(2)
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
                            true,
                        ).small().ghost()
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.task_details = !ui.task_details;
                            cx.notify();
                        })),
                    ),
            )
            .when(self.task_details, |bar| {
                bar.child(
                    div()
                        .id("task-log")
                        .max_h(log_height)
                        .overflow_y_scrollbar()
                        .px_4()
                        .pb_3()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().child(status.to_owned()))
                        .children(self.tasks.lines.iter().map(|line| {
                            div()
                                .text_sm()
                                .text_color(p.muted)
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

impl Desktop {
    fn page_body(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.appearance.palette();
        if self.workspace.ledger.open { return self.render_ledger(cx); }
        if self.showing_report() && let Some(result) = self.tasks.results.get(&self.page) {
            return div().flex().flex_col().min_w_0().gap_3()
                .when_some(result.visual.as_ref(), |view, visual| view.child(visual.render(p, self.battle.step, self.workspace.content_width(), cx)))
                .child(card(cx, "执行摘要", result.status.clone())
                    .when_some(result.directory.clone(), |panel, dir| {
                        panel.child(div().flex().child(
                            button("tool-report", "打开报告目录", false, true)
                                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&dir))),
                        ))
                    })
                    .when(!result.lines.is_empty(), |panel| panel.child(
                        div().id("tool-result-lines").max_h(self.viewport_list_height(310.))
                            .overflow_y_scrollbar().flex().flex_col().gap_1()
                            .children(result.lines.iter().map(|line| div().text_sm().child(line.clone()))),
                    )));
        }
        match self.page {
            Page::Launch => self.render_launch(window, cx),
            Page::Releases => self.render_releases(cx),
            Page::Solve => self.render_solve(cx),
            Page::History => self.render_history(window, cx),
            Page::Replay => self.render_replay(cx),
            Page::Planner => self.render_planner(cx),
            Page::Story => self.render_story(cx),
            Page::Friends => self.render_friends(cx),
            Page::Maintenance | Page::Versions => {
                let nav = page_tabs(
                    [(Page::Maintenance, "build-components", "构建组件"), (Page::Versions, "manage-versions", "构建版本")],
                    self.page, true, cx, |ui, next, cx| {
                        if next != ui.page { ui.navigate(next, cx); }
                    },
                );
                let body = if self.page == Page::Maintenance {
                    self.render_maintenance(cx)
                } else {
                    self.render_versions(cx)
                };
                div().flex().flex_col().gap_3().child(nav).child(body)
            }
            Page::Backups => self.render_saves(cx),
            Page::SaveLibrary => self.render_save_library(cx),
            Page::Official => self.render_official(cx),
            Page::Client => self.render_client_workspace(cx),
            Page::Server => self.render_server(cx),
            Page::Connections => self.render_connections(cx),
            Page::Install => self.render_install_settings(cx),
            Page::Appearance => self.appearance_picker(cx),
        }
    }
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.focused(cx).is_none() {
            self.workspace_focus.focus(window);
        }
        self.flush_official_password(window, cx);
        self.workspace.measure(self.page, window);
        let p = self.appearance.palette();
        let inset = self.workspace.inset();
        let header = self.workspace_header(cx);
        let component = if self.finder.open {
            self.render_finder(cx)
        } else {
            let key = self.workspace_scroll_key();
            let scroll = self.workspace.scrolls.entry(key).or_insert_with(ScrollHandle::new).clone();
            let fill = !self.workspace.ledger.open && self.page == Page::SaveLibrary && self.inventory_workspace();
            let main = self.page_body(window, cx);
            div().relative().flex_1().min_h_0().w_full()
                .child(div().id(("workspace-page", key)).size_full().flex().flex_col()
                    .overflow_y_scroll().track_scroll(&scroll)
                    .child(div().w_full().min_w_0().flex_none().flex().flex_col().px(px(inset))
                        .pt(px(3.))
                        .pb(px(inset)).when(fill, |view| view.h_full()).child(main)))
                .vertical_scrollbar(&scroll)
        };
        let show_task = self.tasks.busy() || (self.tasks.origin == Some(self.page)
            && !self.tasks.status.is_empty()
            && (self.task_details || self.tasks.status != crate::reports::REPORT_READY));
        let body = div().flex_1().flex().flex_col().min_w_0().min_h_0()
            .child(div().flex().flex_col().items_center().flex_1().min_w_0().min_h_0()
                .child(header)
                .child(div().w_full().flex_1().min_h_0().max_w(px(self.workspace.width)).flex().flex_col()
                    .child(component)))
            .when(show_task, |ui| ui.child(self.task_bar((window.viewport_size().height * 0.28).min(px(180.)), cx)));
        div().track_focus(&self.workspace_focus)
            .capture_key_down(cx.listener(Self::workspace_keys))
            .size_full().flex().justify_center().bg(p.background).text_color(p.text)
            .child(div().size_full().max_w(px(crate::workspace::SHELL_WIDTH)).flex()
                .when(self.workspace.rail, |ui| ui.child(self.navigation(cx)))
                .child(body))
    }
}
