use super::*;

pub(super) struct Operators {
    query: Search,
    selected: String,
}

fn name<'a>(entry: &'a Value, id: &'a str) -> &'a str {
    entry["name"].as_str().unwrap_or(id)
}

impl Operators {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let query = Search::new(
            "输入干员名或 ID 搜索并加入本局", 4, |app| Some(&mut Rogue::current(app)?.operators.query), w, cx,
        );
        Self { query, selected: String::new() }
    }

    fn search(&self, chars: &Value, catalog: &Value, p: Palette, cx: &Context<Console>) -> Div {
        let term = self.query.term(cx);
        let mut body = col().gap(px(6.)).child(Input::new(&self.query.input));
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
            return body.child(label(tr("未找到可加入的干员"), 13., p.muted));
        }
        let (page, results) = self.query.page(results);
        for (i, (id, entry)) in results {
            let title = name(entry, id);
            let mut line = row().gap(px(6.)).child(
                label(format!("{title}  ·  {id}"), 13., p.text).truncate().flex_1(),
            );
            if chars.as_object().into_iter().flatten().any(|(_, op)| op["charId"] == id.as_str()) {
                line = line.child(label(tr("已入队"), 13., p.muted));
            } else {
                for (key, text) in [("owned", tr("按账号加入")), ("preset", tr("按预设加入"))] {
                    if key == "owned" && entry["owned"] != true {
                        continue;
                    }
                    let action = json!({"kind":"operators","op":"add","charId":id,"source":key});
                    let preview = on_preview(Console::preview_run_action, format!("{text} · {title}"), action);
                    line = line.child(command((key, i), "", text, key == "owned", p, cx, preview));
                }
            }
            body = body.child(line);
        }
        if page.pages > 1 {
            let count = tr_format!("第 {} / {} 页", "Page {} / {}", page.index + 1, page.pages);
            let footer = row().gap(px(6.)).child(label(count, 13., p.muted).flex_1());
            body = body.child(page.buttons(footer, ["operator-prev", "operator-next"], p, cx));
        }
        body
    }

    pub(super) fn render(&self, current: &Value, catalog: &Value, p: Palette, cx: &Context<Console>) -> Div {
        let chars = &current["troop"]["chars"];
        let members = &catalog["members"];
        let mut entries: Vec<_> = chars.as_object().into_iter().flatten().collect();
        entries.sort_by_key(|(inst, _)| inst.parse::<i64>().ok());
        let mut body = col().gap(px(9.))
            .child(div().text_size(px(13.)).text_color(p.muted).child(tr("只调整本局队伍，不增减希望，也不改变账号练度。")))
            .child(self.search(chars, &catalog["recruits"], p, cx));
        let Some(&(inst, op)) = entries.iter().find(|(id, _)| *id == &self.selected).or_else(|| entries.last())
            else { return body.child(label(tr("队伍暂无干员"), 14., p.muted)) };
        let mut roster = row().gap(px(6.)).flex_wrap();
        for (i, (key, member)) in entries.into_iter().enumerate() {
            let selected = key == inst;
            let text = format!("#{key}  {}", name(&members[key], string(&member["charId"])));
            let key = key.clone();
            roster = roster.child(click(
                ("run-member", i),
                choice(text, selected, p),
                cx,
                move |app, _, _| {
                    if let Some(form) = Rogue::current(app) {
                        form.operators.selected = key.clone();
                    }
                },
            ));
        }
        let id = string(&op["charId"]);
        let member = &members[inst];
        let title = name(member, id);
        let button = |key: &'static str, index: usize, text: &'static str, active: bool,
                      operation: &'static str, value: i64, detail: String| {
            let action = json!({"kind":"operators","op":operation,"inst":inst,"index":index,"value":value});
            let preview = on_preview(Console::preview_run_action, format!("{title} · {detail}"), action);
            command((key, index), "", text, active, p, cx, preview)
        };
        let heading = row().gap(px(6.))
            .child(bold(format!("{title}  ·  Lv.{}  ·  {id}", op["level"]), 14., p.text).truncate().flex_1())
            .child(button("operator-remove", 0, tr("移出队伍"), false, "remove", 0, tr("移出队伍").into()));
        body = body.child(roster).child(heading);
        let mut phase = row().gap(px(6.)).flex_wrap();
        let Some(max_phase) = member["phase"].as_u64() else {
            return body.child(label(tr("缺少本局干员的职业或精英阶段资料"), 13., p.muted));
        };
        for (i, text) in [tr("未精英化"), tr("精一"), tr("精二")].into_iter().enumerate() {
            if i as u64 <= max_phase {
                phase = phase.child(button("operator-phase", i, text, op["evolvePhase"] == i as i64,
                    "phase", i as i64, tr_format!("{text}满级", "{text} max")));
            }
        }
        body = body.child(phase.child(label(tr("设为对应阶段满级，降阶将清除专精。"), 13., p.muted)));
        let profile = dtnext_ops::save_overview::active_profile(op)
            .map(|(_, profile)| profile)
            .unwrap_or(&Value::Null);
        let Some(skills) = profile["skills"].as_array().filter(|rows| !rows.is_empty()) else {
            return body.child(label(tr("该干员没有技能"), 13., p.muted));
        };
        let mut levels = row().gap(px(5.)).flex_wrap().child(label(tr("技能等级"), 13., p.muted));
        let Some(cap) = member["skillCap"].as_i64() else {
            return body.child(label(tr("缺少当前阶段的技能解锁条件"), 13., p.muted));
        };
        for (i, text) in ["1", "2", "3", "4", "5", "6", "7"].into_iter().take(cap as usize).enumerate() {
            let level = i as i64 + 1;
            levels = levels.child(button("operator-level", i, text, op["mainSkillLvl"] == level,
                "level", level, tr_format!("技能等级 {level}", "Skill level {level}")));
        }
        body = body.child(levels);
        for (index, skill) in skills.iter().enumerate() {
            let key = string(&skill["skillId"]);
            let definition = &member["skills"][key];
            let name = name(definition, key);
            let mut line = row().gap(px(6.)).child(
                label(format!("{}  ·  {name}", index + 1), 13., p.text).truncate().flex_1(),
            );
            if skill["unlock"] == true || skill["unlock"] == 1 {
                let selected = profile["defaultSkillIndex"] == index as i64;
                line = line.child(button("operator-default", index, if selected { tr("默认技能") } else { tr("设为默认") },
                    selected, "skill", index as i64, tr_format!("默认技能改为 {name}", "Set {name} as the default skill")));
                if op["evolvePhase"] == 2 {
                    let mastery = skill["specializeLevel"].as_i64().unwrap_or_default();
                    let limit = definition["masteryCap"].as_i64();
                    if mastery > 0 && let Some(max) = limit {
                        let target = if op["mainSkillLvl"] == cap { (mastery - 1).min(max) } else { 0 };
                        line = line.child(button("operator-less", index, "−", false, "mastery", target,
                            tr_format!("{name} 专精 {target}", "{name} mastery {target}")));
                    }
                    let detail = match limit {
                        Some(0) if mastery == 0 => tr("当前不可专精").to_owned(),
                        Some(max) => tr_format!("专精 {mastery} / {max}", "Mastery {mastery} / {max}"),
                        None => tr_format!("专精 {mastery} · 缺少解锁条件", "Mastery {mastery} · Unlock conditions missing"),
                    };
                    line = line.child(label(detail, 13., p.muted));
                    if limit.is_some_and(|max| mastery < max) && op["mainSkillLvl"] == cap {
                        line = line.child(button("operator-more", index, "＋", false, "mastery", mastery + 1,
                            tr_format!("{name} 专精 {}", "{name} mastery {}", mastery + 1)));
                    }
                }
            } else {
                line = line.child(label(tr("未解锁"), 13., p.muted));
            }
            body = body.child(line);
        }
        body
    }
}
