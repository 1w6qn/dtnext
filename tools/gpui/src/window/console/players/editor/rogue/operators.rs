use super::*;
use gpui_component::input::InputEvent;

pub(super) struct Operators {
    query: Entity<InputState>,
    page: usize,
    selected: String,
}

fn name<'a>(catalog: &'a Value, id: &'a str) -> &'a str {
    catalog[id]["name"].as_str().unwrap_or(id)
}

impl Operators {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let query = field("输入干员名或 ID 搜索并加入本局", w, cx);
        cx.subscribe(&query, |app, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(form) = Rogue::current(app)
            {
                form.operators.page = 0;
                cx.notify();
            }
        })
        .detach();
        Self { query, page: 0, selected: String::new() }
    }

    fn search(&self, chars: &Value, catalog: &Value, p: Palette, cx: &Context<Console>) -> Div {
        const PAGE_SIZE: usize = 4;
        let term = self.query.read(cx).value().trim().to_ascii_lowercase();
        let mut body = col().gap(px(6.)).child(Input::new(&self.query));
        if term.is_empty() {
            return body;
        }
        let mut results: Vec<_> = catalog.as_object().into_iter().flatten()
            .filter(|(id, row)| id.to_ascii_lowercase().contains(&term)
                || string(&row["name"]).to_ascii_lowercase().contains(&term))
            .collect();
        results.sort_by_key(|(id, row)| (
            !id.eq_ignore_ascii_case(&term) && !string(&row["name"]).eq_ignore_ascii_case(&term),
            row["owned"] != true,
        ));
        if results.is_empty() {
            return body.child(label("未找到可加入的干员", 13., p.muted));
        }
        let pages = results.len().div_ceil(PAGE_SIZE);
        let page = self.page.min(pages - 1);
        for (i, (id, entry)) in results.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE).enumerate() {
            let title = name(catalog, id);
            let mut line = row().gap(px(6.)).child(
                label(format!("{title}  ·  {id}"), 13., p.text).truncate().flex_1(),
            );
            if chars.as_object().into_iter().flatten().any(|(_, op)| op["charId"] == id.as_str()) {
                line = line.child(label("已入队", 13., p.muted));
            } else {
                for (key, text) in [("owned", "按账号加入"), ("preset", "按预设加入")] {
                    if key == "owned" && entry["owned"] != true {
                        continue;
                    }
                    let action = json!({"kind":"operators","op":"add","charId":id,"source":key});
                    let preview = format!("{text} · {title}");
                    line = line.child(command((key, i), "", text, key == "owned", p, cx, move |app, w, c| {
                        app.preview_run_action(preview.clone(), action.clone(), w, c);
                    }));
                }
            }
            body = body.child(line);
        }
        if pages > 1 {
            let mut footer = row().gap(px(6.)).child(
                label(format!("第 {} / {pages} 页", page + 1), 13., p.muted).flex_1(),
            );
            for (key, text, next) in [
                ("operator-prev", "上一页", page.checked_sub(1)),
                ("operator-next", "下一页", (page + 1 < pages).then_some(page + 1)),
            ] {
                if let Some(next) = next {
                    footer = footer.child(command(key, "", text, false, p, cx, move |app, _, _| {
                        if let Some(form) = Rogue::current(app) {
                            form.operators.page = next;
                        }
                    }));
                }
            }
            body = body.child(footer);
        }
        body
    }

    pub(super) fn render(&self, current: &Value, catalog: &Value, p: Palette, cx: &Context<Console>) -> Div {
        let chars = &current["troop"]["chars"];
        let mut entries: Vec<_> = chars.as_object().into_iter().flatten().collect();
        entries.sort_by_key(|(inst, _)| inst.parse::<i64>().ok());
        let mut body = col().gap(px(9.))
            .child(label("只调整本局队伍，不增减希望，也不改变账号练度。", 13., p.muted))
            .child(self.search(chars, catalog, p, cx));
        let Some(&(inst, op)) = entries.iter().find(|(id, _)| *id == &self.selected).or_else(|| entries.last())
            else { return body.child(label("队伍暂无干员", 14., p.muted)) };
        let mut roster = row().gap(px(6.)).flex_wrap();
        for (i, (key, member)) in entries.into_iter().enumerate() {
            let selected = key == inst;
            let text = format!("#{key}  {}", name(catalog, string(&member["charId"])));
            let key = key.clone();
            roster = roster.child(click(
                ("run-member", i),
                row().h(px(32.)).px(px(9.)).rounded(px(8.))
                    .bg(if selected { p.primary } else { p.surface })
                    .child(bold(text, 13., if selected { p.on_primary } else { p.accent })),
                cx,
                move |app, _, _| {
                    if let Some(form) = Rogue::current(app) {
                        form.operators.selected = key.clone();
                    }
                },
            ));
        }
        let id = string(&op["charId"]);
        let title = name(catalog, id);
        let button = |key: &'static str, index: usize, text: &'static str, active: bool,
                      operation: &'static str, value: i64, detail: String| {
            let preview = format!("{title} · {detail}");
            let action = json!({"kind":"operators","op":operation,"inst":inst,"index":index,"value":value});
            command((key, index), "", text, active, p, cx, move |app, w, c| {
                app.preview_run_action(preview.clone(), action.clone(), w, c);
            })
        };
        let heading = row().gap(px(6.))
            .child(bold(format!("{title}  ·  Lv.{}  ·  {id}", op["level"]), 14., p.text).truncate().flex_1())
            .child(button("operator-remove", 0, "移出队伍", false, "remove", 0, "移出队伍".into()));
        body = body.child(roster).child(heading);
        let mut phase = row().gap(px(6.)).flex_wrap();
        let max_phase = catalog[id]["phase"].as_u64().unwrap_or_default();
        for (i, text) in ["未精英化", "精一", "精二"].into_iter().enumerate() {
            if i as u64 <= max_phase {
                phase = phase.child(button("operator-phase", i, text, op["evolvePhase"] == i as i64,
                    "phase", i as i64, format!("{text}满级")));
            }
        }
        body = body.child(phase.child(label("设为对应阶段满级，降阶将清除专精。", 13., p.muted)));
        let template = op["currentTmpl"].as_str().filter(|s| !s.is_empty()).unwrap_or(id);
        let profile = op["tmpl"].get(template).unwrap_or(op);
        let Some(skills) = profile["skills"].as_array().filter(|rows| !rows.is_empty()) else {
            return body.child(label("该干员没有技能", 13., p.muted));
        };
        let mut levels = row().gap(px(5.)).flex_wrap().child(label("技能等级", 13., p.muted));
        let cap = catalog[id]["skillCap"].as_u64().unwrap_or(7) as usize;
        for (i, text) in ["1", "2", "3", "4", "5", "6", "7"].into_iter().take(cap).enumerate() {
            let level = i as i64 + 1;
            levels = levels.child(button("operator-level", i, text, op["mainSkillLvl"] == level,
                "level", level, format!("技能等级 {level}")));
        }
        body = body.child(levels);
        for (index, skill) in skills.iter().enumerate() {
            let key = string(&skill["skillId"]);
            let name = catalog[id]["skills"][key].as_str().unwrap_or(key);
            let mut line = row().gap(px(6.)).child(
                label(format!("{}  ·  {name}", index + 1), 13., p.text).truncate().flex_1(),
            );
            if skill["unlock"] == true || skill["unlock"] == 1 {
                let selected = profile["defaultSkillIndex"] == index as i64;
                line = line.child(button("operator-default", index, if selected { "默认技能" } else { "设为默认" },
                    selected, "skill", index as i64, format!("默认技能改为 {name}")));
                if op["evolvePhase"] == 2 {
                    let mastery = skill["specializeLevel"].as_i64().unwrap_or_default();
                    if mastery > 0 {
                        line = line.child(button("operator-less", index, "−", false, "mastery", mastery - 1,
                            format!("{name} 专精 {}", mastery - 1)));
                    }
                    line = line.child(label(format!("专精 {mastery}"), 13., p.muted));
                    if mastery < 3 && op["mainSkillLvl"] == cap as i64 {
                        line = line.child(button("operator-more", index, "＋", false, "mastery", mastery + 1,
                            format!("{name} 专精 {}", mastery + 1)));
                    }
                }
            } else {
                line = line.child(label("未解锁", 13., p.muted));
            }
            body = body.child(line);
        }
        body
    }
}
