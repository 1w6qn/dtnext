//! Three independent sources. Imported history lives only in this view;
//! changing a slot invalidates both the rows and late picker callbacks.
mod coverage;
mod import;

use super::*;
use crate::pages::official::OFFICIAL_GACHA_HISTORY;
use gpui_component::Sizable;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Source {
    #[default]
    Local,
    Web,
    File,
}
#[derive(Default)]
pub(super) struct View {
    source: Source,
    pool: Option<String>,
    days: Option<i64>,
    details: bool,
    file: Option<import::Import>,
    pending: Option<Arc<()>>,
    issue: Option<String>,
}

fn pool_key(row: &DrawBatch) -> String {
    if row.pool_id.is_empty() {
        format!("name:{}", row.pool_name)
    } else {
        format!("id:{}", row.pool_id)
    }
}

impl Desktop {
    fn reset_draw_source(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        let lib = &mut self.saves.library;
        lib.draw_page = 0;
        let state = &mut lib.draw_sources;
        state.source = source;
        state.days = None;
        state.pool = None;
        state.details = false;
        state.pending = None;
        state.issue = None;
        if !lib.draw_query.read(cx).value().is_empty() {
            lib.draw_query
                .update(cx, |field, cx| field.set_value(String::new(), window, cx));
        }
        cx.notify();
    }

