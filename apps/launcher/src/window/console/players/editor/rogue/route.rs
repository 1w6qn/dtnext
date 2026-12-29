use super::*;
use super::map::{coord, display_name, hidden};

#[derive(Default)]
pub(super) struct Route {
    elite: bool,
}

fn option(text: String, selected: bool, p: Palette) -> Div {
    row().h(px(30.)).px(px(9.)).rounded(px(7.)).bg(if selected { p.primary } else { p.surface }).child(label(
        text,
        13.,
        if selected { p.on_primary } else { p.accent },
    ))
}

impl Route {
    fn difficulty(current: &Value, catalog: &Value, ready: bool, p: Palette, cx: &Context<Console>) -> Div {
        let game = &current["game"];
        let mut body = col().gap(px(9.)).child(summary(
            current,
            &[("/game/modeGrade", tr("当前难度")), ("/game/equivalentGrade", tr("等效难度"))],
            p,
        ));
        if !ready {
            body = body.child(note(tr("完成当前事件并回到地图后，可调整难度、节点与连线。"), p));
        } else if game["mode"] != "NORMAL" {
            body = body.child(note(tr("仅常规探索可调整难度。"), p));
        } else if list(&catalog["grades"]).is_empty() {
            body = body.child(note(tr("当前内容包没有开放的常规难度。"), p));
        } else {
            let mut grades = row().gap(px(5.)).flex_wrap();
            for (i, grade) in list(&catalog["grades"]).iter().filter_map(Value::as_i64).enumerate() {
                let active = game["modeGrade"] == grade;
                let button = option(grade.to_string(), active, p);
                if active {
                    grades = grades.child(button);
                } else {
                    let preview = on_preview(
                        Console::preview_run_action,
                        tr_format!("将本局难度改为 {grade}", "Change run difficulty to {grade}"),
                        json!({"kind":"route", "op":"grade", "grade":grade}),
                    );
                    grades = grades.child(click(("route-grade", i), button, cx, preview));
                }
            }
            body = body.child(grades).child(note(tr("影响后续规则和结算，保留开局资源与已生成地图。"), p));
            if game["theme"] == "rogue_3" {
                body = body.child(note(tr("变更难度会按现有坍缩值重新计算等级与范式。"), p));
            }
        }
        body
    }

