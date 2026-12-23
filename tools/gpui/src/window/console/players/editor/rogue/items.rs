use super::*;
use gpui_component::input::InputEvent;

const SECTIONS: &[(&str, &str)] = &[
    ("relic", "藏品"),
    ("recruit", "招募券"),
    ("trap", "战术道具"),
    ("exploreTool", "探索工具"),
    ("consumable", "消耗品"),
    ("copper", "通宝"),
];

pub(super) struct Items {
    section: &'static str,
    query: Entity<InputState>,
    count: Entity<InputState>,
    coin: String,
    page: usize,
}

impl Items {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let query = field("按名称或 ID 搜索本主题物品", w, cx);
        cx.subscribe(&query, |app, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(form) = Rogue::current(app)
            {
                form.items.page = 0;
                cx.notify();
            }
        })
        .detach();
        let count = cx.new(|c| InputState::new(w, c).default_value("1"));
        Self { section: "relic", query, count, coin: String::new(), page: 0 }
    }

    pub(super) fn render(&self, current: &Value, catalog: &Value, p: Palette, cx: &Context<Console>) -> Div {
        const PAGE_SIZE: usize = 6;
        let key = self.section;
        let held = &current["inventory"][key];
        let choices = &catalog[key];
        let mut tabs = row().flex_wrap().gap(px(6.));
        for &(section, title) in SECTIONS {
            if section != key
                && catalog[section].is_null()
                && current["inventory"][section].as_object().is_none_or(|items| items.is_empty())
            {
                continue;
            }
            tabs = tabs.child(command(section, "", title, key == section, p, cx, move |app, w, c| {
                if let Some(form) = Rogue::current(app) {
                    form.items.section = section;
                    form.items.page = 0;
                    form.items.query.update(c, |input, c| input.set_value("", w, c));
                }
            }));
        }
        let stack = matches!(key, "exploreTool" | "consumable");
        let mut search = row().gap(px(8.)).child(div().flex_1().child(Input::new(&self.query)));
        if stack {
            search = search
                .child(label("目标数量", 13., p.muted))
                .child(div().w(px(100.)).child(Input::new(&self.count)));
        }
        let hint = match key {
            "relic" => "仅修改持有状态，不补发或扣回一次性奖励。藏品形态随本局难度确定。",
            "recruit" => "发券后生成本局招募待办。放弃会关闭该券，保留处理记录。",
            "trap" => "本局只有一个战术道具栏，装备新道具会替换原道具。",
            "copper" => {
                "先选择钱袋中的位置，再从下方替换通宝。新通宝从初始层数和倒计时开始，不触发获得或失去奖励。"
            }
            _ => "添加和设置均使用目标数量。移除会删除整组物品。",
        };
        let mut body = col()
            .gap(px(7.))
            .child(tabs)
            .child(search)
            .child(div().text_size(px(13.)).text_color(p.muted).child(hint));
        let mut entries = Vec::new();
        if key == "copper" {
            let bag = &current["module"]["copper"]["bag"];
            let mut slots = row().gap(px(6.)).flex_wrap();
            for (i, (slot, item)) in bag.as_object().into_iter().flatten().enumerate() {
                let id = string(&item["id"]);
                let name = choices[id].as_str().unwrap_or(id);
                let active = slot == &self.coin;
                let slot = slot.clone();
                slots = slots.child(click(
                    ("coin-slot", i),
                    row()
                        .h(px(32.))
                        .px(px(9.))
                        .rounded(px(8.))
                        .bg(if active { p.primary } else { p.surface })
                        .child(bold(
                            format!("{slot} · {name}"),
                            13.,
                            if active { p.on_primary } else { p.accent },
                        )),
                    cx,
                    move |app, _, _| {
                        if let Some(form) = Rogue::current(app) {
                            form.items.coin = slot.clone();
                        }
                    },
                ));
            }
            body = body.child(slots);
            if bag.get(&self.coin).is_none() {
                return body.child(label("请选择要替换的通宝位置", 13., p.muted));
            }
        } else if key == "trap" {
            if let Some(id) = held["id"].as_str() {
                entries.push((id, id, "已装备".to_owned()));
            }
        } else {
            for (slot, item) in held.as_object().into_iter().flatten() {
                let id = if key == "consumable" { slot.as_str() } else { string(&item["id"]) };
                if key != "consumable" && choices[id].is_null() {
                    continue;
                }
                let status = match key {
                    "recruit" => match item["state"].as_i64() {
                        Some(0) => format!("{slot} · 未使用"),
                        Some(1) => format!("{slot} · 招募中"),
                        _ => continue,
                    },
                    "consumable" => format!("× {item}"),
                    "exploreTool" => format!("{slot} · × {}", item["count"]),
                    _ if item["used"] == true => format!("{slot} · 已用"),
                    _ => item["layer"].as_i64().map_or_else(|| slot.clone(), |n| format!("{slot} · {n} 层")),
                };
                entries.push((id, slot.as_str(), status));
            }
        }
        let owned = entries.iter().map(|&(id, _, _)| id).collect::<std::collections::HashSet<_>>();
        for id in choices.as_object().into_iter().flatten().map(|(id, _)| id.as_str()) {
            if !owned.contains(id) {
                entries.push((id, "", String::new()));
            }
        }
        let term = self.query.read(cx).value().trim().to_ascii_lowercase();
        entries.retain(|(id, slot, _)| {
            term.is_empty()
                || slot.contains(&term)
                || id.to_ascii_lowercase().contains(&term)
                || string(&choices[*id]).to_ascii_lowercase().contains(&term)
        });
        if entries.is_empty() {
            return body.child(label("没有匹配的本局物品", 13., p.muted));
        }
        let pages = entries.len().div_ceil(PAGE_SIZE);
        let page = self.page.min(pages - 1);
        let total = entries.len();
        for (i, (id, slot, status)) in entries.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE).enumerate() {
            let name = choices[id].as_str().unwrap_or(id);
            let mut line = row().gap(px(8.)).child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(bold(name.to_owned(), 14., p.text).truncate())
                    .child(label(id.to_owned(), 12., p.muted).truncate()),
            );
            if !slot.is_empty() {
                let remove = if key == "recruit" { "放弃" } else { "移除" };
                let title = format!("{remove} {name} · {slot}");
                let action = json!({"kind":"items","section":key,"op":"remove","id":id,"slot":slot});
                line = line.child(label(status, 13., p.accent)).child(command(
                    ("item-remove", i),
                    "",
                    remove,
                    false,
                    p,
                    cx,
                    move |app, w, c| {
                        app.preview_run_action(title.clone(), action.clone(), w, c);
                    },
                ));
            }
            if key == "copper" {
                let old = string(&current["module"]["copper"]["bag"][&self.coin]["id"]);
                if id == old {
                    line = line.child(label("当前通宝", 13., p.accent));
                } else {
                    let title = format!("将 {} 的通宝替换为 {name}", self.coin);
                    let action = json!({"kind":"items","section":key,"op":"replace","id":id,"slot":self.coin});
                    line =
                        line.child(command(("coin-edit", i), "", "替换", false, p, cx, move |app, w, c| {
                            app.preview_run_action(title.clone(), action.clone(), w, c);
                        }));
                }
            } else if slot.is_empty() || stack || key == "recruit" {
                let caption = match key {
                    "recruit" => "发券",
                    "trap" if held.is_object() => "替换",
                    "trap" => "装备",
                    _ if !slot.is_empty() => "设置",
                    _ => "添加",
                };
                let op = if stack && !slot.is_empty() { "set" } else { "add" };
                let action = json!({"kind":"items","section":key,"op":op,"id":id,"slot":slot});
                let title = format!("{caption} {name}");
                let count = self.count.clone();
                line = line.child(command(("item-edit", i), "", caption, false, p, cx, move |app, w, c| {
                    let mut action = action.clone();
                    let mut title = title.clone();
                    if stack {
                        let n = count.read(c).value().trim().parse::<i64>().ok();
                        action["count"] = json!(n);
                        if let Some(n) = n {
                            title.push_str(&format!(" × {n}"));
                        }
                    }
                    app.preview_run_action(title, action, w, c);
                }));
            }
            body = body.child(line);
        }
        let mut footer = row()
            .gap(px(6.))
            .child(label(format!("共 {total} 项 · 第 {} / {pages} 页", page + 1), 13., p.muted).flex_1());
        for (name, target) in
            [("上一页", page.checked_sub(1)), ("下一页", (page + 1 < pages).then_some(page + 1))]
        {
            if let Some(target) = target {
                footer = footer.child(command(name, "", name, false, p, cx, move |app, _, _| {
                    if let Some(form) = Rogue::current(app) {
                        form.items.page = target;
                    }
                }));
            }
        }
        body.child(footer)
    }
}
