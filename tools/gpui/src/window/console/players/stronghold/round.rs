use super::*;
use gpui_component::input::InputEvent;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Overview,
    Units,
    Gear,
    Shop,
    Bonds,
}

pub(super) struct RoundEditor {
    page: Page,
    query: Entity<InputState>,
    amount: Entity<InputState>,
    offset: usize,
    unit: Option<i64>,
    gear: Option<i64>,
    slot: Option<i64>,
}

fn current(app: &mut Console) -> Option<&mut RoundEditor> {
    Some(&mut app.players.stronghold.as_mut()?.round)
}

fn note(text: impl Into<SharedString>, p: Palette) -> Div {
    div().text_size(px(13.)).text_color(p.muted).child(text.into())
}

fn pill(title: String, selected: bool, p: Palette) -> Div {
    row()
        .h(px(32.))
        .px(px(9.))
        .rounded(px(7.))
        .bg(if selected { p.primary } else { p.surface })
        .child(bold(title, 13., if selected { p.on_primary } else { p.accent }).truncate())
}

fn operation(
    id: impl Into<ElementId>,
    caption: &'static str,
    title: String,
    action: Value,
    p: Palette,
    cx: &Context<Console>,
) -> Stateful<Div> {
    command(id, "", caption, false, p, cx, move |app, w, c| {
        app.preview_round(title.clone(), action.clone(), w, c);
    })
}

fn unit_name(unit: &Value) -> String {
    let rank = if unit["elite"] == true { "精锐·" } else { "" };
    format!("{rank}{} #{}", string(&unit["label"]), unit["id"])
}

const PAGE_SIZE: usize = 5;

