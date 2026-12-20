//! Browsing keeps search, filters and the pager fixed while the results alone scroll.
use super::*;
use gpui::FontWeight;

impl Desktop {
    fn collection_frame(
        &self, tab: Tab, v: &Overview, source: &'static str, controls: Div, grid: Div,
        pager: Div, cx: &Context<Self>,
    ) -> Div {
        let p = self.appearance.palette();
        let lib = &self.saves.library;
        let (id, scroll, kind) = if tab == Tab::Items {
            ("warehouse-items", &lib.item_scroll, crate::assets::Kind::Items)
        } else {
            ("save-operator-results", &lib.operator_scroll, crate::assets::Kind::Operators)
        };
        div().w_full().flex_1().min_h(px(230.)).flex().flex_col().gap_2()
            .rounded(px(24.)).bg(p.panel).p_4()
            .child(controls.flex_none())
            .child(div().flex().flex_none().flex_wrap().items_center().gap_2()
                .text_xs().text_color(p.muted).child(source)
                .when_some(v.read_at.as_ref().filter(|_| v.source != "template"), |line, time|
                    line.child(format!("读取于 {}", time.format("%H:%M"))))
                .when(!self.display_catalog_ready(), |line| line.child("目录未就绪，暂以 ID 显示"))
                .child(self.save_art_status(kind, cx)))
            .child(div().relative().flex_1().min_h(px(98.)).min_w_0()
                .child(div().id(id).size_full().flex().flex_col().pr_2()
                    .overflow_y_scroll().track_scroll(scroll).child(grid.flex_none()))
                .vertical_scrollbar(scroll))
            .child(pager)
    }

