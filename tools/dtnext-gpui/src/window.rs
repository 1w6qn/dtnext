use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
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
    let button = Button::new(id).label(title).disabled(!enabled);
    if primary { button.primary() } else { button }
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
        .gap_2()
        .p_3()
        .rounded_lg()
        .bg(theme.popover)
        .border_1()
        .border_color(theme.muted)
        .child(div().text_lg().child(title.into()))
        .when(!note.is_empty(), |panel| panel.child(
            div().text_sm().text_color(theme.muted_foreground).child(note),
        ))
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
    pub(crate) fn workspace_back(&mut self, cx: &mut Context<Self>) {
        let target = self.subpage_return.unwrap_or_else(|| self.page.section());
        if target == Page::Settings && self.subpage_return.is_none() {
            self.open_maintenance_settings(cx);
        } else {
            self.navigate(target, cx);
        }
    }

    fn tools_home(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_xl().child("玩法工具"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.game_tile(
                        "tool-battle",
                        "战斗求解",
                        "game-ui/battle.svg",
                        Page::Solve,
                        cx,
                    ))
                    .child(self.game_tile(
                        "tool-replay",
                        "战斗回放",
                        "game-ui/replay.svg",
                        Page::Replay,
                        cx,
                    ))
                    .child(self.game_tile(
                        "tool-base",
                        "基建规划",
                        "game-ui/base.svg",
                        Page::Planner,
                        cx,
                    ))
                    .child(self.game_tile("tool-story", "剧情阅读", "game-ui/history.svg", Page::Story, cx))
                    .child(self.game_tile("tool-friends", "好友", "game-ui/save.svg", Page::Friends, cx)),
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
                        .max_h(log_height)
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.flush_official_password(window, cx);
        let main = match self.page {
            Page::Launch => self.render_launch(cx),
            Page::Tools => self.tools_home(cx),
            Page::Releases => self.render_releases(cx),
            Page::Solve => self.render_solve(cx),
            Page::History => self.render_history(cx),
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
        let sidebar = div()
            .id("navigation")
            .flex_none()
            .flex()
            .p_3()
            .gap_2()
            .bg(p.panel)
            .border_color(p.border)
            .when(compact, |nav| nav.flex_wrap().items_center().border_b_1().p_2().gap_1())
            .when(!compact, |nav| nav.w(px(180.)).flex_col().border_r_1().overflow_y_scroll())
            .when(!compact, |nav| nav.child(
                div()
                    .px_2()
                    .py_3()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xs().text_color(p.accent).child("桌面控制台"))
                    .child(div().whitespace_nowrap().text_lg().child("DoctorateNext")),
            ))
            .children(
                [Page::Launch, Page::SaveLibrary, Page::Official, Page::History, Page::Tools]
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
                                            .when(!compact, |label| label.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(if active {
                                                        p.accent
                                                    } else {
                                                        p.muted
                                                    })
                                                    .child(format!("{:02}", index + 1)),
                                            ))
                                            .child(page.title()),
                                    )
                                    .ghost()
                                    .justify_start()
                                    .when(!compact, |button| button.w_full())
                                    .on_click(
                                        cx.listener(move |ui, _, _, cx| {
                                            if page == Page::SaveLibrary {
                                                ui.open_save_overview(cx);
                                            } else {
                                                ui.navigate(page, cx);
                                            }
                                        }),
                                    ),
                            )
                    }),
            )
            .when(!compact, |nav| nav.child(div().flex_1().min_h(px(12.))))
            .child(
                Button::new("settings")
                    .label("设置")
                    .ghost()
                    .justify_start()
                    .when(section == Page::Settings, |b| b.primary())
                    .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Settings, cx))),
            )
            .child(
                button(
                    "quick-appearance",
                    if self.appearance.is_light() {
                        "切换深色"
                    } else {
                        "切换浅色"
                    },
                    false,
                    true,
                )
                .on_click(cx.listener(|ui, _, win, cx| {
                    use crate::appearance::Appearance;
                    let next = if ui.appearance.is_light() {
                        Appearance::DeepSea
                    } else {
                        Appearance::Daylight
                    };
                    ui.apply_appearance(next, win, cx);
                })),
            );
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
        // Fixed-height containers are for lists only. Let the whole active tab
        // keep its intrinsic height, including forms and error/help content.
        let content = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .min_w(px(0.))
            .p_4()
            .when(fill_results, |view| view.h_full())
            .when(compact, |view| view.p_3())
            .pr_5()
            .when(section != self.page, |view| {
                view.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            button(
                                "back-tools",
                                if self.subpage_return.is_none() && back_target == Page::Settings {
                                    "返回维护".into()
                                } else {
                                    format!("返回{}", back_target.title())
                                },
                                false,
                                true,
                            )
                            .on_click(cx.listener(
                                |ui, _, _, cx| ui.workspace_back(cx),
                            )),
                        )
                        .when_some(self.releases.get(self.selected)
                            .filter(|_| matches!(self.page, Page::Solve | Page::Planner | Page::Releases)), |row, r| {
                            row.child(
                                div()
                                    .min_w(px(0.))
                                    .text_sm()
                                    .text_color(self.appearance.palette().muted)
                                    .child(format!("PC {} · {}", r.client, r.assets)),
                            )
                        }),
                )
            })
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
                        .child(
                            div().relative().size_full().max_w(px(if managed { 700. } else { 800. }))
                                .child(
                                    div().id(("workspace-page", scroll_key)).size_full()
                                        .flex().flex_col().overflow_y_scroll().track_scroll(&scroll)
                                        .child(content),
                                )
                                .vertical_scrollbar(&scroll),
                        ),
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
