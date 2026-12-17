use super::*;

fn goal_title(catalog: &DisplayCatalog, goal: &Value) -> String {
    let to = count(&goal["to"]);
    let id = goal["id"].as_str().unwrap_or("");
    match goal["kind"].as_str() {
        Some("mastery") => format!("{} · 专精 {to}", label(&catalog.skill_names,id)),
        Some("module") => format!("{} · 模组 {to} 级",label(&catalog.module_names,id)),
        _ => format!("普通技能 · {to} 级"),
    }
}

impl Desktop {
    pub(super) fn player_materials(&self, overview: &Overview, cx: &mut Context<Self>) -> Div {
        let lib = &self.saves.library;
        let p = self.appearance.palette();
        let v = &lib.journey;
        let catalog = &lib.catalog;
        let mut panel = div().flex().flex_col().gap_2().text_sm();
        if !self.player_view_available() {
            return panel.child("请先启动当前本机档。材料、职业形态、加工站和关卡解锁都按这份档核对。");
        }
        let Some(instance) = v.target else {
            let q = lib.journey_query.read(cx).value().to_string();
            let query = crate::search_select::SearchQuery::new(&q);
            let matches = overview.operators.iter().filter_map(|op| {
                let name = op.presentation(catalog).0;
                query.matches(op.active_id(), name).then_some((op.instance_id?,name))
            }).collect::<Vec<_>>();
            let pages = matches.len().div_ceil(8).max(1);
            let page = v.page.min(pages - 1);
            panel = panel.child(Input::new(&lib.journey_query));
            if matches.is_empty() {return panel.child("未找到对应干员。也可从干员详情直接进入。")}
            let mut rows = div().flex().flex_wrap().gap_2();
            for (i,(instance,name)) in matches.into_iter().skip(page*8).take(8).enumerate() {
                rows = rows.child(Button::new(("goal-operator",i)).compact().label(name.to_owned())
                    .on_click(cx.listener(move |ui,_,_,cx| ui.inspect_operator_costs(instance,cx))));
            }
            return panel.child(rows).child(div().flex().flex_wrap().items_center().gap_2()
                .child(button("goal-prev","上页",false,page>0).on_click(cx.listener(move |ui,_,_,cx| {
                    ui.saves.library.journey.page = page.saturating_sub(1); cx.notify();
                })))
                .child(format!("{} / {pages}",page+1))
                .child(button("goal-next","下页",false,page+1<pages).on_click(cx.listener(move |ui,_,_,cx| {
                    ui.saves.library.journey.page = (page+1).min(pages-1); cx.notify();
                }))));
        };
        let data = v.response.as_ref().unwrap_or(&Value::Null);
        let Some(op) = overview.operators.iter().find(|o| o.instance_id == Some(instance)) else {
            return panel.child("干员已不在当前档，请重新选择。")
        };
        panel = panel.child(div().flex().flex_wrap().gap_2().items_center()
            .child(button("goal-other","换干员",false,true).on_click(cx.listener(|ui,_,_,cx| {
                ui.saves.library.journey.reset(Section::Materials); cx.notify();
            })))
            .child(op.presentation(catalog).0.to_owned())
            .child(button("goal-refresh","重算",false,true).on_click(cx.listener(move |ui,_,_,cx| {
                ui.inspect_operator_costs(instance,cx);
            }))));
        if data["instance"].as_u64() != Some(instance) || data["active"].as_str() != Some(op.active_id())
            || data["base"].as_str() != Some(op.id.as_str()) || data["contentHash"].as_str().is_none()
            || data["contentHash"].as_str() != catalog.content_hash.as_deref() {
            return panel.child("还没有与当前干员、形态和资源版本一致的材料清单，请刷新存档。");
        }
        let goals = list(&data["goals"]);
        if goals.is_empty() {return panel.child("当前形态没有可读取的下一档技能或模组目标。")}
        let index = v.selected.unwrap_or(0).min(goals.len()-1);
        let goal = &goals[index];
        let choices = goals.iter().enumerate().map(|(i,g)| (i,goal_title(catalog,g))).collect();
        panel = panel.child(div().flex().child(picker("goal-choice",goal_title(catalog,goal),
            choices,index,Some(lib.display_revision()),cx,move |lib,i| {
                if lib.journey.target == Some(instance) {lib.journey.selected = Some(i);}
            })));
        for note in list(&goal["blockers"]).iter().filter_map(Value::as_str) {
            panel = panel.child(div().text_color(p.warning).child(note.to_owned()));
        }
        let Some(costs) = goal["costs"].as_array() else {return panel.child("本档位的材料数量无法核对。")};
        if costs.is_empty() {return panel.child("此档位未列出材料费用，仍需满足游戏内解锁条件。")}
        let mut rows = div().flex().flex_col().gap_2();
        let mut input_button = 0;
        for (i,row) in costs.iter().enumerate() {
            let Some(id) = row["id"].as_str() else {continue};
            let missing = row["left"].as_i64().unwrap_or_default();
            let mut item = div().flex().flex_col().gap_1().rounded_md().bg(p.surface).p_2()
                .child(div().text_color(if missing > 0 {p.warning} else {p.text}).child(format!(
                    "{} · 持有 {} / 需 {} · 库存可合成 {} · 还差 {missing}",caption(catalog,id),
                    count(&row["owned"]),count(&row["need"]),count(&row["craft"]))));
            if let Some(inputs) = row["inputs"].as_object().filter(|map| !map.is_empty()) {
                let text = inputs.iter().map(|(id,n)| format!("{} × {}",caption(catalog,id),count(n)))
                    .collect::<Vec<_>>().join("、");
                item = item.child(format!("合成占用：{text}"));
            } else if row["locked"] == true {
                item = item.child("有配方尚未解锁；其他可用配方暂不能补足。");
            }
            let sources = list(&row["stages"]);
            if missing > 0 && sources.is_empty() {
                item = item.child(div().text_color(p.muted).child("未核实到已开放的常规可重复掉落关。"));
            } else if missing > 0 {
                let mut links = div().flex().flex_wrap().gap_1();
                for (n,id) in sources.iter().filter_map(Value::as_str).enumerate() {
                    let stage = id.to_owned();
                    links = links.child(Button::new(("goal-drop-stage",i*4+n)).compact()
                        .label(label(&catalog.stage_names,id).to_owned())
                        .on_click(cx.listener(move |ui,_,_,cx| ui.inspect_stage(stage.clone(),cx))));
                }
                item = item.child(links);
            }
            for input in list(&row["nextInputs"]) {
                let Some(id) = input["id"].as_str() else {continue};
                let mut more = div().flex().flex_wrap().items_center().gap_1().child(format!(
                    "单独再合一批还缺：{} × {}",caption(catalog,id),count(&input["missing"])));
                for source in list(&input["stages"]).iter().filter_map(Value::as_str) {
                    let stage = source.to_owned();
                    input_button += 1usize;
                    more = more.child(Button::new(("goal-ingredient",input_button)).compact()
                        .label(label(&catalog.stage_names,source).to_owned())
                        .on_click(cx.listener(move |ui,_,_,cx| ui.inspect_stage(stage.clone(),cx))));
                }
                item = item.child(more);
            }
            rows = rows.child(item);
        }
        panel.child(bounded_results(("goal-materials",index),rows))
            .child(div().text_xs().text_color(p.muted).child(
                "先留足直用材料，再按已解锁配方和基础手续费分配库存。只算一层，不计心情、折扣和副产物。每项最多列 4 关，按基础理智从低到高，不保证掉落。"))
    }
}
