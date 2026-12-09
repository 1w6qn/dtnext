use std::collections::BTreeSet;

use gpui::{Context, Div, FontWeight, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px};
use gpui_component::{Disableable, button::Button};

use super::{Activity, Category, Phase, beijing_time};
use crate::{
    Desktop, Field, Page,
    commands::Tool,
    window::{button, card, page_title, secondary_menu},
};

const PAGE_SIZE: usize = 6;

fn date(time: i64, pattern: &str) -> String {
    beijing_time(time)
        .map(|time| time.format(pattern).to_string())
        .unwrap_or_else(|| time.to_string())
}

impl Activity {
    fn kind_label(&self) -> String {
        let category = self.category().label();
        match self.is_replicate {
            Some(true) => format!("{category} · 复刻"),
            Some(false) => format!("{category} · 原版"),
            None => category.to_owned(),
        }
    }

    fn battle_dates(&self) -> String {
        format!("{} 至 {}", date(self.start, "%Y.%m.%d"), date(self.end, "%Y.%m.%d"))
    }
}

impl Desktop {
    fn activity_thumbnail(&self, row: &Activity, width: f32, height: f32) -> Div {
        let icon = match row.category() {
            Category::SideStory | Category::MiniStory | Category::MainStory => "game-ui/story.svg",
            Category::Rewards => "game-ui/gift.svg",
            Category::CoOp => "game-ui/operator.svg",
            Category::Challenge => "game-ui/battle.svg",
            Category::GameMode => "game-ui/base.svg",
            Category::Other => "game-ui/history.svg",
        };
        crate::game_ui::artwork_tile(self.activity_art(&row.id), icon, self.appearance.palette(), width, height)
    }

    fn activity_button(&self, key: (&'static str, usize), row: &Activity, dates: String, cx: &Context<Self>) -> Button {
        let p = self.appearance.palette();
        let id = row.id.clone();
        Button::new(key)
            .w_full().min_w_0().h(px(80.)).px_2().justify_start()
            .bg(p.panel).border_1().border_color(p.surface).rounded_lg()
            .tooltip(format!("{} · {}", row.name(), row.id))
            .disabled(self.tasks.busy())
            .child(
                div().flex().items_center().min_w_0().gap_3()
                    .child(self.activity_thumbnail(row, 48., 60.))
                    .child(
                        div().min_w_0().flex().flex_col().items_start()
                            .child(div().w_full().truncate().font_weight(FontWeight::SEMIBOLD).child(row.name().to_owned()))
                            .child(div().w_full().truncate().text_xs().text_color(p.muted).child(row.kind_label()))
                            .child(div().text_xs().text_color(p.muted).child(dates)),
                    ),
            )
            .on_click(cx.listener(move |ui, _, _, cx| {
                match ui.history.select(&id) {
                    Ok(()) if ui.page != Page::History => ui.navigate(Page::History, cx),
                    Ok(()) => cx.notify(),
                    Err(error) => {
                        ui.tasks.status = error.to_string();
                        cx.notify();
                    }
                }
            }))
    }

    pub(crate) fn featured_history(&self, cx: &mut Context<Self>) -> Option<Div> {
        let rows = self.history.catalog.as_ref().filter(|rows| !rows.is_empty())?;
        let mut recent: Vec<_> = rows.iter().collect();
        recent.sort_unstable_by_key(|row| (std::cmp::Reverse(row.end), &row.id));
        Some(div().flex().flex_col().gap_2()
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child("最近结束的活动"))
            .child(div().flex().flex_wrap().gap_2().children(
                recent.into_iter().take(3).enumerate().map(|(i, row)| {
                    div().flex_basis(px(180.)).flex_grow().min_w_0()
                        .child(self.activity_button(("featured-history", i), row, format!("{} 结束", date(row.end, "%Y.%m.%d")), cx))
                }),
            )))
    }