    pub(super) fn inventory_collection(&self, v: &Overview, source: &'static str, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let lib = &self.saves.library;
                let query = lib.item_query.read(cx).value().trim().to_lowercase();
                let Some(items) = v.items.as_deref() else {
                    return card(cx, "仓库暂不可读", "点「刷新」重试；停服后可读取本机存档快照。");
                };
                let selection = lib.selected_items(v, query);
                let matches = &selection.indices;
                let (page, pages) = page_bounds(lib.item_page, matches.len());
                let category = lib.item_kind.unwrap_or("全部");
                let revision = lib.display_revision();
                let item_sort = picker(
                    "warehouse-sort", format!("排序：{} ▾", lib.item_sort.title()),
                    ItemSort::ALL.map(|(sort,title)| (sort,title.to_owned())).into(),
                    lib.item_sort, Some(revision), cx,
                    |lib, value| { lib.item_sort = value; lib.set_detail_page(Tab::Items, 0); },
                );
                let filter = secondary_menu("warehouse-kind-menu", format!("类型：{category} ▾"),
                    std::iter::once(None).chain(selection.kinds.iter().copied().map(Some))
                        .map(|kind| (kind, kind.unwrap_or("全部物品").to_owned(), true)).collect(),
                    Some(lib.item_kind), cx,
                    move |ui, key, _, _| {
                        if ui.matches_save_source() && ui.saves.library.display_revision() == revision {
                            ui.saves.library.item_kind = key;
                            ui.saves.library.set_detail_page(Tab::Items, 0);
                        }
                    });

        let grid = if matches.is_empty() {
            div().text_sm().text_color(p.muted).py_3().child(if items.is_empty() {
                "此存档暂无库存物品。"
            } else { "没有匹配的物品。试试更换关键词或类型。" })
        } else {
            div().w_full().grid().grid_cols(self.workspace.columns(208., 5)).gap_2()
                .children(matches.iter().skip(page * DETAIL_PAGE_SIZE).take(DETAIL_PAGE_SIZE).map(|index| {
                    let item = &items[*index];
                    let icon = label(&lib.catalog.item_icons, &item.id);
                    let art = self.save_item_art(icon, &item.id, self.display_catalog_ready(), cx);
                    div().min_w_0().rounded(px(16.)).bg(p.surface).p_3().flex().items_center().gap_3()
                        .child(div().size(px(46.)).flex_none().flex().items_center().justify_center()
                            .rounded_full().p_1().bg(p.panel)
                            .child(match art.image {
                                Some(image) => div().size_full()
                                    .child(gpui::img(image).size_full().object_fit(gpui::ObjectFit::Contain)),
                                None => div().child(glyph("game-ui/package.svg", p.muted, 21.)),
                            }))
                        .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                            .child(div().text_sm().line_clamp(2).child(label(&lib.catalog.items, &item.id).to_owned()))
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(p.accent)
                                .child(if art.reference { format!("×{} · 本机参考", item.count) } else { format!("×{}", item.count) })))
                }))
        };
        let controls = div().flex().flex_wrap().items_center().gap_2()
            .child(div().flex_1().min_w(px(175.)).max_w(px(350.))
                .child(Input::new(&lib.item_query).w_full().prefix(glyph("icons/search.svg", p.muted, 17.)).cleanable(true)))
            .child(filter).child(item_sort)
            .when(lib.item_kind.is_some() || !lib.item_query.read(cx).value().is_empty(), |row| row.child(
                button("reset-item-filters", "清空筛选", false, true).ghost()
                    .on_click(cx.listener(|ui, _, window, cx| {
                        let lib = &mut ui.saves.library;
                        lib.item_kind = None;
                        lib.item_query.update(cx, |field, cx| field.set_value("", window, cx));
                        lib.set_detail_page(Tab::Items, 0);
                        cx.notify();
                    }))));
        let summary = if matches.len() == items.len() { format!("共 {} 种物品", items.len()) }
            else { format!("{} / {} 种物品", matches.len(), items.len()) };
        let pager = self.save_pager(Tab::Items, page, pages, summary, cx);
        self.collection_frame(Tab::Items, v, source, controls, grid, pager, cx)
    }

    pub(super) fn operator_collection(&self, v: &Overview, source: &'static str, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let lib = &self.saves.library;
                if v.operator_count.is_none() && v.operators.is_empty() {
                    return card(cx, "干员暂不可读", "点「刷新」重试；停服后可以查看最近保存的快照。");
                }
                if v.operators.is_empty() {
                    return card(cx, "尚无干员", "获得干员后会在这里显示。");
                }
                if let Some(op) = lib
                    .operator_detail
                    .and_then(|id| v.operators.iter().find(|op| op.instance_id == Some(id)))
                {
                    return self.render_operator_info(op, source, cx);
                }
                let query = lib.operator_query.read(cx).value().to_lowercase();
                let revision = lib.display_revision();
                let selection = lib.selected_operators(v, query);
                let matches = &selection.indices;
                let profession_options = selection.professions.clone();
                let branches = &selection.branches;
                let branch_options = std::iter::once((None, "全部子职业".to_owned()))
                    .chain(branches.iter().map(|(id, name)| (Some(id.clone()), name.clone())))
                    .collect();
                let (page, pages) = page_bounds(lib.operator_page, matches.len());

        let controls = div().flex().flex_wrap().items_center().gap_2()
            .child(div().flex_1().min_w(px(164.)).max_w(px(350.)).child(
                Input::new(&lib.operator_query).w_full().prefix(glyph("icons/search.svg", p.muted, 17.)).cleanable(true)))
            .child(picker(
                                "operator-phase",
                                format!("精英：{} ▾", match lib.operator_phase {
                                    Some(0) => "未精英", Some(1) => "精英一", Some(2) => "精英二", _ => "全部",
                                }),
                                [(None, "全部"), (Some(0), "未精英"), (Some(1), "精英一"), (Some(2), "精英二")]
                                    .map(|(phase, title)| (phase, title.to_owned())).into(),
                                lib.operator_phase, Some(revision), cx,
                                |lib, value| { lib.operator_phase = value; lib.set_detail_page(Tab::Operators, 0); },
                            ))
                            .child(picker(
                                "operator-profession",
                                format!(
                                    "职业：{} ▾",
                                    lib.profession
                                        .as_deref()
                                        .map(profession_name)
                                        .unwrap_or("全部")
                                ),
                                profession_options,
                                lib.profession.clone(),
                                Some(revision), cx,
                                |lib, key| {
                                    lib.profession = key;
                                    lib.branch = None;
                                    lib.set_detail_page(Tab::Operators, 0);
                                },
                            ))
                            .child(picker(
                                "operator-subprofession",
                                format!(
                                    "子职业：{} ▾",
                                    lib.branch
                                        .as_deref()
                                        .map(|id| branches.get(id).map(String::as_str).unwrap_or(id))
                                        .unwrap_or("全部")
                                ),
                                branch_options,
                                lib.branch.clone(),
                                Some(revision), cx,
                                |lib, key| {
                                    lib.branch = key;
                                    lib.set_detail_page(Tab::Operators, 0);
                                },
                            ))
                            .child(picker(
                                "operator-sort",
                                format!(
                                    "排序：{} ▾",
                                    OperatorSort::OPTIONS
                                        .iter()
                                        .find(|(value, _)| *value == lib.sort)
                                        .unwrap()
                                        .1
                                ),
                                OperatorSort::OPTIONS
                                    .map(|(value, name)| (value, name.to_owned()))
                                    .into(),
                                lib.sort,
                                Some(revision), cx,
                                |lib, sort| {
                                    lib.sort = sort;
                                    lib.ascending = sort == OperatorSort::Name;
                                    lib.set_detail_page(Tab::Operators, 0);
                                },
                            ))
                            .child(
                                button(
                                    "operator-sort-direction",
                                    if lib.ascending {
                                        "升序 ↑"
                                    } else {
                                        "降序 ↓"
                                    },
                                    false,
                                    true,
                                )
                                .on_click(cx.listener(
                                    |ui, _, _, cx| {
                                        ui.saves.library.ascending = !ui.saves.library.ascending;
                                        ui.saves.library.set_detail_page(Tab::Operators, 0);
                                        cx.notify();
                                    },
                                )),
                            )
            .when(lib.operator_phase.is_some() || lib.profession.is_some() || lib.branch.is_some()
                || !lib.operator_query.read(cx).value().is_empty(), |row| row.child(
                button("reset-operator-filters", "清空筛选", false, true).ghost()
                    .on_click(cx.listener(|ui, _, window, cx| {
                        let lib = &mut ui.saves.library;
                        lib.operator_phase = None;
                        lib.profession = None;
                        lib.branch = None;
                        lib.operator_query.update(cx, |field, cx| field.set_value("", window, cx));
                        lib.set_detail_page(Tab::Operators, 0);
                        cx.notify();
                    }))));
        let grid = if matches.is_empty() {
            div().py_3().text_sm().text_color(p.muted).child("没有符合筛选条件的干员。")
        } else {
            div().w_full().grid().grid_cols(self.workspace.columns(208., 5)).gap_2().children(
                matches.iter().copied().skip(page * DETAIL_PAGE_SIZE).take(DETAIL_PAGE_SIZE)
                    .enumerate().map(|(index, op)| {
                        let op = &v.operators[op];
                        let instance = op.instance_id;
                        let (name, meta) = op.presentation(&lib.catalog);
                        let branch = meta.and_then(|info| info.branch_name.as_deref())
                            .or_else(|| (op.active_id() != op.id).then(|| op.active_id()));
                        let portrait = self.save_operator_art(op, cx);
                        Button::new(("save-operator-card", index)).ghost().compact().w_full().h_auto().min_h(px(88.)).p_3()
                            .min_w_0().rounded(px(16.)).justify_start().bg(p.surface)
                            .tooltip(format!("{name} · {}", op.active_id())).disabled(instance.is_none())
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if ui.matches_save_source() && ui.saves.library.display_revision() == revision {
                                    ui.saves.library.operator_detail = instance;
                                    ui.saves.library.detail_from_status = false;
                                    cx.notify();
                                }
                            }))
                            .child(div().flex().min_w_0().gap_2().items_center()
                                .child(crate::game_ui::operator_thumb(portrait.image, p, 60.).rounded(px(14.)))
                                .child(div().min_w_0().flex().flex_col().items_start()
                                    .child(div().w_full().truncate().text_sm().text_color(p.text)
                                        .font_weight(FontWeight::SEMIBOLD).child(name.to_owned()))
                                    .when_some(branch, |card, branch| card.child(div().w_full().truncate()
                                        .text_xs().text_color(p.muted).child(branch.to_owned())))
                                    .child(div().text_xs().text_color(p.accent)
                                        .child(format!("精英 {} · Lv.{}", number(op.phase), number(op.level))))
                                    .when(portrait.reference, |card| card.child(
                                        div().text_xs().text_color(p.muted).child("本机参考")))))
                    }))
        };
        let pager = self.save_page_controls(Tab::Operators, page, pages, matches.len(),
            v.operator_count.unwrap_or(v.operators.len()), cx);
        self.collection_frame(Tab::Operators, v, source, controls, grid, pager, cx)
    }
}