impl RoundEditor {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let query = field("输入名称或 ID 筛选", w, cx);
        cx.subscribe(&query, |app, _, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change)
                && let Some(view) = current(app)
            {
                view.offset = 0;
                c.notify();
            }
        })
        .detach();
        Self {
            page: Page::Overview,
            query,
            amount: field("输入目标值", w, cx),
            offset: 0,
            unit: None,
            gear: None,
            slot: None,
        }
    }

    pub(super) fn tabs(&self, p: Palette, cx: &Context<Console>) -> Div {
        let mut tabs = row().gap(px(6.)).flex_wrap();
        for (page, title) in [
            (Page::Overview, "回合概览"),
            (Page::Units, "干员与站位"),
            (Page::Gear, "装备"),
            (Page::Shop, "局内商店"),
            (Page::Bonds, "盟约"),
        ] {
            tabs = tabs.child(command(title, "", title, self.page == page, p, cx, move |app, w, c| {
                let Some(view) = &mut app.players.stronghold else {
                    return;
                };
                if view.round.page != page {
                    view.draft = Draft::None;
                    view.round.page = page;
                    view.round.offset = 0;
                    view.round.query.update(c, |input, c| input.set_value("", w, c));
                    view.round.amount.update(c, |input, c| input.set_value("", w, c));
                }
            }));
        }
        tabs
    }

    pub(super) fn render(&self, data: &Value, p: Palette, cx: &Context<Console>) -> Option<Div> {
        Some(match self.page {
            Page::Overview => return None,
            Page::Units => self.units(&data["units"], p, cx),
            Page::Gear => self.gear(data, p, cx),
            Page::Shop => self.shop(&data["shop"], p, cx),
            Page::Bonds => self.bonds(&data["bonds"], p, cx),
        })
    }

    fn matching<'a>(&self, rows: impl Iterator<Item = &'a Value>, cx: &Context<Console>) -> Vec<&'a Value> {
        let term = self.query.read(cx).value().trim().to_lowercase();
        rows.filter(|item| {
            term.is_empty()
                || ["name", "label", "chessId", "id"]
                    .iter()
                    .any(|key| string(&item[*key]).to_lowercase().contains(&term))
        })
        .collect()
    }

    fn pager(&self, total: usize, p: Palette, cx: &Context<Console>) -> (Div, usize) {
        let pages = total.div_ceil(PAGE_SIZE);
        let index = self.offset.min(pages.saturating_sub(1));
        let mut footer = row().gap(px(6.)).child(
            label(
                if pages == 0 {
                    "没有匹配的记录".to_owned()
                } else {
                    format!("共 {total} 项　{} / {pages}", index + 1)
                },
                13.,
                p.muted,
            )
            .flex_1(),
        );
        for (title, pos) in
            [("上一页", index.checked_sub(1)), ("下一页", (index + 1 < pages).then_some(index + 1))]
        {
            if let Some(pos) = pos {
                footer = footer.child(command(title, "", title, false, p, cx, move |app, _, _| {
                    if let Some(view) = current(app) {
                        view.offset = pos;
                    }
                }));
            }
        }
        (footer, index * PAGE_SIZE)
    }

    fn catalog(&self, rows: &Value, slot: Option<&Value>, p: Palette, cx: &Context<Console>) -> Div {
        let choices = self.matching(
            list(rows).iter().filter(|v| {
                slot.is_none_or(|s| s["chessType"] == v["chessType"] && s["chessId"] != v["chessId"])
            }),
            cx,
        );
        let (footer, start) = self.pager(choices.len(), p, cx);
        let mut body = col().gap(px(6.)).child(Input::new(&self.query));
        for (i, item) in choices.into_iter().skip(start).take(PAGE_SIZE).enumerate() {
            let id = &item["chessId"];
            let name = item["name"].as_str().unwrap_or_else(|| string(&item["label"]));
            let (caption, title, action) = if let Some(slot) = slot {
                (
                    "替换",
                    format!("将商品 #{} 换为 {name}", slot["slotId"]),
                    json!({"kind":"shop","op":"replace","slotId":slot["slotId"],"chessId":id}),
                )
            } else {
                let kind = if self.page == Page::Units { "unit" } else { "equip" };
                ("添加", format!("将 {name} 加入备战区"), json!({"kind":kind,"op":"add","chessId":id}))
            };
            let tier = item["tier"]
                .as_i64()
                .or_else(|| item["level"].as_i64())
                .map(|level| format!("{level} 阶 · "))
                .unwrap_or_default();
            body = body.child(
                row()
                    .gap(px(8.))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(bold(name.to_owned(), 14., p.text).truncate())
                            .child(label(format!("{tier}{}", string(id)), 12., p.muted).truncate()),
                    )
                    .child(operation(("chess-add", i), caption, title, action, p, cx)),
            );
        }
        body.child(footer)
    }

    fn units(&self, data: &Value, p: Palette, cx: &Context<Console>) -> Div {
        if data["available"] != true {
            return note("当前为特殊棋盘，返回普通棋盘后可调整干员。", p);
        }
        let owned = list(&data["owned"]);
        let mut body = col().gap(px(8.));
        if let Some(unit) = owned.iter().find(|u| u["id"].as_i64() == self.unit).or_else(|| owned.first()) {
            let id = &unit["id"];
            let mut roster = row().gap(px(5.)).flex_wrap();
            for (i, other) in owned.iter().enumerate() {
                let key = other["id"].as_i64();
                let title = format!(
                    "{} · {}",
                    if other["deployed"] == true { "在场" } else { "备战" },
                    unit_name(other)
                );
                roster = roster.child(click(
                    ("chess-unit", i),
                    pill(title, other["id"] == *id, p),
                    cx,
                    move |app, _, _| {
                        if let Some(view) = current(app) {
                            view.unit = key;
                        }
                    },
                ));
            }
            let name = unit_name(unit);
            let mut controls = row().gap(px(6.)).flex_wrap().child(bold(name.clone(), 14., p.text));
            let elite = unit["elite"] == true;
            if elite || unit["canPromote"] == true {
                let (op, title) = if elite { ("demote", "降阶") } else { ("promote", "晋升") };
                controls = controls.child(operation(
                    "chess-rank",
                    title,
                    format!("{title} {name}"),
                    json!({"kind":"unit","op":op,"id":id}),
                    p,
                    cx,
                ));
            }
            controls = controls.child(operation(
                "chess-remove",
                "移除",
                format!("移除 {name}"),
                json!({"kind":"unit","op":"remove","id":id}),
                p,
                cx,
            ));
            body = body.child(roster).child(controls);
            if unit["positioned"] == true {
                let mut dirs = row().gap(px(5.)).child(label("朝向", 13., p.muted));
                for d in 0..4 {
                    let btn = pill(d.to_string(), unit["direction"] == d, p);
                    if unit["direction"] == d {
                        dirs = dirs.child(btn);
                        continue;
                    }
                    let action =
                        json!({"kind":"unit","op":"move","id":id,"position":unit["position"],"direction":d});
                    let title = format!("将 {name} 的朝向改为 {d}");
                    dirs = dirs.child(click(("chess-dir", d as usize), btn, cx, move |app, w, c| {
                        app.preview_round(title.clone(), action.clone(), w, c)
                    }));
                }
                body = body
                    .child(dirs)
                    .child(note("选择目标格移动，已有干员时交换位置。格内编号对应上方干员。", p));
                for (key, columns) in [("battlefield", 9), ("bench", 10)] {
                    if key == "bench" {
                        body = body.child(label("备战区", 13., p.muted));
                    }
                    for cells in list(&data[key]).chunks(columns) {
                        let mut line = row().w_full().gap(px(4.));
                        for cell in cells {
                            let n = cell.as_i64().unwrap_or_default();
                            let target = owned.iter().find(|other| other["position"] == *cell);
                            let selected = unit["position"] == *cell;
                            let color = if selected {
                                p.primary
                            } else if target.is_some() {
                                p.selected
                            } else {
                                p.surface
                            };
                            let text =
                                target.map(|o| format!("#{}", o["id"])).unwrap_or_else(|| "·".to_owned());
                            let btn = row()
                                .h(px(27.))
                                .rounded(px(5.))
                                .flex_1()
                                .min_w_0()
                                .justify_center()
                                .bg(color)
                                .child(
                                    bold(text, 12., if selected { p.on_primary } else { p.accent }).truncate(),
                                );
                            if selected {
                                line = line.child(btn);
                                continue;
                            }
                            let to = if n > 0 {
                                format!("战场 ({}, {})", n >> 16, n & 65535)
                            } else {
                                format!("备战位 {}", 1 - n)
                            };
                            let title = target
                                .map(|other| format!("交换 {name} 和 {}", unit_name(other)))
                                .unwrap_or_else(|| format!("将 {name} 移至{to}"));
                            let action = json!({"kind":"unit","op":"move","id":id,"position":cell,"direction":unit["direction"]});
                            line = line.child(click(
                                ("chess-cell", (n + 10) as usize),
                                btn,
                                cx,
                                move |app, w, c| app.preview_round(title.clone(), action.clone(), w, c),
                            ));
                        }
                        body = body.child(line);
                    }
                }
            }
        }
        body.child(bold("添加干员", 14., p.accent))
            .child(note("从本局棋池添加普通干员，不扣金币，不自动合成。晋升或移除会退回装备。", p))
            .child(self.catalog(&data["catalog"], None, p, cx))
    }

    fn gear(&self, data: &Value, p: Palette, cx: &Context<Console>) -> Div {
        let items = &data["equips"];
        let owned = list(&items["owned"]);
        let units = list(&data["units"]["owned"]);
        let mut body = col().gap(px(8.)).child(bold(format!("持有装备 · {}", owned.len()), 14., p.accent));
        if let Some(item) =
            owned.iter().find(|item| item["instId"].as_i64() == self.gear).or_else(|| owned.first())
        {
            let inst = &item["instId"];
            let mut tabs = row().flex_wrap().gap(px(5.));
            for (i, entry) in owned.iter().enumerate() {
                let id = entry["instId"].as_i64();
                let title = format!("{} #{}", string(&entry["name"]), entry["instId"]);
                tabs = tabs.child(click(
                    ("gear-tab", i),
                    pill(title, entry["instId"] == *inst, p),
                    cx,
                    move |app, _, _| {
                        if let Some(view) = current(app) {
                            view.gear = id;
                        }
                    },
                ));
            }
            let name = string(&item["name"]);
            let carrier = units.iter().find(|u| u["id"] == item["charInstId"]);
            let mut controls = row().flex_wrap().gap(px(6.)).child(bold(
                carrier.map(|u| format!("佩戴者 · {}", unit_name(u))).unwrap_or_else(|| "备战区".into()),
                14.,
                p.text,
            ));
            for (op, title, show) in [
                ("unequip", "卸下", carrier.is_some()),
                ("upgrade", "升级", item["canUpgrade"] == true),
                ("remove", "移除", true),
            ] {
                if show {
                    controls = controls.child(operation(
                        op,
                        title,
                        format!("{title} {name} #{inst}"),
                        json!({"kind":"equip","op":op,"instId":inst}),
                        p,
                        cx,
                    ));
                }
            }
            body = body.child(tabs).child(controls);
            if carrier.is_none() && !units.is_empty() {
                let mut targets = row().gap(px(5.)).flex_wrap();
                for (i, unit) in units.iter().enumerate() {
                    let action = json!({"kind":"equip","op":"equip","instId":inst,"charInstId":unit["id"]});
                    let title = format!("给 {} 使用 {name}", unit_name(unit));
                    targets = targets.child(click(
                        ("gear-target", i),
                        pill(unit_name(unit), false, p),
                        cx,
                        move |app, w, c| app.preview_round(title.clone(), action.clone(), w, c),
                    ));
                }
                body = body.child(note("选择干员穿戴或使用，消耗品会按原有规则生效。", p)).child(targets);
            }
        }
        body.child(bold("添加装备", 14., p.accent))
            .child(note("直接放入装备备战区，不触发购买和合成奖励。", p))
            .child(self.catalog(&items["catalog"], None, p, cx))
    }

    fn set_amount(
        &self,
        id: impl Into<ElementId>,
        title: String,
        max: i64,
        action: Value,
        p: Palette,
        cx: &Context<Console>,
    ) -> Stateful<Div> {
        let amount = self.amount.clone();
        command(id, "", "设置", false, p, cx, move |app, w, c| {
            let Some(n) = amount.read(c).value().trim().parse::<i64>().ok().filter(|v| (0..=max).contains(v))
            else {
                return app.notice(format!("请输入 0 到 {max} 的整数"), true, c);
            };
            let mut action = action.clone();
            action["value"] = json!(n);
            app.preview_round(format!("{title} → {n}"), action, w, c);
        })
    }

    fn shop(&self, shop: &Value, p: Palette, cx: &Context<Console>) -> Div {
        if let Some(error) = shop["error"].as_str() {
            return note(error.to_owned(), p);
        }
        if shop["locked"] == true {
            return note("请先完成临时调度，再修改常规商店。", p);
        }
        let mut levels = row().flex_wrap().gap(px(5.)).child(label("商店等级", 13., p.muted));
        for level in 1..=shop["maxLevel"].as_i64().unwrap_or_default() {
            let btn = pill(level.to_string(), shop["level"] == level, p);
            if shop["level"] == level {
                levels = levels.child(btn);
                continue;
            }
            levels = levels.child(click(("shop-level", level as usize), btn, cx, move |app, w, c| {
                app.preview_round(
                    format!("将商店调整至 {level} 级"),
                    json!({"kind":"shop","op":"level","value":level}),
                    w,
                    c,
                )
            }));
        }
        let frozen = shop["frozen"] == true;
        let freeze = if frozen { "全部解冻" } else { "全部冻结" };
        let mut body = col()
            .gap(px(8.))
            .child(levels)
            .child(note(
                format!(
                    "升级费用 {} · 刷新费用 {}　调整等级会更新升级费用及商品栏位。",
                    shop["upgradePrice"], shop["refreshPrice"]
                ),
                p,
            ))
            .child(
                row()
                    .gap(px(6.))
                    .child(label(format!("免费刷新 {} 次", shop["freeRefreshCnt"]), 14., p.text))
                    .child(edit(&self.amount))
                    .child(self.set_amount(
                        "refresh-count",
                        "免费刷新次数".into(),
                        shop["maxFreeRefreshCnt"].as_i64().unwrap_or_default(),
                        json!({"kind":"shop","op":"freeRefreshCnt"}),
                        p,
                        cx,
                    )),
            )
            .child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(operation(
                        "freeze",
                        freeze,
                        freeze.into(),
                        json!({"kind":"shop","op":"frozen","value":!frozen}),
                        p,
                        cx,
                    ))
                    .child(operation(
                        "restock",
                        "重抽全店",
                        "重抽所有商品（含冻结商品），不扣金币或刷新次数".into(),
                        json!({"kind":"shop","op":"refresh"}),
                        p,
                        cx,
                    )),
            );
        let slots = list(&shop["slots"]);
        let Some(slot) = slots.iter().find(|s| s["slotId"].as_i64() == self.slot).or_else(|| slots.first())
        else {
            return body.child(note("当前商店没有商品栏位。", p));
        };
        let mut choices = row().gap(px(5.)).flex_wrap();
        for (i, s) in slots.iter().enumerate() {
            let key = s["slotId"].as_i64();
            let name = if string(&s["chessId"]).is_empty() {
                "空位".into()
            } else {
                format!(
                    "{} · {} 金币{}",
                    string(&s["name"]),
                    s["price"],
                    if s["isFrozen"] == true { " · 冻结" } else { "" }
                )
            };
            let btn = pill(format!("#{} {name}", s["slotId"]), slot["slotId"] == s["slotId"], p);
            choices = choices.child(click(("shop-good", i), btn, cx, move |app, _, _| {
                if let Some(view) = current(app) {
                    view.slot = key;
                    view.offset = 0;
                }
            }));
        }
        let kind = if slot["chessType"] == 0 { "干员" } else { "装备" };
        let mut line = row()
            .gap(px(6.))
            .child(bold(format!("替换商品 #{} · {kind}", slot["slotId"]), 14., p.accent).flex_1());
        if !string(&slot["chessId"]).is_empty() {
            line = line.child(operation(
                "shop-clear",
                "清空此栏",
                format!("清空商品 #{} · {}", slot["slotId"], string(&slot["name"])),
                json!({"kind":"shop","op":"clear","slotId":slot["slotId"]}),
                p,
                cx,
            ));
        }
        body = body.child(choices).child(line);
        body.child(self.catalog(&shop["catalog"], Some(slot), p, cx))
    }

    fn bonds(&self, bonds: &Value, p: Palette, cx: &Context<Console>) -> Div {
        let mut rows = self.matching(list(bonds).iter(), cx);
        rows.sort_by_key(|b| (b["active"] != true, b["editable"] != true));
        let (footer, start) = self.pager(rows.len(), p, cx);
        let mut body = col()
            .gap(px(8.))
            .child(Input::new(&self.query))
            .child(
                row()
                    .gap(px(8.))
                    .child(label("目标常驻层数 · 0 至 999", 13., p.muted))
                    .child(edit(&self.amount)),
            )
            .child(note("输入层数后，点击对应盟约的「设置」。生效状态由阵容决定，临时层数保持不变。", p));
        for (i, b) in rows.into_iter().skip(start).take(PAGE_SIZE).enumerate() {
            let name = string(&b["name"]);
            let active = b["active"] == true;
            let mut line = row().gap(px(6.)).child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        bold(
                            format!("{name} · {}", if active { "生效" } else { "未生效" }),
                            14.,
                            if active { p.accent } else { p.text },
                        )
                        .truncate(),
                    )
                    .child(label(
                        format!("{} 人　常驻 {} 层　临时 {} 层", b["members"], b["layers"], b["temporary"]),
                        13.,
                        p.muted,
                    )),
            );
            if b["editable"] == true {
                line = line.child(self.set_amount(
                    ("bond-set", i),
                    format!("{name} 常驻层数"),
                    999,
                    json!({"kind":"bond","id":b["id"]}),
                    p,
                    cx,
                ));
            } else {
                line = line.child(label("不可叠加", 13., p.muted));
            }
            body = body.child(line);
        }
        body.child(footer)
    }
}