    pub(crate) fn render_history(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        if let Some(row) = self.history.activity() {
            return self.history_detail(row, cx);
        }
        let busy = self.tasks.busy();
        let p = self.appearance.palette();
        let Some(rows) = &self.history.catalog else {
            let (message, load) = match self.history_package() {
                Err(error) => (error.to_string(), false),
                Ok(_) => {
                    let message = match (busy, self.history.catalog_requested) {
                        (true, true) => "正在读取活动目录…",
                        (true, false) => "当前任务完成后将读取活动目录。",
                        _ => "尚未取得活动目录。",
                    };
                    (message.to_owned(), true)
                }
            };
            let action = if load {
                button("history-load", "读取目录", false, !busy)
                    .on_click(cx.listener(|ui, _, _, cx| ui.run(Tool::History, cx)))
            } else {
                button("history-resources", "打开本机资源", true, !busy)
                    .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Releases, cx)))
            };
            return card(cx, "历史活动", message).child(div().flex().child(action));
        };

        let search = self.value(Field::HistorySearch, cx);
        let category = self.history.category;
        let edition = self.history.edition;
        let year = self.history.year;
        let filtered = category.is_some() || edition.is_some() || year.is_some() || !search.trim().is_empty();
        let categories = std::iter::once(None).chain(Category::ALL.map(Some))
            .filter(|choice| choice.is_none() || *choice == category
                || rows.iter().any(|row| Some(row.category()) == *choice))
            .map(|choice| (choice, choice.map_or("全部类型", Category::label).to_owned(), true))
            .collect();
        let editions = [(None, "全部期次"), (Some(false), "原版"), (Some(true), "复刻")];
        let edition_title = editions.iter().find(|(value, _)| *value == edition)
            .map_or("全部期次", |(_, label)| *label);
        let years: BTreeSet<_> = rows.iter().filter_map(Activity::start_year).collect();
        let year_choices = std::iter::once((None, "全部开场年份".to_owned(), true))
            .chain(years.into_iter().rev().map(|year| (Some(year), format!("{year} 年"), true)))
            .collect();

        let filters = div().flex().flex_wrap().items_center().gap_2()
            .child(secondary_menu("history-type-menu",
                format!("{} ▾", category.map_or("全部类型", Category::label)),
                categories, Some(category), cx, |ui, value, _, _| {
                    ui.history.category = value;
                    ui.history.page = 0;
                }))
            .child(secondary_menu("history-edition-menu", format!("{edition_title} ▾"),
                editions.map(|(key, title)| (key, title.to_owned(), true)).into(), Some(edition), cx,
                |ui, value, _, _| {
                    ui.history.edition = value;
                    ui.history.page = 0;
                }))
            .child(secondary_menu("history-year-menu",
                year.map_or_else(|| "全部开场年份 ▾".to_owned(), |year| format!("{year} 年开场 ▾")),
                year_choices, Some(year), cx, |ui, value, _, _| {
                    ui.history.year = value;
                    ui.history.page = 0;
                }))
            .when(filtered, |bar| bar.child(button("history-clear-filters", "清除筛选", false, true)
                .on_click(cx.listener(|ui, _, window, cx| {
                    ui.history.category = None;
                    ui.history.edition = None;
                    ui.history.year = None;
                    ui.history.page = 0;
                    ui.search_select.close();
                    ui.history.search.update(cx, |field, cx| field.set_value("", window, cx));
                    cx.notify();
                }))));

        let matches: Vec<_> = self.history.matching_activities(&search).collect();
        let count = if filtered {
            format!("匹配 {} / {} 个期次", matches.len(), rows.len())
        } else {
            format!("共 {} 个期次", rows.len())
        };
        let view = div().w_full().min_w_0().flex().flex_col().gap_3()
            .child(div().flex().flex_wrap().items_center().justify_between().gap_2()
                .child(page_title("历史活动"))
                .child(div().text_sm().text_color(p.muted).child(count)))
            .child(div().flex().flex_col().gap_2().p_3().rounded_lg().border_1()
                .bg(p.panel).border_color(p.surface)
                .child(self.row("搜索活动", Field::HistorySearch, None, cx))
                .child(filters));
        if matches.is_empty() {
            let message = if rows.is_empty() { "所选发布没有已结束的活动。" } else { "没有符合当前搜索和筛选条件的期次。" };
            return view.child(div().py_4().text_sm().text_color(p.muted).child(message));
        }

        let pages = matches.len().div_ceil(PAGE_SIZE);
        let page = self.history.page.min(pages - 1);
        let columns = if window.viewport_size().width < px(520.) { 1 } else { 2 };
        let results = div().id(("history-results", page)).w_full().max_h(px(276.)).overflow_y_scroll()
            .child(div().grid().grid_cols(columns).w_full().gap_2().children(
                matches.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE).enumerate()
                    .map(|(i, row)| self.activity_button(("history-result", i), row, row.battle_dates(), cx)),
            ));
        view.child(results).when(pages > 1, |view| view.child(
            div().flex().items_center().justify_end().gap_3()
                .child(button("history-prev", "上一页", false, page > 0)
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.history.page = page.saturating_sub(1);
                        cx.notify();
                    })))
                .child(div().text_sm().text_color(p.muted).child(format!("第 {} / {pages} 页", page + 1)))
                .child(button("history-next", "下一页", false, page + 1 < pages)
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.history.page = (page + 1).min(pages - 1);
                        cx.notify();
                    }))),
        ))
    }

    fn history_detail(&self, row: &Activity, cx: &mut Context<Self>) -> Div {
        use gpui_component::{IconName, Selectable};

        let p = self.appearance.palette();
        let busy = self.tasks.busy();
        let has_rewards = row.reward_end > row.end;
        let verified = self.verified_history(cx).ok().map(|(_, result)| result);
        let slot = self.value(Field::HistorySlot, cx);
        let checked_slot = self
            .history
            .launch
            .as_ref()
            .filter(|plan| {
                plan.selection.slot == slot && plan.selection.standalone == self.history.standalone
            })
            .and_then(|plan| plan.verified.as_ref());
        let back = button("history-back", "返回活动目录", false, !busy)
            .on_click(cx.listener(|this, _, _, cx| {
                this.history.selected = None;
                this.history.launch = None;
                cx.notify();
            }));
        let cover = self.activity_thumbnail(row, 80., 96.);
        let heading = div().flex_1().min_w_0().flex().flex_col().gap_1()
            .child(div().text_sm().text_color(p.muted).child(row.kind_label()))
            .child(div().text_xl().font_weight(gpui::FontWeight::SEMIBOLD).child(row.name().to_owned()))
            .child(div().text_sm().text_color(p.muted).child(format!(
                "作战期　{}", row.battle_dates()
            )))
            .when(has_rewards, |d| d.child(div().text_sm().text_color(p.muted).child(format!(
                "领奖截止　{}（北京时间）", date(row.reward_end, "%Y-%m-%d %H:%M")
            ))));
        let mut view = div().w_full().max_w(px(680.)).min_w_0().flex().flex_col().gap_2()
            .child(div().flex().child(back))
            .child(div().min_w_0().flex().items_center().gap_3().p_3()
                .bg(p.panel).border_1().border_color(p.border).rounded_lg().child(cover).child(heading));
        let choice = |id: &'static str, label: &'static str, selected, enabled| {
            button(id, label, false, enabled)
                .selected(selected)
                .when(selected, |b| b.icon(IconName::Check))
        };
        let mut phases = div().flex().flex_wrap().gap_2();
        for (id, title, phase) in [
            ("history-resume", "自动续接", Phase::Resume),
            ("history-day", "指定作战日", Phase::Day),
            ("history-rewards", if has_rewards { "领奖期" } else { "无独立领奖期" }, Phase::Rewards),
        ] {
            phases = phases.child(
                choice(
                    id,
                    title,
                    self.history.phase == phase,
                    !busy && (phase != Phase::Rewards || has_rewards),
                )
                .on_click(cx.listener(move |this, _, win, cx| {
                    if phase == Phase::Day && this.history.phase != phase {
                        this.history
                            .day
                            .update(cx, |input, cx| input.set_value("1".to_owned(), win, cx));
                    }
                    this.history.phase = phase;
                    cx.notify();
                })),
            );
        }
        let mut timing = card(cx, "漫游时段", "").child(phases);
        if self.history.phase == Phase::Resume && checked_slot.is_none() {
            timing = timing.child(div().text_sm().text_color(p.muted).child(
                "已有存档从上次停留时间继续，新存档从作战首日开始。",
            ));
        }
        if self.history.phase == Phase::Day {
            let max_day =
                (row.end.saturating_sub(row.start).div_euclid(86_400) + 1).clamp(1, 366) as u32;
            let day = self
                .value(Field::HistoryDay, cx)
                .parse::<u32>()
                .unwrap_or(1)
                .clamp(1, max_day);
            let day_time = row.start.saturating_add(i64::from(day - 1) * 86_400);
            timing = timing.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        button("history-day-prev", "前一天", false, !busy && day > 1).on_click(
                            cx.listener(move |ui, _, w, cx| {
                                ui.history.day.update(cx, |input, cx| {
                                    input.set_value(day.saturating_sub(1).to_string(), w, cx)
                                });
                            }),
                        ),
                    )
                    .child(div().text_sm().child(format!(
                        "{} · 第 {day} / {max_day} 天", date(day_time, "%m月%d日")
                    )))
                    .child(
                        button("history-day-next", "后一天", false, !busy && day < max_day).on_click(
                            cx.listener(move |ui, _, w, cx| {
                                ui.history.day.update(cx, |input, cx| {
                                    input.set_value((day + 1).min(max_day).to_string(), w, cx)
                                });
                            }),
                        ),
                    )
                    .child(
                        button(
                            "history-day-last",
                            "最后一天",
                            false,
                            !busy && day < max_day,
                        )
                        .on_click(cx.listener(move |ui, _, w, cx| {
                            ui.history.day.update(cx, |input, cx| {
                                input.set_value(max_day.to_string(), w, cx)
                            });
                        })),
                    ),
            );
        }
        let mut launch = div().min_w_0().flex().flex_col().gap_2()
            .pt_2().border_t_1().border_color(p.border);
        let save_summary = match checked_slot {
            Some(result) => match result.saved_time {
                Some(time) => format!("存档槽 {slot} · 上次停留在 {}（北京时间）", date(time, "%Y-%m-%d %H:%M:%S")),
                None => format!("存档槽 {slot} · 新存档"),
            },
            None => format!("存档槽 {slot}"),
        };
        launch = launch.child(div().text_sm().text_color(p.muted).child(save_summary));
        let game_ready = self.game_directory(cx).is_some();
        let action = if let Some(result) = verified {
            let roster_ready = result.saved_time.is_some()
                || self.history.starting_roster
                || !crate::launch_value("MAINWORKDIR").is_empty()
                || self.history_roster_service().is_some();
            launch = launch.child(div().text_color(p.text).child(format!(
                "将进入 {}（北京时间）", date(result.time, "%Y-%m-%d %H:%M")
            )));
            if !game_ready {
                launch = launch.child(self.render_game_source(cx));
            }
            if !roster_ready {
                launch = launch.child(div().text_sm().text_color(p.muted).child(
                    "请从本窗口启动所选存档的本机服务，或在存档与启动设置中选择初始干员。",
                ));
            }
            let label = if self.history.phase == Phase::Resume && result.saved_time.is_some() {
                "继续活动"
            } else {
                "进入活动"
            };
            button("history-enter", label, true, !busy && game_ready && roster_ready)
                .on_click(cx.listener(|this, _, _, cx| this.enter_history(cx)))
        } else {
            button("history-check", "检查资源与存档", true, !busy)
                .on_click(cx.listener(|this, _, _, cx| this.run(Tool::HistoryCheck, cx)))
        };
        let settings = button(
            "history-options",
            if self.history.advanced { "收起设置" } else { "存档与启动设置" },
            false,
            true,
        ).on_click(cx.listener(|this, _, _, cx| {
            this.history.advanced = !this.history.advanced;
            cx.notify();
        }));
        view = view.child(timing.child(launch.child(
            div().flex().flex_wrap().gap_2().child(action).child(settings)
        )));
        if self.history.advanced {
            let mut options = card(cx, "存档与启动设置", "").child(self.row("存档槽", Field::HistorySlot, None, cx));
            if crate::launch_value("HISTORYROOT").is_empty() {
                let mut locations = div().flex().flex_wrap().items_center().gap_2()
                    .child(div().text_sm().text_color(p.muted).child("存档位置"));
                for (id, name, standalone) in [
                    ("history-root-desktop", "原桌面入口", false),
                    ("history-root-standalone", "独立历史入口", true),
                ] {
                    locations = locations.child(choice(id, name, self.history.standalone == standalone, !busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.history.standalone = standalone;
                            cx.notify();
                        })));
                }
                options = options.child(locations);
            }
            if let Ok(root) = self.history_root(self.history.standalone) {
                options = options.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(crate::path_text(&root)),
                );
            }
            if !checked_slot.is_some_and(|r| r.saved_time.is_some()) {
                let mut roster = div().flex().flex_wrap().items_center().gap_2()
                    .child(div().text_sm().text_color(p.muted).child("新槽阵容"));
                for (id, name, starting) in [
                    ("history-roster-main", "沿用主档干员名单", false),
                    ("history-roster-start", "初始干员", true),
                ] {
                    roster = roster.child(choice(id, name, self.history.starting_roster == starting, !busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.history.starting_roster = starting;
                            cx.notify();
                        })));
                }
                options = options.child(roster);
            }
            if verified.is_none() || game_ready {
                options = options.child(self.render_game_source(cx));
            }
            view = view.child(options);
        }
        view
    }
}
