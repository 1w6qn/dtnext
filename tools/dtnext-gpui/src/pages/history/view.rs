use chrono::{DateTime, FixedOffset};
use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
};

use super::{Activity, Category, Phase};
use crate::{
    Desktop, Field,
    commands::Tool,
    window::{button, card},
};

const PAGE_SIZE: usize = 8;

fn date(time: i64, pattern: &str) -> String {
    let zone = FixedOffset::east_opt(8 * 3600).expect("UTC+8");
    DateTime::from_timestamp(time, 0)
        .map(|utc| utc.with_timezone(&zone).format(pattern).to_string())
        .unwrap_or_else(|| time.to_string())
}

impl Activity {
    fn edition(&self) -> &'static str {
        match self.is_replicate {
            Some(true) => "复刻",
            Some(false) => "原版",
            None => "活动期次",
        }
    }

    fn name(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }
}

impl Desktop {
    pub(crate) fn featured_history(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let mut view = div().flex().flex_col().gap_2();
        let Some(rows) = self.history.catalog.as_ref() else {
            return view;
        };
        let mut recent: Vec<_> = rows.iter().collect();
        recent.sort_unstable_by_key(|r| std::cmp::Reverse(r.end));
        if recent.is_empty() {
            return view;
        }
        view = view.child(div().text_sm().text_color(p.muted).child("最近结束的活动"));
        let mut tiles = div().flex().flex_wrap().gap_2();
        for (i, row) in recent.into_iter().take(3).enumerate() {
            let id = row.id.clone();
            tiles = tiles.child(
                Button::new(("featured-history", i))
                    .w(gpui::px(190.))
                    .h(gpui::px(75.))
                    .justify_start()
                    .disabled(self.tasks.busy())
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(crate::game_ui::event_thumb(
                                self.activity_art(&row.id),
                                p,
                                44.,
                                54.,
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .items_start()
                                    .child(div().w_full().truncate().child(row.name().to_owned()))
                                    .child(
                                        div().text_xs().text_color(p.muted).child(row.edition()),
                                    ),
                            ),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if ui.history.select(&id).is_ok() {
                            ui.navigate(crate::Page::History, cx);
                        }
                    })),
            );
        }
        view.child(tiles)
    }

    pub(crate) fn render_history(&self, cx: &mut Context<Self>) -> Div {
        if let Some(row) = self.history.activity() {
            return self.history_detail(row, cx);
        }
        let busy = self.tasks.busy();
        let mut view = card(cx, "历史活动", "按类型筛选，或搜索活动名称与 ID。").child(self.row(
            "搜索活动",
            Field::HistorySearch,
            None,
            cx,
        ));
        let Some(rows) = &self.history.catalog else {
            if let Err(error) = self.history_package() {
                return view.child(error.to_string()).child(
                    button("history-resources", "打开本机资源", true, !busy).on_click(
                        cx.listener(|this, _, _, cx| this.navigate(crate::Page::Releases, cx)),
                    ),
                );
            }
            let status = match (busy, self.history.catalog_requested) {
                (true, true) => "正在读取活动目录…",
                (true, false) => "当前任务完成后将读取活动目录。",
                (false, _) => "尚未取得活动目录。",
            };
            return view.child(status).child(
                button("history-load", "读取目录", false, !busy)
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::History, cx))),
            );
        };
        let p = self.appearance.palette();
        let search = self.value(Field::HistorySearch, cx).to_lowercase();
        let by_name: Vec<_> = rows
            .iter()
            .filter(|row| {
                row.id.to_lowercase().contains(&search)
                    || row.name.to_lowercase().contains(&search)
                    || row.category().label().to_lowercase().contains(&search)
            })
            .collect();
        view = view.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(div().text_sm().text_color(p.muted).child("类型"))
                .children(
                    std::iter::once(None)
                        .chain(Category::ALL.map(Some))
                        .enumerate()
                        .filter_map(|(index, category)| {
                            if category.is_some()
                                && category != self.history.category
                                && !rows.iter().any(|row| Some(row.category()) == category)
                            {
                                return None;
                            }
                            Some(
                                Button::new(("history-type", index))
                                    .label(category.map_or("全部类型", Category::label))
                                    .when(self.history.category == category, |button| {
                                        button.primary()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.history.category = category;
                                        this.history.page = 0;
                                        cx.notify();
                                    })),
                            )
                        }),
                ),
        );
        let by_category: Vec<_> = by_name
            .into_iter()
            .filter(|row| {
                self.history
                    .category
                    .is_none_or(|category| row.category() == category)
            })
            .collect();
        view = view.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(div().text_sm().text_color(p.muted).child("期次"))
                .children(
                    [
                        (None, "全部期次"),
                        (Some(false), "原版"),
                        (Some(true), "复刻"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (edition, label))| {
                        Button::new(("history-edition", index))
                            .label(label)
                            .when(self.history.edition == edition, |button| button.primary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.history.edition = edition;
                                this.history.page = 0;
                                cx.notify();
                            }))
                    }),
                ),
        );
        let matches: Vec<_> = by_category
            .into_iter()
            .filter(|row| {
                self.history
                    .edition
                    .is_none_or(|edition| row.is_replicate == Some(edition))
            })
            .collect();
        if matches.is_empty() {
            return view.child(if rows.is_empty() {
                "所选发布没有已结束的活动。"
            } else {
                "没有匹配的期次。试试切回全部类型／期次，或更换搜索词。"
            });
        }
        let pages = matches.len().div_ceil(PAGE_SIZE);
        let page = self.history.page.min(pages - 1);
        view = view.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .text_sm()
                        .text_color(self.appearance.palette().muted)
                        .child(format!(
                            "{} 个期次  ·  第 {} / {pages} 页",
                            matches.len(),
                            page + 1
                        )),
                )
                .child(
                    button("history-prev", "上一页", false, page > 0).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.history.page = page.saturating_sub(1);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("history-next", "下一页", false, page + 1 < pages).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.history.page = (page + 1).min(pages - 1);
                            cx.notify();
                        }),
                    ),
                ),
        );
        for (i, row) in matches
            .into_iter()
            .skip(page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .enumerate()
        {
            let id = row.id.clone();
            view = view.child(
                Button::new(("history-result", i))
                    .w_full()
                    .disabled(busy)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(crate::game_ui::event_thumb(
                                self.activity_art(&row.id),
                                p,
                                34.,
                                42.,
                            ))
                            .child(div().flex_1().truncate().child(row.name().to_owned()))
                            .child(div().text_sm().child(format!(
                                "{} · {}",
                                row.category().label(),
                                row.edition()
                            )))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(self.appearance.palette().muted)
                                    .child(format!(
                                        "{}  ·  {}",
                                        row.id,
                                        date(row.start, "%Y-%m-%d")
                                    )),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(error) = this.history.select(&id) {
                            this.tasks.status = error.to_string();
                        }
                        cx.notify();
                    })),
            );
        }
        view
    }

    fn history_detail(&self, row: &Activity, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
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
        let saved = match checked_slot {
            Some(result) => match result.saved_time {
                Some(time) => format!("上次停留在 {}（北京时间）", date(time, "%Y-%m-%d %H:%M:%S")),
                None => "这是新槽，自动时段将从首日开始。".into(),
            },
            None => "检查存档槽后显示上次停留时间。".into(),
        };
        let mut view =
            card(cx, "历史活动", "期次日期和漫游时间均为北京时间。")
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(button("history-back", "返回目录", false, !busy).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.history.selected = None;
                                this.history.launch = None;
                                cx.notify();
                            }),
                        ))
                        .child(crate::game_ui::event_thumb(
                            self.activity_art(&row.id),
                            self.appearance.palette(),
                            72.,
                            88.,
                        ))
                        .child(div().text_lg().child(format!(
                            "{} · {}",
                            row.name(),
                            row.edition()
                        ))),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(self.appearance.palette().muted)
                        .child(format!(
                            "作战 {} 至 {}",
                            date(row.start, "%Y-%m-%d"),
                            date(row.end, "%Y-%m-%d")
                        )),
                );
        if row.reward_end > row.end {
            view = view.child(
                div()
                    .text_sm()
                    .text_color(self.appearance.palette().muted)
                    .child(format!(
                        "领奖截止 {}",
                        date(row.reward_end, "%Y-%m-%d %H:%M")
                    )),
            );
        }
        view = view.when(checked_slot.is_some(), |d| {
            d.child(
                div()
                    .text_sm()
                    .text_color(self.appearance.palette().muted)
                    .child(saved),
            )
        });
        let mut phases = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child("漫游时段");
        for (id, title, phase) in [
            ("history-resume", "自动（续接 / 首日）", Phase::Resume),
            ("history-day", "指定作战日", Phase::Day),
            ("history-rewards", "领奖期", Phase::Rewards),
        ] {
            phases = phases.child(
                button(
                    id,
                    title,
                    self.history.phase == phase,
                    !busy && (phase != Phase::Rewards || row.reward_end > row.end),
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
        view = view.child(phases);
        if self.history.phase == Phase::Day {
            let max_day =
                (row.end.saturating_sub(row.start).div_euclid(86_400) + 1).clamp(1, 366) as u32;
            let day = self
                .value(Field::HistoryDay, cx)
                .parse::<u32>()
                .unwrap_or(1)
                .clamp(1, max_day);
            view = view.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        button("history-day-prev", "−", false, !busy && day > 1).on_click(
                            cx.listener(move |ui, _, w, cx| {
                                ui.history.day.update(cx, |input, cx| {
                                    input.set_value(day.saturating_sub(1).to_string(), w, cx)
                                });
                            }),
                        ),
                    )
                    .child(div().text_sm().child(format!("第 {day} / {max_day} 天")))
                    .child(
                        button("history-day-next", "＋", false, !busy && day < max_day).on_click(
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
        let game_ready = self.game_directory(cx).is_some();
        if let Some(result) = verified {
            view = view.child(format!("将进入 {}", date(result.time, "%Y-%m-%d %H:%M")));
            if !game_ready && !self.history.advanced {
                view = view.child(self.render_game_source(cx));
            }
        }
        view =
            view.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(verified.is_none(), |d| {
                        d.child(button("history-check", "准备进入", true, !busy).on_click(
                            cx.listener(|this, _, _, cx| this.run(Tool::HistoryCheck, cx)),
                        ))
                    })
                    .when(verified.is_some(), |row| {
                        row.child(
                            button(
                                "history-enter",
                                if verified.is_some_and(|r| r.saved_time.is_some()) {
                                    "继续活动"
                                } else {
                                    "进入活动"
                                },
                                true,
                                !busy && game_ready,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.enter_history(cx))),
                        )
                    })
                    .child(
                        button(
                            "history-options",
                            if self.history.advanced {
                                "收起设置"
                            } else {
                                "存档与启动设置"
                            },
                            false,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.history.advanced = !this.history.advanced;
                            cx.notify();
                        })),
                    ),
            );
        if self.history.advanced {
            view = view.child(self.row("存档槽", Field::HistorySlot, None, cx));
            if crate::launch_value("HISTORYROOT").is_empty() {
                view = view.child(
                    button(
                        "history-root",
                        if self.history.standalone {
                            "存档位置：独立历史入口"
                        } else {
                            "存档位置：原桌面入口"
                        },
                        false,
                        !busy,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.history.standalone = !this.history.standalone;
                        cx.notify();
                    })),
                );
            }
            if let Ok(root) = self.history_root(self.history.standalone) {
                view = view.child(
                    div()
                        .text_sm()
                        .text_color(self.appearance.palette().muted)
                        .child(crate::path_text(&root)),
                );
            }
            if !checked_slot.is_some_and(|r| r.saved_time.is_some()) {
                view = view.child(
                    button(
                        "history-roster",
                        if self.history.starting_roster {
                            "新槽阵容：初始干员"
                        } else {
                            "新槽阵容：沿用主档干员名单"
                        },
                        false,
                        !busy,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.history.starting_roster = !this.history.starting_roster;
                        cx.notify();
                    })),
                );
            }
            view = view.child(self.render_game_source(cx));
        }
        view
    }
}
