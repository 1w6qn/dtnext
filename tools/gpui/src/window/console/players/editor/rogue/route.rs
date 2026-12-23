use super::*;

pub(super) struct Route {
    selected: Option<(i64, String)>,
    elite: bool,
}

fn hidden(node: &Value) -> bool {
    node["visibility"].as_i64().is_some_and(|v| v != 0) || node["type"] == 256
}

fn name(node: &Value) -> &'static str {
    if hidden(node) {
        return "迷雾";
    }
    match node["type"].as_i64() {
        Some(1) => "普通作战",
        Some(2) => "紧急作战",
        Some(4) => "首领",
        Some(8 | 4096 | 2097152) => "商店",
        Some(16) => "休整",
        Some(32) => "不期而遇",
        Some(64) => "宝箱",
        Some(128) => "娱乐",
        Some(512) => "许愿",
        Some(1024) => "献祭",
        Some(2048) => "任务",
        Some(8192) => "通道",
        Some(32768 | 65536) => "剧情",
        Some(262144) => "对决",
        Some(8388608) => "出口",
        Some(268435456) => "空地",
        _ => "特殊",
    }
}

fn coord(pos: &Value) -> String {
    format!("({},{})", pos["x"], pos["y"])
}

fn note(text: &'static str, p: Palette) -> Div {
    div().text_color(p.muted).text_size(px(13.)).child(text)
}

fn option(text: String, selected: bool, p: Palette) -> Div {
    row().h(px(30.)).px(px(9.)).rounded(px(7.)).bg(if selected { p.primary } else { p.surface }).child(label(
        text,
        13.,
        if selected { p.on_primary } else { p.accent },
    ))
}

impl Route {
    pub(super) fn new(_w: &mut Window, _cx: &mut Context<Console>) -> Self {
        Self { selected: None, elite: false }
    }

    fn difficulty(current: &Value, catalog: &Value, ready: bool, p: Palette, cx: &Context<Console>) -> Div {
        let game = &current["game"];
        let mut body = col().gap(px(9.)).child(summary(
            current,
            &[("/game/modeGrade", "当前难度"), ("/game/equivalentGrade", "等效难度")],
            p,
        ));
        if !ready {
            body = body.child(note("完成当前事件并回到地图后，可调整难度、节点与连线。", p));
        } else if game["mode"] != "NORMAL" {
            body = body.child(note("仅常规探索可调整难度。", p));
        } else if list(&catalog["grades"]).is_empty() {
            body = body.child(note("当前内容包没有开放的常规难度。", p));
        } else {
            let mut grades = row().gap(px(5.)).flex_wrap();
            for (i, grade) in list(&catalog["grades"]).iter().filter_map(Value::as_i64).enumerate() {
                let active = game["modeGrade"] == grade;
                let button = option(grade.to_string(), active, p);
                if active {
                    grades = grades.child(button);
                } else {
                    grades = grades.child(click(("route-grade", i), button, cx, move |app, w, c| {
                        app.preview_run_action(
                            format!("将本局难度改为 {grade}"),
                            json!({
                                "kind":"route", "op":"grade", "grade":grade
                            }),
                            w,
                            c,
                        );
                    }));
                }
            }
            body = body.child(grades).child(note("影响后续规则和结算，保留开局资源与已生成地图。", p));
            if game["theme"] == "rogue_3" {
                body = body.child(note("变更难度会按现有坍缩值重新计算等级与范式。", p));
            }
        }
        body
    }

