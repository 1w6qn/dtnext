use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    ScrollHandle, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
    input::Input,
    menu::{DropdownMenu, PopupMenuItem},
    scroll::ScrollableElement,
};

use crate::{Desktop, Field, Page};

pub(crate) fn button(
    id: &'static str,
    title: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
) -> Button {
    let button = Button::new(id).label(title).rounded_sm().disabled(!enabled);
    if primary { button.primary() } else { button }
}

pub(crate) fn page_title(title: impl Into<SharedString>) -> gpui::Div {
    div().flex_none().whitespace_nowrap().text_2xl().font_weight(FontWeight::BOLD).child(title.into())
}

pub(crate) fn section_heading(p: crate::appearance::Palette, number: &'static str, title: &'static str) -> gpui::Div {
    div().flex().items_center().gap_3().font_weight(FontWeight::SEMIBOLD)
        .child(div().text_sm().text_color(p.accent).child(number))
        .child(title)
        .child(div().flex_1().h(px(1.)).bg(p.border.opacity(0.6)))
}

pub(crate) fn page_tabs<T: Copy + PartialEq + 'static, L: Into<SharedString>>(
    tabs: impl IntoIterator<Item = (T, &'static str, L)>,
    current: T,
    enabled: bool,
    cx: &Context<Desktop>,
    select: impl Fn(&mut Desktop, T, &mut Context<Desktop>) + Copy + 'static,
) -> gpui::Div {
    use gpui_component::Selectable;

    let theme = gpui_component::Theme::global(cx);
    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .min_w_0()
        .gap_1()
        .border_b_1()
        .border_color(theme.border)
        .children(tabs.into_iter().map(|(tab, id, label)| {
            let selected = tab == current;
            button(id, label, false, enabled)
                .ghost()
                .selected(selected)
                .px_3()
                .rounded_none()
                .border_0()
                .when(selected, |item| item.bg(theme.selection).text_color(theme.foreground)
                    .border_b_2().border_color(theme.ring).font_weight(FontWeight::SEMIBOLD))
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
    let owner = cx.weak_entity();
    let active = selected.as_ref().is_some_and(|value| choices.iter().any(|(key, _, _)| key == value));
    Button::new(id)
        .label(label)
        .when(active, |button| button.outline())
        .dropdown_menu(move |menu, _, _| {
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
        .gap_3()
        .p_4()
        .rounded_sm()
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border.opacity(0.55))
        .child(div().flex().flex_col().gap_1()
            .child(div().flex().items_center().gap_2().text_lg().font_weight(FontWeight::SEMIBOLD)
                .child(div().w(px(3.)).h(px(16.)).flex_none().bg(theme.ring))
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
    pub(crate) fn section(self) -> Self {
        match self {
            Self::Launch | Self::History | Self::Settings | Self::SaveLibrary | Self::Official => {
                self
            }
            Self::Backups
            | Self::Server
            | Self::Releases
            | Self::Maintenance
            | Self::Client
            | Self::Versions => Self::Settings,
            _ => Self::Tools,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Launch => "开始游戏",
            Self::History => "历史活动",
            Self::Backups => "备份与导入",
            Self::SaveLibrary => "存档",
            Self::Official => "官服账号",
            Self::Tools => "玩法工具",
            Self::Solve => "战斗求解",
            Self::Replay => "回放检查",
            Self::Planner => "基建规划",
            Self::Story => "剧情阅读",
            Self::Friends => "好友",
            Self::Client => "客户端与插件",
            Self::Server => "服务端",
            Self::Settings => "设置",
            Self::Releases => "本机资源",
            Self::Maintenance => "项目维护",
            Self::Versions => "构建版本",
        }
    }
}

impl Desktop {
    fn open_section(&mut self, page: Page, cx: &mut Context<Self>) {
        if page == Page::SaveLibrary {
            self.open_save_overview(cx);
        } else {
            self.navigate(page, cx);
        }
    }

    fn navigation(&self, active: Page, width: gpui::Pixels, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        use crate::game_ui::glyph;

        let p = self.appearance.palette();
        let compact = width < px(770.);
        let sections = if self.management_only {
            [
                (Page::Releases, "game-ui/base.svg"),
                (Page::Server, "game-ui/play.svg"),
                (Page::SaveLibrary, "game-ui/save.svg"),
                (Page::Backups, "game-ui/history.svg"),
                (Page::Planner, "game-ui/tools.svg"),
            ]
        } else {
            [
                (Page::Launch, "game-ui/play.svg"),
                (Page::SaveLibrary, "game-ui/save.svg"),
                (Page::Official, "game-ui/operator.svg"),
                (Page::History, "game-ui/history.svg"),
                (Page::Tools, "game-ui/tools.svg"),
            ]
        };
        let nav_item = |page: Page, icon| {
            let selected = active == page;
            let color = if selected { p.accent } else { p.text };
            Button::new(page.title()).ghost().rounded_sm()
                .when(compact, |item| item.px_2().h(px(36.)))
                .when(!compact, |item| item.w_full().h(px(48.)).justify_start().px_3())
                .when(selected, |item| item.bg(p.selected)
                    .when(compact, |item| item.border_b_2())
                    .when(!compact, |item| item.border_l_4())
                    .border_color(p.accent))
                .child(div().flex().items_center().gap_3().text_color(color)
                    .when(!compact, |row| row.child(glyph(icon, if selected { color } else { p.muted }, 21.)))
                    .child(div().when(selected, |label| label.font_weight(FontWeight::SEMIBOLD)).child(page.title())))
                .on_click(cx.listener(move |ui, _, _, cx| ui.open_section(page, cx)))
        };
        let theme_action = if self.appearance.is_light() { "切换深色" } else { "切换浅色" };
        let theme = Button::new("quick-appearance").ghost().compact().tooltip(theme_action)
            .when(!compact, |button| button.w_full().justify_start().px_3())
            .child(glyph("game-ui/appearance.svg", p.muted, 19.))
            .when(!compact, |button| button.child(div().text_sm().text_color(p.muted).child(theme_action)))
            .on_click(cx.listener(|ui, _, win, cx| {
                use crate::appearance::Appearance;
                let next = if ui.appearance.is_light() { Appearance::DeepSea } else { Appearance::Daylight };
                ui.apply_appearance(next, win, cx);
            }));

        let nav = div().id("navigation").flex_none().flex().gap_1().bg(p.panel).border_color(p.surface);
        nav.when(compact, |nav| nav.flex_wrap().items_center().px_2().py_1().border_b_1())
            .when(!compact, |nav| nav.w(px(196.)).flex_col().p_3().border_r_1().overflow_y_scroll()
                .child(div().flex().items_center().gap_2().px_1().pt_2().pb_5().mb_3()
                    .border_b_1().border_color(p.border.opacity(0.55))
                    .child(div().size(px(34.)).flex_none().flex().items_center().justify_center()
                        .rounded_sm().bg(p.primary).child(glyph("game-ui/brand.svg", p.on_primary, 26.)))
                    .child(div().flex().flex_col()
                        .child(div().text_base().font_weight(FontWeight::BOLD).child("DoctorateNext"))
                        .child(div().text_xs().text_color(p.muted)
                            .child(if self.management_only { "服务管理" } else { "游戏启动器" })))))
            .children(sections.map(|(page, icon)| nav_item(page, icon)))
            .when(!compact, |nav| nav.child(div().flex_1().min_h(px(16.)).mb_1()
                .border_b_1().border_color(p.surface)))
            .when(!self.management_only, |nav| nav.child(nav_item(Page::Settings, "game-ui/settings.svg")))
            .when(compact, |nav| nav.child(div().flex_1()))
            .child(theme)
    }

    pub(crate) fn workspace_back(&mut self, cx: &mut Context<Self>) {
        let target = self.subpage_return.unwrap_or_else(|| self.page.section());
        if target == Page::Settings && self.subpage_return.is_none() {
            self.open_maintenance_settings(cx);
        } else {
            self.navigate(target, cx);
        }
    }

    fn workspace_back_bar(&self, target: Page, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.appearance.palette();
        let parent = if self.subpage_return.is_none() && target == Page::Settings {
            "维护"
        } else {
            target.title()
        };
        div().flex().flex_none().items_center().gap_2().px_3().py_2()
            .border_b_1().border_color(p.surface)
            .child(Button::new("back-tools").ghost().compact().tooltip(format!("返回{parent}"))
                .child(crate::game_ui::glyph("game-ui/back.svg", p.accent, 16.))
                .child(div().text_sm().text_color(p.accent).child(parent))
                .on_click(cx.listener(|ui, _, _, cx| ui.workspace_back(cx))))
            .child(div().w(px(1.)).h(px(14.)).bg(p.border))
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(self.page.title()))
            .when(matches!(self.page, Page::Solve | Page::Planner | Page::Releases), |row| {
                row.when_some(self.releases.get(self.selected), |row, release| {
                    row.child(div().flex_1().min_w_0().truncate().text_right().text_xs()
                        .text_color(p.muted).child(format!("PC {} · {}", release.client, release.assets)))
                })
            })
    }

    fn tools_home(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let p = self.appearance.palette();
        let width = window.viewport_size().width;
        let columns = if width < px(540.) { 1 } else if width < px(1040.) { 2 } else { 3 };
        let heading = |number, title| section_heading(p, number, title);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(page_title("玩法工具"))
            .child(heading("01", "战斗分析"))
            .child(
                div().grid().grid_cols(std::cmp::min(columns, 2)).gap_3().children([
                    ("tool-battle", "战斗求解", "选关并配置演习任务", "game-ui/battle.svg", Page::Solve),
                    ("tool-replay", "回放检查", "检查代理录像", "game-ui/replay.svg", Page::Replay),
                ].map(|(id, label, hint, icon, page)| self.game_tile(id, label, hint, icon, page, cx))),
            )
            .child(heading("02", "日常与社交").mt_2())
            .child(
                div().grid().grid_cols(columns).gap_3().children([
                    ("tool-base", "基建规划", "比较排班方案与收益", "game-ui/base.svg", Page::Planner),
                    ("tool-story", "剧情阅读", "搜索并阅读本机剧情", "game-ui/story.svg", Page::Story),
                    ("tool-friends", "好友", "查看本机服好友与申请", "game-ui/friends.svg", Page::Friends),
                ].map(|(id, label, hint, icon, page)| self.game_tile(id, label, hint, icon, page, cx))),
            )
    }

    fn apply_appearance(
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
        card(cx, "界面主题", "可使用预设，也可保存一套自定义颜色。")
            .child(
                div().flex().flex_wrap().gap_2().children(
                    Appearance::OPTIONS
                        .into_iter()
                        .enumerate()
                        .map(|(i, (label, theme))| {
                            let active = self.appearance == theme;
                            Button::new(("appearance", i))
                                .label(if active {
                                    format!("✓ {label}")
                                } else {
                                    label.into()
                                })
                                .when(active, |b| b.primary())
                                .on_click(cx.listener(move |ui, _, window, cx| {
                                    ui.theme_feedback = None;
                                    ui.apply_appearance(theme, window, cx);
                                }))
                        }),
                ),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(p.border)
                    .pt_3()
                    .text_sm()
                    .child(if matches!(self.appearance, Appearance::Custom(_)) {
                        "自定义 · 当前使用"
                    } else {
                        "自定义"
                    }),
            )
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
            .when(self.appearance_error, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(p.warning)
                        .child("主题已切换，但未能保存当前选择。"),
                )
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
            .bg(p.panel)
            .border_t_1()
            .border_color(p.border)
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
                            .rounded_md().px_2().py_1()
                            .bg(p.surface).text_xs().font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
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
                        )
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

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.focused(cx).is_none() {
            self.workspace_focus.focus(window);
        }
        self.flush_official_password(window, cx);
        let main = match self.page {
            Page::Launch => self.render_launch(window, cx),
            Page::Tools => self.tools_home(window, cx),
            Page::Releases => self.render_releases(cx),
            Page::Solve => self.render_solve(cx),
            Page::History => self.render_history(window, cx),
            Page::Replay => self.render_replay(cx),
            Page::Planner => self.render_planner(cx),
            Page::Story => self.render_story(cx),
            Page::Friends => self.render_friends(cx),
            Page::Maintenance => self.render_maintenance(cx),
            Page::Versions => self.render_versions(cx),
            Page::Backups => self.render_saves(cx),
            Page::SaveLibrary => self.render_save_library(cx),
            Page::Official => self.render_official(cx),
            Page::Client => self.render_client_workspace(cx),
            Page::Server => self.render_server(cx),
            Page::Settings => self.render_settings(cx),
        };
        let fill_results = self.page == Page::SaveLibrary && self.inventory_workspace();
        let section = self.page.section();
        let back_target = self.subpage_return.unwrap_or(section);
        let viewport = window.viewport_size();
        let compact = viewport.width < px(770.);
        let p = self.appearance.palette();
        let active = if self.management_only { self.page } else { back_target.section() };
        let sidebar = self.navigation(active, viewport.width, cx);
        let managed = matches!(
            self.page,
            Page::Server | Page::Backups | Page::SaveLibrary | Page::Releases | Page::Settings
        );
        let subsection = match self.page {
            Page::SaveLibrary => self.save_workspace_section(),
            Page::Official => self.official.workspace_section(),
            Page::Client => self.client_panel as usize,
            Page::Settings => self.settings_tab as usize,
            Page::Solve => self.solve_import as usize,
            Page::Replay => self.replay_import as usize,
            _ => 0,
        };
        let scroll_key = 16 * self.page as usize + subsection;
        let show_result = !((self.page == Page::Solve && self.solve_import)
            || (self.page == Page::Replay && self.replay_import));
        let scroll = window.use_keyed_state(("workspace-scroll", scroll_key), cx, |_, _| ScrollHandle::new())
            .read(cx).clone();
        let workspace_width = match self.page {
            Page::Launch | Page::History | Page::Tools | Page::SaveLibrary => 1000.,
            _ => 760.,
        };
        let content = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .min_w(px(0.))
            .p_5()
            .when(fill_results, |view| view.h_full())
            .when(compact, |view| view.p_3())
            .pr_5()
            .when_some(
                self.tasks
                    .results
                    .get(&self.page)
                    .and_then(|r| r.visual.as_ref()).filter(|_| show_result),
                |view, visual| view.child(visual.render(p, cx)),
            )
            .child(main)
            .when_some(
                self.tasks.results.get(&self.page).filter(|_| !managed && show_result),
                |view, result| {
                    view.child(
                        card(cx, "本次结果", result.status.clone())
                            .when_some(result.directory.clone(), |panel, dir| {
                                panel.child(
                                    button("tool-report", "打开报告目录", false, true).on_click(
                                        cx.listener(move |_, _, _, cx| cx.reveal_path(&dir)),
                                    ),
                                )
                            })
                            .child(
                                div()
                                    .id("tool-result-lines")
                                    .max_h(px(210.))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .children(
                                        result
                                            .lines
                                            .iter()
                                            .map(|line| div().text_sm().child(line.clone())),
                                    ),
                            ),
                    )
                },
            );
        div()
            .track_focus(&self.workspace_focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(self.appearance.palette().background)
            .text_color(self.appearance.palette().text)
            .child(
                div().flex().flex_1().min_h(px(0.))
                    .when(compact, |body| body.flex_col())
                    .child(sidebar).child(
                    div()
                        .flex()
                        .justify_center()
                        .flex_1()
                        .min_w(px(0.))
                        .min_h(px(0.))
                        .child(div().size_full().max_w(px(workspace_width)).flex().flex_col()
                            .when(!self.management_only && section != self.page, |view| view.child(self.workspace_back_bar(back_target, cx)))
                            .child(div().relative().flex_1().min_h_0().w_full()
                                .child(
                                    div().id(("workspace-page", scroll_key)).size_full()
                                        .flex().flex_col().overflow_y_scroll().track_scroll(&scroll)
                                        .child(content),
                                )
                                .vertical_scrollbar(&scroll))),
                ),
            )
            .when(
                self.tasks.busy() || (self.tasks.origin == Some(self.page)
                    && !self.tasks.status.is_empty()
                    && (self.task_details || self.tasks.status != crate::reports::REPORT_READY)),
                |ui| ui.child(self.task_bar((viewport.height * 0.28).min(px(180.)), cx)),
            )
    }
}