impl Console {
    fn preview_round(&mut self, title: String, action: Value, w: &mut Window, cx: &mut Context<Self>) {
        let uid = self.players.uid().to_owned();
        let round = &self.players.data["roundEditor"];
        let mut payload = json!({
            "activity":round["activity"],"version":round["version"],"roundRevision":round["revision"],
            "field":"roundAction","expected":round["round"],"value":0,"action":action,
        });
        let route = self.players.route("stronghold/save");
        self.run(
            "正在预览卫戍协议回合修改",
            move |session| {
                let preview = session.post(&route, &payload)?;
                ensure!(
                    preview["uid"] == uid
                        && preview["saved"] == false
                        && preview["candidate"].is_string()
                        && preview["changes"].is_array(),
                    "服务端未返回回合预览，请确认已更新服务端"
                );
                payload["candidate"] = preview["candidate"].clone();
                payload["value"] = json!(1);
                let mut detail = format!("UID {uid} · 第 {} 回合\n\n{title}", payload["expected"]);
                let lines = list(&preview["changes"]);
                for line in lines.iter().take(8) {
                    detail.push_str(&format!("\n{}", string(line)));
                }
                if lines.len() > 8 {
                    detail.push_str(&format!("\n另有 {} 项关联变化将一并保存。", lines.len() - 8));
                }
                Ok((uid, route, payload, detail))
            },
            |app, (uid, route, payload, detail), _, _| {
                app.confirm("卫戍协议局内修改预览", detail, "确认保存", move |app, w, c| {
                    app.save_stronghold(uid, route, payload, w, c)
                });
            },
            w,
            cx,
        );
    }
}