    fn choose_draw_record(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.saves.library.draw_sources;
        if state.pending.is_some() || state.source != Source::File {
            return;
        }
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择本机寻访记录 JSON".into()),
        });
        let token = Arc::new(());
        state.pending = Some(token.clone());
        state.issue = None;
        let owner = cx.weak_entity();
        let worker = cx.background_executor().clone();
        cx.notify();
        window
            .spawn(cx, async move |cx| {
                let picked = picker.await;
                let current = cx
                    .update(|_, cx| {
                        owner.update(cx, |ui, _| {
                            let lib = &ui.saves.library;
                            lib.tab == Tab::DrawHistory
                                && ui.page == Page::SaveLibrary
                                && lib
                                    .draw_sources
                                    .pending
                                    .as_ref()
                                    .is_some_and(|x| Arc::ptr_eq(x, &token))
                        })
                    })
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or(false);
                let result = match picked {
                    Ok(Ok(Some(paths))) if current && paths.len() == 1 => {
                        Some(worker.spawn(async move { import::read(&paths[0]) }).await)
                    }
                    Ok(Ok(_)) => None,
                    _ => Some(Err(anyhow::anyhow!("无法打开文件选择器。"))),
                };
                let _ = cx.update(|window, cx| {
                    owner.update(cx, |ui, cx| {
                        let lib = &mut ui.saves.library;
                        let state = &mut lib.draw_sources;
                        if !state
                            .pending
                            .as_ref()
                            .is_some_and(|x| Arc::ptr_eq(x, &token))
                        {
                            return;
                        }
                        state.pending = None;
                        if ui.page == Page::SaveLibrary
                            && lib.tab == Tab::DrawHistory
                            && state.source == Source::File
                        {
                            match result {
                                Some(Ok(imported)) => {
                                    state.file = Some(imported);
                                    ui.reset_draw_source(Source::File, window, cx);
                                }
                                Some(Err(e)) => {
                                    let note = if state.file.is_some() {
                                        "原导入记录已保留。"
                                    } else {
                                        ""
                                    };
                                    state.issue = Some(format!("{e:#}。{note}"));
                                }
                                None => {}
                            }
                        }
                        cx.notify();
                    })
                });
            })
            .detach();
    }

    pub(super) fn render_draw_history(&self, cx: &mut Context<Self>) -> Div {
        let lib = &self.saves.library;
        let state = &lib.draw_sources;
        let p = self.appearance.palette();
        let now = chrono::Local::now().timestamp();
        let mut tabs = div().flex().flex_wrap().gap_2();
        for (source, id, title) in [
            (Source::Local, "draw-local", "本机寻访"),
            (Source::Web, "draw-web", "外部查询"),
            (Source::File, "draw-import", "导入记录"),
        ] {
            tabs = tabs.child(
                button(id, title, state.source == source, true)
                    .small()
                    .on_click(cx.listener(move |ui, _, window, cx| {
                        if ui.saves.library.draw_sources.source != source {
                            ui.reset_draw_source(source, window, cx);
                        }
                    })),
            );
        }
        let mut panel = div().flex().flex_col().gap_2().min_w_0().child(tabs);
        let (history, file, note): (&[DrawBatch], Option<&import::Import>, String) = match state
            .source
        {
            Source::Web => {
                return panel.child(
                    card(
                        cx,
                        "官服网页 · 不导入本机",
                        format!(
                            "近 90 天参考范围：{}（本地时间）。请以官网实际可查范围为准。",
                            coverage::interval(now - 90 * 86400, now)
                        ),
                    )
                    .child("更早的记录未知，最近 30 分钟可能尚未显示。没有查到不等于没有寻访。")
                    .child("网页登录由你完成。此处不接收账号、凭据或网页结果，不据此计算保底。")
                    .child(div().flex().child(
                        button("draw-web-open", "打开鹰角官网 ↗", true, true).on_click(
                            cx.listener(|_, _, _, cx| cx.open_url(OFFICIAL_GACHA_HISTORY)),
                        ),
                    )),
                );
            }
            Source::Local => {
                if lib.reader.active() {
                    return panel.child(card(cx, "本机寻访", "正在读取所选存档。"));
                }
                let Some(v) = lib.overview.as_ref() else {
                    return panel.child(card(
                        cx,
                        "本机寻访",
                        "先刷新所选存档。外部查询和文件查看无需本机记录。",
                    ));
                };
                if lib.reader.stale() || !self.current_save_source() {
                    return panel.child(card(cx, "本机寻访", "当前快照已过期，请刷新所选存档。"));
                }
                if let Some(reason) = v.snapshot_issue(&["dnExt"]) {
                    return panel.child(card(cx, "本机寻访", reason));
                }
                if !v.found || v.source == "template" {
                    return panel.child(card(
                        cx,
                        "本机寻访",
                        "此存档尚未开始，未读取任何外部记录。",
                    ));
                }
                let Some(history) = v.draw_history.as_deref() else {
                    return panel.child(card(
                        cx,
                        "本机寻访",
                        "未读到记录分区；请更新服务并刷新，不据此认定零抽。",
                    ));
                };
                let source = if v.source == "live" {
                    "本机服务"
                } else {
                    "存档快照"
                };
                let when = v.read_at.as_ref().map_or_else(
                    || "时间未知".into(),
                    |t| t.format("%m-%d %H:%M").to_string(),
                );
                (
                    history,
                    None,
                    format!(
                        "{source} · {when} 读取，仅含启用记录后的成功寻访，最多 2,000 抽，可能更少。"
                    ),
                )
            }
            Source::File => {
                let idle = state.pending.is_none();
                panel = panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .child(
                            button(
                                "draw-open",
                                if !idle {
                                    "读取中…"
                                } else if state.file.is_some() {
                                    "换一份记录"
                                } else {
                                    "选择记录 JSON"
                                },
                                true,
                                idle,
                            )
                            .small()
                            .on_click(
                                cx.listener(|ui, _, window, cx| ui.choose_draw_record(window, cx)),
                            ),
                        )
                        .when(state.file.is_some(), |line| {
                            line.child(
                                button("draw-unload", "移除预览", false, idle)
                                    .small()
                                    .ghost()
                                    .on_click(cx.listener(|ui, _, window, cx| {
                                        ui.saves.library.draw_sources.file = None;
                                        ui.reset_draw_source(Source::File, window, cx);
                                    })),
                            )
                        })
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.muted)
                                .child("仅本页查看，不上传、不写档，切档后清除。"),
                        ),
                );
                if let Some(error) = &state.issue {
                    panel = panel.child(div().text_sm().text_color(p.warning).child(error.clone()));
                }
                let Some(file) = state.file.as_ref() else {
                    return panel.child(card(cx,"导入逐抽记录 · 不合并其他来源","选择脱敏 JSON，不要选择账号凭据或完整存档。4 MiB、20,000 抽以内。")
                        .child("支持数组或 records、list、data.list、drawHistory 列表。每批包含 ts、poolId 或 poolName、chars；星级使用 stars 1–6 或 rarity 0–5。")
                        .child(div().text_sm().text_color(p.muted).child(
                            "可在文件内用 coverage.startTs / endTs 声明时间范围，coverage.gaps 列出缺失的起止区间。未提供的部分均视为未知。")));
                };
                (
                    &file.history,
                    Some(file),
                    "仅当前文件 · 不验证账号归属，不视为完整历史。".to_owned(),
                )
            }
        };
        panel = panel.child(div().text_sm().text_color(p.muted).child(note));
        self.draw_ledger(panel, history, file, now, cx)
    }

    fn draw_ledger(
        &self,
        mut panel: Div,
        history: &[DrawBatch],
        file: Option<&import::Import>,
        now: i64,
        cx: &mut Context<Self>,
    ) -> Div {
        let lib = &self.saves.library;
        let state = &lib.draw_sources;
        let p = self.appearance.palette();
        let mut local = BTreeMap::new();
        let pools = if let Some(src) = file {
            &src.pools
        } else {
            for entry in history {
                local
                    .entry(pool_key(entry))
                    .or_insert_with(|| entry.pool_name.clone());
            }
            &local
        };
        let mut options = vec![(None, "全部卡池".to_owned(), true)];
        for (key, name) in pools {
            let label = key.strip_prefix("id:").map_or_else(
                || format!("{name} · 无池编号"),
                |id| format!("{name} · {id}"),
            );
            options.push((Some(key.clone()), label, true));
        }
        let current = state.pool.as_ref().map_or("全部卡池", |key| {
            pools
                .get(key)
                .map(String::as_str)
                .unwrap_or("该池已不在记录中")
        });
        let headline = state
            .days
            .map_or_else(|| "全部可见".to_owned(), |n| format!("近 {n} 天"));
        let selected: Vec<_> = history
            .iter()
            .rev()
            .filter(|entry| {
                state
                    .days
                    .is_none_or(|n| entry.ts > now - n * 86400 && entry.ts <= now)
            })
            .filter(|entry| {
                state.pool.as_ref().is_none_or(|pool| {
                    if entry.pool_id.is_empty() {
                        pool.strip_prefix("name:") == Some(entry.pool_name.as_str())
                    } else {
                        pool.strip_prefix("id:") == Some(entry.pool_id.as_str())
                    }
                })
            })
            .collect();
        let pulls: usize = selected.iter().map(|entry| entry.chars.len()).sum();
        let query = lib.draw_query.read(cx).value().to_lowercase();
        let matches: Vec<_> = selected
            .iter()
            .copied()
            .filter(|entry| {
                query.trim().is_empty()
                    || matches_query(&query, &entry.pool_id, &entry.pool_name)
                    || entry
                        .chars
                        .iter()
                        .any(|row| matches_query(&query, &row.id, &row.name))
            })
            .collect();
        let pages = matches.len().div_ceil(12).max(1);
        let page = lib.draw_page.min(pages - 1);
        let gaps = file.map_or(0, |s| s.gaps.len());
        let gap_text = if gaps == 0 {
            "范围与缺口".to_owned()
        } else {
            format!("有 {gaps} 段缺失")
        };
        panel = panel
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(secondary_menu(
                        "draw-period",
                        headline,
                        vec![
                            (None, "全部可见".to_owned(), true),
                            (Some(30), "近 30 天".to_owned(), true),
                            (Some(90), "近 90 天".to_owned(), true),
                        ],
                        Some(state.days),
                        cx,
                        |ui, days, _, _| {
                            ui.saves.library.draw_sources.days = days;
                            ui.saves.library.draw_page = 0;
                        },
                    ))
                    .child(secondary_menu(
                        "draw-pool",
                        current.chars().take(18).collect::<String>(),
                        options,
                        Some(state.pool.clone()),
                        cx,
                        |ui, pool, _, _| {
                            ui.saves.library.draw_sources.pool = pool;
                            ui.saves.library.draw_page = 0;
                        },
                    ))
                    .child(
                        button(
                            "draw-coverage",
                            if state.details {
                                "返回抽卡列表".into()
                            } else {
                                gap_text
                            },
                            false,
                            true,
                        )
                        .small()
                        .outline()
                        .on_click(cx.listener(|ui, _, _, cx| {
                            let v = &mut ui.saves.library.draw_sources;
                            v.details = !v.details;
                            cx.notify();
                        })),
                    ),
            )
            .child(div().text_sm().child(format!(
                "来源首末记录：{} · 首尾之外未知",
                coverage::extent(history)
            )));
        if state.details {
            let rows = file.map_or_else(
                || coverage::details(history, None),
                |src| src.details.clone(),
            );
            return panel.child(bounded_results(
                ("draw-coverage-lines", 0),
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(rows.into_iter().map(|s| div().text_sm().child(s))),
            ));
        }
        let scope = coverage::estimate(&selected, file, now);
        let period = state.days.map_or_else(
            || "范围内".to_owned(),
            |d| format!("{} 起", coverage::label(now - d * 86400)),
        );
        panel = panel
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(format!("{period} {pulls} 抽 · {scope}")),
            )
            .child(div().w_full().child(Input::new(&lib.draw_query).w_full()));
        let mut list = div().flex().flex_col().gap_2();
        if matches.is_empty() {
            list = list.child(if history.is_empty() {
                "此来源暂无已知记录，不能推断更早的寻访。"
            } else if selected.is_empty() {
                "所选时段或卡池没有可见记录。"
            } else {
                "没有匹配的寻访批次，搜索仅影响列表。"
            });
        }
        for entry in matches.iter().copied().skip(page * 12).take(12) {
            let mut chips = div().flex().flex_wrap().gap_2();
            for row in &entry.chars {
                let mut chip = div().flex().items_center().gap_1().rounded_full().py_1().px_2().bg(p.panel)
                    .when(row.is_new, |chip| chip.bg(p.secondary_container).text_color(p.on_secondary_container));
                if file.is_none() {
                    chip = chip.child(crate::game_ui::operator_thumb(
                        self.operator_art(&row.id, None),
                        p,
                        25.,
                    ));
                }
                let star = row
                    .stars
                    .map_or_else(|| " · 星级未知".to_owned(), |n| format!(" · {n}★"));
                let new = if row.is_new { " · 新" } else { "" };
                chips = chips
                    .child(chip.child(div().text_sm().child(format!("{}{star}{new}", row.name))));
            }
            let when = import::time(entry.ts).map_or_else(
                || "时间未知".into(),
                |t| t.format("%Y-%m-%d %H:%M:%S").to_string(),
            );
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(16.))
                    .bg(p.surface)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(entry.pool_name.clone()))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(format!("{when} · {} 抽", entry.chars.len())),
                            ),
                    )
                    .child(chips),
            );
        }
        panel
            .child(bounded_results(("source-draw-rows", page), list))
            .child(self.save_pager(
                Tab::DrawHistory,
                page,
                pages,
                format!("{} / {} 批 · 搜索只筛列表", matches.len(), selected.len()),
                cx,
            ))
    }
}