    pub(super) fn render(
        &self,
        current: &Value,
        catalog: &Value,
        map: &map::Preview,
        p: Palette,
        cx: &Context<Console>,
    ) -> Div {
        let player = &current["player"];
        let cursor = &player["cursor"];
        let ready = player["state"] == "WAIT_MOVE" && list(&player["pending"]).is_empty();
        let (preview, floor) = map.render(current, catalog, p, cx);
        let mut body = Self::difficulty(current, catalog, ready, p, cx).child(preview);
        let Some(floor) = floor else { return body };
        let zone = floor.zone;
        if cursor["zone"] != zone {
            return body.child(note(tr("仅可编辑当前区域的节点与连线。"), p));
        }
        if !ready {
            return body;
        }
        if catalog["zone"] != zone {
            return body.child(note(tr("特殊区域仅供查看。"), p));
        }
        let grid = current["game"]["theme"] == "rogue_6";
        let (selected, node) = floor.selected;
        let here = &cursor["position"];
        let pos = &node["pos"];
        let at_cursor = pos == here;
        let x = pos["x"].as_i64();
        if node["zone_end"] == true || (!at_cursor && node.get("fts").is_some()) || (!grid && x < here["x"].as_i64()) {
            return body.child(note(tr("层尾与已经过的节点仅供查看。"), p));
        }
        let cell = &floor.cells[selected];
        let can_replace = !at_cursor
            && !hidden(node)
            && (matches!(node["type"].as_i64(), Some(1 | 2)) || (!grid && node["type"] == 32))
            && (!grid
                || (cell["state"] == 0
                    && cell["content"].as_object().is_some_and(|c| c.is_empty())
                    && !string(&node["stage"]).ends_with("_dlc1")));
        if can_replace {
            body = body.child(self.replacements(catalog, selected, node, grid, p, cx));
        } else if !grid {
            body = body.child(note(tr("仅可替换未访问且可见的普通作战、紧急作战或不期而遇。"), p));
        }
        if grid {
            return body.child(note(tr("黑流树海保留固定网格，仅支持修改主图可见、未触发的普通作战与紧急作战。"), p));
        }
        let edges = list(&node["next"]);
        let mut links = row().flex_wrap().gap(px(6.));
        for (i, &(id, target)) in floor.nodes.values().enumerate() {
            let to = &target["pos"];
            let edge = edges.iter().find(|e| e["x"] == to["x"] && e["y"] == to["y"]);
            let vertical_unlock = to["x"] == pos["x"]
                && to["y"].as_i64().zip(pos["y"].as_i64()).is_some_and(|(a, b)| a.abs_diff(b) == 1)
                && edge.is_some_and(|e| e["key"] == true);
            if (!vertical_unlock && to["x"].as_i64() != x.and_then(|x| x.checked_add(1))) || target.get("fts").is_some()
            {
                continue;
            }
            let (op, title) = match edge {
                None => ("connect", tr("连通")),
                Some(e) if e["key"] == true => ("unlock", tr("解锁")),
                Some(_) => ("disconnect", tr("断开")),
            };
            let text = format!("{title} {}", coord(to));
            let action = json!({"kind":"route", "op":op, "zone":zone, "node":selected, "to":id});
            let detail = format!("{title} {} → {}", coord(pos), coord(to));
            let preview = on_preview(Console::preview_run_action, detail, action);
            links = links.child(click(("route-edge", i), option(text, false, p), cx, preview));
        }
        body.child(links)
            .child(note(tr("可解锁单向通路或改动下一列连线。断开后须保留起点的免费前进路线和目标的免费入口。"), p))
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
            controls = controls.child(command(title, "", tr(title), self.elite == elite, p, cx, move |app, _, _| {
                if let Some(form) = Rogue::current(app) {
                    form.route.elite = elite;
                }
            }));
        }
        if !grid && node["type"] != 32 {
            let action = json!({"kind":"route", "op":"node", "zone":zone, "node":selected, "type":32});
            let at = coord(pos);
            let preview = on_preview(Console::preview_run_action, tr_format!("将 {at} 改为不期而遇", "Change {at} to an Encounter"), action);
            controls = controls.child(command("route-incident", "", tr("改为不期而遇"), false, p, cx, preview));
        }
        let ty = if self.elite { 2 } else { 1 };
        let body = col().gap(px(6.)).child(controls);
        if let Some(pool) = catalog["stages"][ty.to_string()].as_object() {
            let mut stages = row().flex_wrap().gap(px(6.));
            for (i, (id, value)) in pool.iter().enumerate() {
                let title = display_name(value, id)
                    .map(str::to_owned)
                    .unwrap_or_else(|| tr_format!("未命名关卡 {}", "Unnamed stage {}", i + 1));
                let button = option(title.clone(), stage == id, p);
                if stage == id {
                    stages = stages.child(button);
                } else {
                    let action =
                        json!({"kind":"route", "op":"node", "zone":zone, "node":selected, "type":ty, "stage":id});
                    let kind = if self.elite { tr("紧急作战") } else { tr("普通作战") };
                    let detail = tr_format!("将 {} 改为{kind}「{title}」", "Change {} to {kind} “{title}”", coord(pos));
                    let preview = on_preview(Console::preview_run_action, detail, action);
                    stages = stages.child(click(("route-stage", i), button, cx, preview));
                }
            }
            body.child(stages)
        } else {
            body.child(note(tr("本层没有此类作战关卡。"), p))
        }
    }
}
