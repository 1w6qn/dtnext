use super::*;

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
    query: Search,
    count: Entity<InputState>,
    coin: String,
}

impl Items {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let query = Search::new(
            "按名称或 ID 搜索本主题物品", 6, |app| Some(&mut Rogue::current(app)?.items.query), w, cx,
        );
        let count = cx.new(|c| InputState::new(w, c).default_value("1"));
        Self { section: "relic", query, count, coin: String::new() }
    }

    pub(super) fn render(&self, current: &Value, catalog: &Value, p: Palette, cx: &Context<Console>) -> Div {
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
            tabs = tabs.child(command(section, "", tr(title), key == section, p, cx, move |app, w, c| {
                if let Some(form) = Rogue::current(app) {
                    form.items.section = section;
                    form.items.query.clear(w, c);
                }
            }));
        }
        let stack = matches!(key, "exploreTool" | "consumable");
        let mut search = row().gap(px(8.)).child(div().flex_1().child(Input::new(&self.query.input)));
        if stack {
            search = search
                .child(label(tr("目标数量"), 13., p.muted))
                .child(div().w(px(100.)).child(Input::new(&self.count)));
        }
        let hint = match key {
            "relic" => tr("仅修改持有状态，不补发或扣回一次性奖励。藏品形态随本局难度确定。"),
            "recruit" => tr("发券后生成本局招募待办。放弃会关闭该券，保留处理记录。"),
            "trap" => tr("本局只有一个战术道具栏，装备新道具会替换原道具。"),
            "copper" => {
                tr("先选择钱袋中的位置，再从下方替换通宝。新通宝从初始层数和倒计时开始，不触发获得或失去奖励。")
            }
            _ => tr("添加和设定均使用目标数量。移除会删除整组物品。"),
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
                    choice(format!("{slot} · {name}"), active, p),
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
                return body.child(label(tr("请选择要替换的通宝位置"), 13., p.muted));
            }
        } else if key == "trap" {
            if let Some(id) = held["id"].as_str() {
                entries.push((id, id, tr("已装备").to_owned()));
            }
        } else {
            for (slot, item) in held.as_object().into_iter().flatten() {
                let id = if key == "consumable" { slot.as_str() } else { string(&item["id"]) };
                if key != "consumable" && choices[id].is_null() {
                    continue;
                }
                let status = match key {
                    "recruit" => match item["state"].as_i64() {
                        Some(0) => tr_format!("{slot} · 未使用", "{slot} · Unused"),
                        Some(1) => tr_format!("{slot} · 招募中", "{slot} · Recruiting"),
                        _ => continue,
                    },
                    "consumable" => format!("× {item}"),
                    "exploreTool" => format!("{slot} · × {}", item["count"]),
                    _ if item["used"] == true => tr_format!("{slot} · 已用", "{slot} · Used"),
                    _ => item["layer"].as_i64().map_or_else(|| slot.clone(), |n| tr_format!("{slot} · {n} 层", "{slot} · {n} stacks")),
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
        let term = self.query.term(cx);
        entries.retain(|(id, slot, _)| {
            term.is_empty()
                || slot.contains(&term)
                || id.to_ascii_lowercase().contains(&term)
                || string(&choices[*id]).to_ascii_lowercase().contains(&term)
        });
        if entries.is_empty() {
            return body.child(label(tr("没有匹配的本局物品"), 13., p.muted));
        }
        let (page, entries) = self.query.page(entries);
        for (i, (id, slot, status)) in entries {
            let name = choices[id].as_str().unwrap_or(id);
            let mut line = row().gap(px(8.)).child(
                col()
                    .flex_1()
                    .min_w_0()
                    .child(bold(name.to_owned(), 14., p.text).truncate())
                    .child(label(id.to_owned(), 12., p.muted).truncate()),
            );
            if !slot.is_empty() {
                let remove = if key == "recruit" { tr("放弃") } else { tr("移除") };
                let title = format!("{remove} {name} · {slot}");
                let action = json!({"kind":"items","section":key,"op":"remove","id":id,"slot":slot});
                line = line.child(label(status, 13., p.accent)).child(command(
                    ("item-remove", i),
                    "",
                    remove,
                    false,
                    p,
                    cx,
                    on_preview(Console::preview_run_action, title, action),
                ));
            }
            if key == "copper" {
                let old = string(&current["module"]["copper"]["bag"][&self.coin]["id"]);
                if id == old {
                    line = line.child(label(tr("当前通宝"), 13., p.accent));
                } else {
                    let title = tr_format!("将 {} 的通宝替换为 {name}", "Replace the coin in {} with {name}", self.coin);
                    let action = json!({"kind":"items","section":key,"op":"replace","id":id,"slot":self.coin});
                    let preview = on_preview(Console::preview_run_action, title, action);
                    line = line.child(command(("coin-edit", i), "", tr("替换"), false, p, cx, preview));
                }
            } else if slot.is_empty() || stack || key == "recruit" {
                let caption = match key {
                    "recruit" => tr("发券"),
                    "trap" if held.is_object() => tr("替换"),
                    "trap" => tr("装备道具"),
                    _ if !slot.is_empty() => tr("设定"),
                    _ => tr("添加"),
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
        let count = tr_format!("共 {} 项 · 第 {} / {} 页", "{} items · Page {} / {}", page.total, page.index + 1, page.pages);
        body.child(page.footer(count, p, cx))
    }
}