    pub(super) fn render(&self, current: &Value, catalog: &Value, p: Palette, cx: &Context<Console>) -> Div {
        let game = &current["game"];
        let player = &current["player"];
        let cursor = &player["cursor"];
        let ready = player["state"] == "WAIT_MOVE" && list(&player["pending"]).is_empty();
        let mut body = Self::difficulty(current, catalog, ready, p, cx);
        let Some(zone) = cursor["zone"].as_i64().filter(|z| *z > 0) else {
            return body.child(note("尚未进入地图。", p));
        };
        let floor = &current["map"]["zones"][zone.to_string()];
        let Some(nodes) = floor["nodes"].as_object() else {
            return body.child(note("当前区域没有节点。", p));
        };
        let zone_id = string(&floor["id"]);
        let grid = game["theme"] == "rogue_6";
        let mut ordered: Vec<_> = nodes.iter().collect();
        ordered.sort_by_key(|(_, n)| (n["pos"]["x"].as_i64(), n["pos"]["y"].as_i64()));
        let here = &cursor["position"];
        let selected = self
            .selected
            .as_ref()
            .filter(|(z, id)| *z == zone && nodes.contains_key(id))
            .map(|(_, id)| id)
            .or_else(|| ordered.iter().find(|(_, n)| &n["pos"] == here).map(|(id, _)| *id))
            .or_else(|| ordered.first().map(|(id, _)| *id));
        let Some(selected) = selected else {
            return body.child(note("当前区域没有节点。", p));
        };
        body = body.child(bold(format!("当前区域  ·  {zone_id}"), 14., p.accent));
        let cells = &current["module"]["gridZone"]["zones"][zone_id]["nodes"];
        let mut choices = row().flex_wrap().gap(px(5.));
        for (i, &(id, node)) in ordered.iter().enumerate() {
            let active = id == selected;
            let visited = node.get("fts").is_some() || (grid && cells[id]["state"] == 2);
            let status = if &node["pos"] == here {
                "当前 "
            } else if visited {
                "已访 "
            } else {
                ""
            };
            let title = format!("{status}{} {}", coord(&node["pos"]), name(node));
            let key = id.clone();
            choices = choices.child(click(("route-choice", i), option(title, active, p), cx, move |app, _, _| {
                if let Some(form) = Rogue::current(app) {
                    form.route.selected = Some((zone, key.clone()));
                }
            }));
        }
        let node = &nodes[selected];
        let pos = &node["pos"];
        let stage = if hidden(node) { "" } else { string(&node["stage"]) };
        let stage_name = string(&catalog["stages"][node["type"].to_string()][stage]);
        let edges = list(&node["next"]);
        let targets = edges
            .iter()
            .map(|e| format!("{}{}", coord(e), if e["key"] == true { " 锁" } else { "" }))
            .collect::<Vec<_>>()
            .join("、");
        body = body
            .child(choices)
            .child(bold(format!("{} {}  {stage_name}  {stage}", coord(pos), name(node)), 14., p.text))
            .child(label(format!("通向  {}", if targets.is_empty() { "无" } else { &targets }), 13., p.muted));
        if !ready {
            return body;
        }
        if catalog["zone"] != zone {
            return body.child(note("特殊区域仅供查看。", p));
        }
        let at_cursor = pos == here;
        let x = pos["x"].as_i64();
        if node["zone_end"] == true || (!at_cursor && node.get("fts").is_some()) || (!grid && x < here["x"].as_i64()) {
            return body.child(note("层尾与已经过的节点仅供查看。", p));
        }
        let cell = &cells[selected];
        let can_replace = !at_cursor
            && !hidden(node)
            && (matches!(node["type"].as_i64(), Some(1 | 2)) || (!grid && node["type"] == 32))
            && (!grid
                || (cell["state"] == 0
                    && cell["content"].as_object().is_some_and(|c| c.is_empty())
                    && !stage.ends_with("_dlc1")));
        if can_replace {
            body = body.child(self.replacements(catalog, selected, node, grid, p, cx));
        } else if !grid {
            body = body.child(note("仅可替换未访问且可见的普通作战、紧急作战或不期而遇。", p));
        }
        if grid {
            return body.child(note("黑流树海保留固定网格，仅支持修改主图可见、未触发的普通作战与紧急作战。", p));
        }
        let mut links = row().flex_wrap().gap(px(6.));
        for (i, &(id, target)) in ordered.iter().enumerate() {
            let to = &target["pos"];
            let edge = edges.iter().find(|e| e["x"] == to["x"] && e["y"] == to["y"]);
            let vertical_unlock = to["x"] == pos["x"] && edge.is_some_and(|e| e["key"] == true);
            if (!vertical_unlock && to["x"].as_i64() != x.and_then(|x| x.checked_add(1))) || target.get("fts").is_some()
            {
                continue;
            }
            let (op, title) = match edge {
                None => ("connect", "连通"),
                Some(e) if e["key"] == true => ("unlock", "解锁"),
                Some(_) => ("disconnect", "断开"),
            };
            let text = format!("{title} {}", coord(to));
            let action = json!({"kind":"route", "op":op, "zone":zone, "node":selected, "to":id});
            let preview = format!("{title} {} → {}", coord(pos), coord(to));
            links = links.child(click(("route-edge", i), option(text, false, p), cx, move |app, w, c| {
                app.preview_run_action(preview.clone(), action.clone(), w, c)
            }));
        }
        body.child(links)
            .child(note("可解锁单向通路或改动下一列连线。断开后须保留起点的免费前进路线和目标的免费入口。", p))
    }

    fn replacements(
        &self,
        catalog: &Value,
        selected: &str,
        node: &Value,
        grid: bool,
        p: Palette,
        cx: &Context<Console>,
    ) -> Div {
        let zone = &catalog["zone"];
        let pos = &node["pos"];
        let stage = string(&node["stage"]);
        let mut controls = row().gap(px(6.)).flex_wrap();
        for (elite, title) in [(false, "普通作战"), (true, "紧急作战")] {
            controls = controls.child(command(title, "", title, self.elite == elite, p, cx, move |app, _, _| {
                if let Some(form) = Rogue::current(app) {
                    form.route.elite = elite;
                }
            }));
        }
        if !grid && node["type"] != 32 {
            let action = json!({"kind":"route", "op":"node", "zone":zone, "node":selected, "type":32});
            let at = coord(pos);
            controls =
                controls.child(command("route-incident", "", "改为不期而遇", false, p, cx, move |app, w, c| {
                    app.preview_run_action(format!("将 {at} 改为不期而遇"), action.clone(), w, c)
                }));
        }
        let ty = if self.elite { 2 } else { 1 };
        let body = col().gap(px(6.)).child(controls);
        if let Some(pool) = catalog["stages"][ty.to_string()].as_object() {
            let mut stages = row().flex_wrap().gap(px(6.));
            for (i, (id, value)) in pool.iter().enumerate() {
                let title = value.as_str().unwrap_or(id);
                let button = option(title.to_owned(), stage == id, p);
                if stage == id {
                    stages = stages.child(button);
                } else {
                    let action =
                        json!({"kind":"route", "op":"node", "zone":zone, "node":selected, "type":ty, "stage":id});
                    let preview = format!("将 {} 改为 {title} · {id}", coord(pos));
                    stages = stages.child(click(("route-stage", i), button, cx, move |app, w, c| {
                        app.preview_run_action(preview.clone(), action.clone(), w, c);
                    }));
                }
            }
            body.child(stages)
        } else {
            body.child(note("本层没有此类作战关卡。", p))
        }
    }
}
