use std::collections::BTreeSet;

use gpui::{Context, Div, FontWeight, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px};
use gpui_component::{Disableable, button::{Button, ButtonVariants}, input::Input};

use super::{Activity, Category, Phase, beijing_time};
use super::state::{Catalog, Readiness};
use super::slots::SavedSlots;
use crate::{
    Desktop, Field, Page, launch_value,
    commands::Tool,
    game_ui::glyph,
    window::{bounded_results, button, card, page_tabs, page_title, secondary_menu},
};

const PAGE_SIZE: usize = 6;
const ACTIVITY_HEIGHT: f32 = 104.;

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
        let generation = self.history.catalog_generation;
        let id = row.id.clone();
        let state = self.history.cache.state(&row.id);
        let (bg, text) = match state {
            Readiness::Cached => (p.secondary_container, p.on_secondary_container),
            Readiness::Unknown => (p.surface, p.muted),
            Readiness::RewardsOnly => (p.tertiary_container, p.on_tertiary_container),
            Readiness::Missing => (p.surface, p.warning),
        };
        Button::new(key).ghost()
            .w_full().min_w_0().h(px(ACTIVITY_HEIGHT)).px_3().justify_start()
            .bg(p.panel).rounded(px(20.))
            .tooltip(format!("{} · {} · {} · {} · {dates}", row.name(), row.id, row.kind_label(), state.label()))
            .disabled(self.tasks.busy() || self.history.cache.checking)
            .child(
                div().w_full().flex().items_center().min_w_0().gap_3()
                    .child(self.activity_thumbnail(row, 64., 80.).rounded(px(14.)))
                    .child(
                        div().min_w_0().flex_1().flex().flex_col().items_start().gap_1()
                            .child(div().w_full().truncate().font_weight(FontWeight::SEMIBOLD).child(row.name().to_owned()))
                            .child(div().w_full().truncate().text_xs().text_color(p.muted)
                                .child(format!("{dates} · {}", row.kind_label())))
                            .when(!matches!(state, Readiness::Unknown), |d| d.child(
                                div().rounded_full().px_2().py_1().text_xs()
                                    .bg(bg).text_color(text).child(state.label()))),
                    ),
            )
            .on_click(cx.listener(move |ui, _, _, cx| {
                if ui.tasks.busy() { return; }
                match ui.history.select_activity(generation, &id) {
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
        let rows = self.history.catalog.rows().filter(|rows| !rows.is_empty())?;
        let columns = self.workspace.columns(232., 3);
        let cap = usize::from(columns);
        let mut recent: Vec<&Activity> = Vec::with_capacity(cap + 1);
        for item in rows {
            let at = recent.partition_point(|r| (std::cmp::Reverse(r.end), &r.id) < (std::cmp::Reverse(item.end), &item.id));
            if at < cap {
                recent.insert(at, item);
                recent.truncate(cap);
            }
        }
        Some(div().flex().flex_col().gap_3()
            .child(crate::window::section_heading(self.appearance.palette(), "最近结束的活动"))
            .child(div().grid().grid_cols(columns).gap_2().children(
                recent.into_iter().enumerate().map(|(i, row)| {
                    div().flex_basis(px(208.)).flex_grow().min_w_0()
                        .child(self.activity_button(("featured-history", i), row, format!("{} 结束", date(row.end, "%Y.%m.%d")), cx))
                }),
            )))
    }

    pub(crate) fn history_workspace_section(&self) -> usize {
        (self.history.activity().is_some() as usize) * 2 + self.history.saved.is_some() as usize
    }

    pub(crate) fn history_return_label(&self) -> Option<&'static str> {
        self.history.activity()?;
        Some(if self.history.restored_slot().is_some() { "已有存档" } else { "活动目录" })
    }

    pub(crate) fn back_to_history(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() { return; }
        self.history.selected = None;
        self.history.slot_generation += 1;
        if let Some(saved) = &mut self.history.saved { saved.opened = None; }
        self.history.flow.clear();
        cx.notify();
    }

    pub(crate) fn render_history(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        if let Some(row) = self.history.activity() {
            return self.history_detail(row, cx);
        }
        let tabs = page_tabs(
            [(false, "history-catalog", "活动目录"), (true, "history-saves", "已有存档")],
            self.history.saved.is_some(),
            !self.tasks.busy() && !self.history.saved.as_ref().is_some_and(|s| s.loading),
            cx, |ui, saved, cx| {
                if saved {
                    ui.load_history_slots(cx);
                } else {
                    ui.history.slot_generation += 1;
                    ui.history.saved = None;
                    ui.history.flow.clear();
                    cx.notify();
                }
            },
        );
        let page = match &self.history.saved {
            Some(saved) => self.history_slots(saved, cx),
            None => self.history_catalog(window, cx),
        };
        div().flex().flex_col().min_w_0().gap_3().child(tabs).child(page)
    }

    fn history_slots(&self, saved: &SavedSlots, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let enabled = !self.tasks.busy() && !saved.loading;
        let mut view = div().flex().flex_col().gap_3().w_full().min_w_0()
            .child(div().flex().flex_wrap().items_center().justify_between().gap_2()
                .child(page_title("历史存档"))
                .child(button("history-refresh-slots", "刷新存档与原包", false, enabled)
                    .on_click(cx.listener(|ui, _, _, cx| ui.load_history_slots(cx)))));
        if saved.loading || saved.needs_refresh {
            let action = if saved.rows.is_empty() { "正在查找历史存档…" } else { "正在核对原包和活动期次…" };
            return view.child(div().text_sm().child(action));
        }
        if let Some(error) = &saved.error {
            view = view.child(div().text_sm().child(error.clone()));
        }
        if saved.rows.is_empty() {
            let source = if launch_value("HISTORYROOT").is_empty() {
                "原桌面入口和独立历史入口"
            } else {
                "指定的历史存档目录"
            };
            return view.child(div().text_sm().text_color(p.muted).child(format!("{source}中未发现历史存档。")));
        }
        let missing = saved.rows.iter().any(|slot| slot.package.is_none());
        if missing {
            view = view.child(div().flex().flex_wrap().gap_2().items_center()
                .child(div().text_sm().child("部分存档缺少原包。补回对应内容包后刷新，或打开原资源库。"))
                .child(button("history-find-original", "打开本机资源", false, enabled)
                    .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Releases, cx)))));
        }
        let rows = div().flex().flex_col().gap_1().rounded(px(20.)).overflow_hidden()
            .children(saved.rows.iter().enumerate().map(|(i, slot)| {
            let slot = slot.clone();
            let time = match &slot.time {
                Ok(time) => format!("上次停留在 {}（北京时间）", date(*time, "%Y-%m-%d %H:%M:%S")),
                Err(reason) => reason.clone(),
            };
            let label = slot.package.as_ref().map_or("缺少原包", |pkg| pkg.label.as_str());
            let can_select = enabled && slot.package.is_some() && slot.time.is_ok();
            div().min_w_0().flex().flex_wrap().items_center().gap_2().p_4()
                .rounded(px(6.)).bg(p.panel)
                .child(div().min_w_0().flex_grow().flex().flex_col().gap_1()
                    .child(div().truncate().font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{} · {} · 槽 {}", slot.source(), slot.activity, slot.name)))
                    .child(div().text_sm().text_color(p.muted).child(time))
                    .child(div().text_sm().child(format!("{label} · {}…", &slot.hash[..12]))))
                .child(Button::new(("history-restore", i)).rounded_full().label("选回原包")
                    .tooltip(format!("内容哈希 {} · {} · {}", slot.hash, slot.activity, slot.name))
                    .disabled(!can_select)
                    .on_click(cx.listener(move |ui, _, _, cx| ui.open_history_slot(slot.clone(), cx))))
        }));
        view.child(bounded_results(("history-saved-slots", 0), rows))
    }

    fn history_catalog(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let Some(rows) = self.history.catalog.rows() else {
            if self.history.catalog_loading() {
                return card(cx, "历史活动", "正在读取活动目录…");
            }
            if let Some(error) = self.release().err().filter(|_| launch_value("PACKAGE").is_empty()) {
                return card(cx, "历史活动", error.to_string()).child(
                    div().flex().child(button("history-resources", "打开本机资源", true, !self.tasks.busy())
                        .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Releases, cx)))),
                );
            }

            let (message, label) = if let Catalog::Failed(error) = &self.history.catalog {
                (error.as_str(), "重试")
            } else {
                ("尚未取得活动目录。", "读取目录")
            };
            let action = button("history-load", label, true, true)
                .on_click(cx.listener(|ui, _, _, cx| ui.load_history_catalog(cx)));
            return card(cx, "历史活动", message.to_owned()).child(div().flex().child(action));
        };

        let search = self.history.search.read(cx).value();
        let category = self.history.category;
        let edition = self.history.edition;
        let year = self.history.year;
        let cache_filter = self.history.cache.filter;
        let filtered = cache_filter.is_some() || category.is_some() || edition.is_some() || year.is_some() || !search.trim().is_empty();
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
            .child(secondary_menu("history-cache-menu",
                cache_filter.map_or("全部预检结果", Readiness::label),
                [None, Some(Readiness::Cached), Some(Readiness::Unknown), Some(Readiness::RewardsOnly), Some(Readiness::Missing)]
                    .map(|key| (key, key.map_or("全部预检结果", Readiness::label).to_owned(), true)).into(),
                Some(cache_filter), cx, |ui, value, _, _| {
                    ui.history.cache.filter = value;
                    ui.history.page = 0;
                }));
        let active = [
            category.map(|kind| kind.label().to_owned()),
            edition.map(|_| edition_title.to_owned()),
            year.map(|y| format!("{y} 年")),
            cache_filter.map(|state| state.label().to_owned()),
        ].into_iter().flatten().collect::<Vec<_>>();
        let toolbar = div().flex().flex_wrap().items_center().gap_2()
            .child(button("history-filter-toggle", if self.history.show_filters {
                "收起筛选"
            } else { "筛选" }, false, true).on_click(cx.listener(|ui, _, _, cx| {
                ui.history.show_filters = !ui.history.show_filters;
                cx.notify();
            })))
            .when(!active.is_empty(), |bar| bar.child(button("history-clear-filters", "清除筛选", false, true)
                .on_click(cx.listener(|ui, _, _, cx| {
                    ui.history.category = None;
                    ui.history.edition = None;
                    ui.history.year = None;
                    ui.history.cache.filter = None;
                    ui.history.page = 0;
                    cx.notify();
                }))));

        let matches: Vec<_> = self.history.matching_activities(&search).collect();
        let pages = matches.len().div_ceil(PAGE_SIZE).max(1);
        let page = self.history.page.min(pages - 1);
        let ids = matches.iter().skip(page * PAGE_SIZE).take(PAGE_SIZE)
            .map(|row| row.id.clone()).collect::<Vec<_>>();
        let cache = &self.history.cache;
        let check = button("history-card-check",
            if cache.checking { "正在检查本页…" } else { "检查本页缓存" },
            false, !cache.checking && !ids.is_empty() && !self.tasks.busy())
            .on_click(cx.listener(move |ui, _, _, cx| ui.check_history_cards(&ids, cx)));
        let count = if filtered {
            format!("匹配 {} / {} 个期次", matches.len(), rows.len())
        } else {
            format!("共 {} 个期次", rows.len())
        };
        let view = div().w_full().min_w_0().flex().flex_col().gap_3()
            .child(div().flex().flex_col().gap_2().p_3().rounded(px(20.)).bg(p.panel)
                .child(div().flex().flex_wrap().items_center().gap_2()
                    .child(div().flex_1().min_w(px(220.)).child(
                        Input::new(&self.history.search).w_full().cleanable(true)
                            .prefix(glyph("icons/search.svg", p.muted, 17.))))
                    .child(toolbar))
                .when(self.history.show_filters, |panel| panel.child(filters))
                .when(!self.history.show_filters && !active.is_empty(), |panel| {
                    panel.child(div().text_sm().text_color(p.muted).child(active.join(" · ")))
                })
                .when(!cache.entries.is_empty() || cache_filter.is_some(), |panel| panel.child(
                    div().text_xs().text_color(p.muted).child(
                        "按当前槽预检结果排序。已就绪仅表示清单通过、文件尺寸相符，不保证可玩或已解锁。")))
                .when(cache.failed > 0, |bar| bar.child(div().text_sm().text_color(p.warning)
                    .child(format!("{} 个期次无法完成预检，请进入详情检查。", cache.failed)))));
        if matches.is_empty() {
            let message = if rows.is_empty() { "所选发布没有已结束的活动。" } else { "没有符合当前搜索和筛选条件的期次。" };
            return view.child(div().py_4().text_sm().text_color(p.muted).child(message));
        }

        let columns = self.workspace.columns(320., 3);
        let visible_rows = if window.viewport_size().height < px(720.) { 2. } else { 3. };
        let gap = 8.;
        let results = div().id(("history-results", page)).w_full()
            .max_h(px((ACTIVITY_HEIGHT + gap) * visible_rows - gap)).overflow_y_scroll()
            .child(div().grid().grid_cols(columns).w_full().gap(px(gap)).children(
                matches.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE).enumerate()
                    .map(|(i, row)| self.activity_button(("history-result", i), row, row.battle_dates(), cx)),
            ));
        view.child(results).child(
            div().flex().flex_wrap().items_center().gap_2()
                .child(div().flex_grow().text_sm().text_color(p.muted).child(count))
                .child(check)
                .when(pages > 1, |bar| bar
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
                    })))),
        )
    }

    fn history_detail(&self, row: &Activity, cx: &mut Context<Self>) -> Div {
        use gpui_component::{IconName, Selectable};

        let p = self.appearance.palette();
        let busy = self.tasks.busy();
        let has_rewards = row.reward_end > row.end;
        use crate::flows::history_launch::CacheStatus;
        let verified = self.verified_history(cx).ok().map(|(_, result)| result);
        let availability = self.history_availability(cx);
        let restored = self.history.restored_slot();
        let slot = restored.map_or_else(|| self.value(Field::HistorySlot, cx), |slot| slot.name.clone());
        let slot_label = if slot == "default" { "默认存档".to_owned() } else { format!("存档槽 {slot}") };
        let checked_slot = verified;
        let cover = self.activity_thumbnail(row, 96., 120.).rounded(px(16.));
        let heading = div().flex_1().min_w_0().flex().flex_col().gap_1()
            .child(div().text_sm().child(format!("{} · {}", row.kind_label(), row.id)))
            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(row.name().to_owned()))
            .child(div().text_sm().child(format!(
                "作战期　{}", row.battle_dates()
            )))
            .when(has_rewards, |d| d.child(div().text_sm().child(format!(
                "领奖截止　{}（北京时间）", date(row.reward_end, "%Y-%m-%d %H:%M")
            ))));
        let choice = |id: &'static str, label: &'static str, selected, enabled| {
            button(id, label, false, enabled).ghost()
                .selected(selected)
                .when(selected, |b| b.bg(p.selected).text_color(p.text).icon(IconName::Check))
        };
        let id = row.id.clone();
        let title = row.name().to_owned();
        let story = button("history-read-story", "只看剧情", false, !busy && !self.story_busy())
            .tooltip("从本机读取，不开副本、不改存档。")
            .on_click(cx.listener(move |ui, _, window, cx| {
                ui.open_activity_story(&id, &title, window, cx);
            }));
        let mut view = div().w_full().max_w(px(680.)).min_w_0().flex().flex_col().gap_3()
            .child(div().min_w_0().flex().flex_wrap().items_center().gap_3().p_4()
                .bg(p.tertiary_container).text_color(p.on_tertiary_container)
                .rounded(px(24.)).child(cover).child(heading.min_w(px(168.))).child(story));
        let mut phases = div().flex().flex_wrap().gap_2();
        for (id, title, phase) in [
            ("history-resume", "自动续接", Phase::Resume),
            ("history-day", "指定作战日", Phase::Day),
            ("history-rewards", "领奖期", Phase::Rewards),
        ] {
            if phase == Phase::Rewards && !has_rewards { continue; }
            phases = phases.child(
                choice(
                    id,
                    title,
                    self.history.phase == phase,
                    !busy,
                )
                .on_click(cx.listener(move |this, _, win, cx| {
                    if phase == Phase::Day && this.history.phase != phase {
                        this.history
                            .day
                            .update(cx, |input, cx| input.set_value("1".to_owned(), win, cx));
                    }
                    if this.history.phase != phase { this.history.flow.clear(); }
                    this.history.phase = phase;
                    cx.notify();
                })),
            );
        }
        let mut timing = card(cx, "漫游时段", "").child(phases);
        if self.history.phase == Phase::Resume && checked_slot.is_none() && restored.is_none() {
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
        let save_summary = if let Some(saved) = restored {
            let label = saved.package.as_ref().map_or("", |pkg| pkg.label.as_str());
            let time = saved.time.as_ref().map(|t| date(*t, "%Y-%m-%d %H:%M:%S")).unwrap_or_default();
            format!("{} · {} · {slot_label} · 上次停留在 {time}（北京时间）\n原包 {label} · {}…",
                saved.source(), saved.activity, &saved.hash[..12])
        } else {
            match checked_slot {
                Some(result) => match result.saved_time {
                    Some(time) => format!("{slot_label} · 上次停留在 {}（北京时间）", date(time, "%Y-%m-%d %H:%M:%S")),
                    None => format!("{slot_label} · 新存档"),
                },
                None => slot_label,
            }
        };
        launch = launch.child(div().text_sm().text_color(p.muted).child(save_summary));
        let game_ready = self.game_directory(cx).is_some();
        if let Some(result) = availability {
            let text = match result.status {
                CacheStatus::Missing => "未找到该期次的已验证清单。补回对应 Windows 历史归档，再重新检查。".to_owned(),
                CacheStatus::Invalid => "该期次的清单或索引未通过校验。恢复原版本清单后重试。".to_owned(),
                CacheStatus::Partial => format!("历史清单已校验；本地 {} / {} 个对象尺寸相符，缺少 {} 个。启动后可能需要从原版本获取。", result.present, result.objects, result.missing),
                CacheStatus::InvalidObjects => format!("历史清单已校验；本地 {} / {} 个对象尺寸相符，缺少 {} 个、异常 {} 个。补回原版本文件后重试。", result.present, result.objects, result.missing, result.invalid),
                CacheStatus::Complete => format!("历史清单已校验；本地 {} / {} 个对象尺寸相符。未核对对象内容或可玩性。", result.present, result.objects),
            };
            launch = launch.child(div().text_sm().child(text));
            if result.status != CacheStatus::Complete {
                launch = launch.child(div().flex().flex_wrap().gap_2().items_center()
                    .child(button("history-resource-library", "打开资源库", false, !busy)
                        .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Releases, cx))))
                    .child(div().text_sm().text_color(p.muted)
                        .child("请使用自己保存的对应版本归档，其他版本不能替代。")));
            }
            if !result.detail.is_empty() {
                let detail: String = dtnext_log::sanitize(&result.detail).chars().take(180).collect();
                launch = launch.child(div().text_sm().text_color(p.muted).child(detail));
            }
        }
        let action = if let Some(result) = verified.filter(|v| v.availability.status != CacheStatus::InvalidObjects) {
            let roster_ready = result.saved_time.is_some()
                || self.history.starting_roster
                || !crate::launch_value("MAINWORKDIR").is_empty()
                || self.history_roster_service().is_some();
            launch = launch.child(div().text_color(p.text).child(format!(
                "所选 {}（北京时间） · 历史资源 {}", date(result.time, "%Y-%m-%d %H:%M"), result.version
            )));
            let rewards_only = result.time > row.end;
            if rewards_only {
                launch = launch.child(div().text_sm().text_color(p.warning).child(
                    "所选时间只能领奖，无法进入作战。若本槽已过作战期，请另建槽从开场进入，原槽不会回退。"));
            }
            if !game_ready {
                launch = launch.child(self.render_game_source(cx));
            }
            if !roster_ready {
                launch = launch.child(div().text_sm().text_color(p.muted).child(
                    "请从本窗口启动所选存档的本机服务，或在存档与启动设置中选择初始干员。",
                ));
            }
            div().flex().flex_wrap().gap_2()
                .child(button("history-enter",
                    match (result.availability.status == CacheStatus::Partial, rewards_only) {
                        (true,true) => "尝试补齐原版资源并进入领奖期",
                        (true,false) => "缺少资源 · 尝试按原版补齐并进入",
                        (false,true) => "进入领奖期",
                        (false,false) => "进入活动玩法",
                    }, true, !busy && game_ready && roster_ready)
                    .on_click(cx.listener(|this, _, _, cx| this.enter_history(cx))))
                .child(button("history-recheck", "重新检查", false, !busy)
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::HistoryCheck, cx))))
        } else {
            div().child(button("history-check", if availability.is_some() { "重新检查" } else { "检查资源与存档" }, true, !busy)
                .on_click(cx.listener(|this, _, _, cx| this.run(Tool::HistoryCheck, cx))))
        };
        let settings = button(
            "history-options",
            if self.history.advanced { "收起设置" } else if restored.is_some() { "启动设置" } else { "存档与启动设置" },
            false,
            true,
        ).on_click(cx.listener(|this, _, _, cx| {
            this.history.advanced = !this.history.advanced;
            cx.notify();
        }));
        view = view.child(timing.child(launch.child(
            div().flex().flex_wrap().gap_2().child(action).child(settings)
        )));
        if self.history.advanced && restored.is_some() {
            if verified.is_none() || game_ready {
                view = view.child(self.render_game_source(cx));
            }
        } else if self.history.advanced {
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
                            if this.history.standalone != standalone {
                                this.history.flow.clear();
                                this.history.cache.change_slot();
                            }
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
