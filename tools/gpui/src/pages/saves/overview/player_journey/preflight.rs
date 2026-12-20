use super::*;

impl Desktop {
    pub(super) fn inspect_stage(&mut self, id: String, cx: &mut Context<Self>) {
        let key = format!("journeyGate{}",id.replace('#',"~"));
        let view = &mut self.saves.library.journey;
        let origin = view.material_goal();
        view.reset(Section::Gate);
        view.goal = origin;
        view.stage = Some(id);
        if key.len() <= 64 && key.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c,b'_'|b'-'|b'~')) {
            self.request_player_view(key,cx);
        } else {
            view.issue = Some("关卡标识过长或格式不支持，请在游戏内核对。");
        }
        cx.notify();
    }

    pub(super) fn player_preflight(&self, overview: &Overview, cx: &mut Context<Self>) -> Div {
        let lib = &self.saves.library;
        let view = &lib.journey;
        let p = self.appearance.palette();
        let mut panel = div().flex().flex_col().gap_2().text_sm();
        let ready = self.player_view_available();
        if let Some(goal) = view.goal.as_ref() {
            let instance = goal.instance;
            let epoch = view.epoch;
            let revision = lib.display_revision();
            panel = panel.child(div().flex().child(button("gate-return-goal", "返回材料目标", false, ready)
                .on_click(cx.listener(move |ui,_,_,cx| {
                    if ui.saves.library.display_revision() != revision {return;}
                    let view = &mut ui.saves.library.journey;
                    if view.epoch != epoch || view.section != Section::Gate {return;}
                    let Some(goal) = view.goal.take() else {return};
                    view.reset(Section::Materials);
                    view.target = Some(instance);
                    view.goal = Some(goal);
                    ui.request_player_view(format!("journeyTarget{instance}"),cx);
                }))));
        }
        let Some(id) = view.stage.as_deref() else {
            let q = lib.journey_query.read(cx).value().to_string();
            let query = crate::search_select::SearchQuery::new(&q);
            let mut candidates = lib.catalog.stage_names.iter()
                .filter(|(id,name)| query.matches(id,name)).collect::<Vec<_>>();
            candidates.sort_by_key(|(id, name)| {
                let exact = name.split(' ').next().is_some_and(|code| code.eq_ignore_ascii_case(q.trim()));
                (!exact, overview.stage.as_ref() != Some(*id), !id.starts_with("main_"))
            });
            let pages = candidates.len().div_ceil(6).max(1);
            let page = view.page.min(pages-1);
            panel = panel.child(Input::new(&lib.journey_query));
            if !ready { panel = panel.child("请启动当前档对应的本机服务后检查。快照不推断活动开放和理智。"); }
            if candidates.is_empty() { return panel.child("未找到对应关卡，请核对资源版本或换个关键词。"); }
            let mut rows = div().flex().flex_col().gap_1();
            for (i,(id,name)) in candidates.into_iter().skip(page*6).take(6).enumerate() {
                let id = id.clone();
                let cost = count(&lib.catalog.journey_rules["costs"][id.as_str()]);
                rows = rows.child(div().flex().child(Button::new(("gate-stage",i)).compact().disabled(!ready)
                    .label(format!("{name} · 基础理智 {cost}"))
                    .on_click(cx.listener(move |ui,_,_,cx| ui.inspect_stage(id.clone(),cx)))));
            }
            return panel.child(bounded_results(("gate-stages",page),rows))
                .child(div().flex().flex_wrap().items_center().gap_2()
                    .child(button("gate-prev","上页",false,page>0).on_click(cx.listener(move |ui,_,_,cx| {
                        ui.saves.library.journey.page = page.saturating_sub(1); cx.notify();
                    })))
                    .child(format!("{} / {pages}",page+1))
                    .child(button("gate-next","下页",false,page+1<pages).on_click(cx.listener(move |ui,_,_,cx| {
                        ui.saves.library.journey.page = (page+1).min(pages-1); cx.notify();
                    }))));
        };
        let data = view.response.as_ref().unwrap_or(&Value::Null);
        let again = id.to_owned();
        panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
            .child(button("gate-list","换关",false,true).on_click(cx.listener(|ui,_,window,cx| {
                let lib = &mut ui.saves.library;
                let goal = lib.journey.goal.take();
                if goal.is_some() {
                    lib.journey_query.update(cx, |field,cx| field.set_value("",window,cx));
                }
                lib.journey.reset(Section::Gate);
                lib.journey.goal = goal;
                cx.notify();
            })))
            .child(label(&lib.catalog.stage_names,id).to_owned())
            .child(button("gate-refresh","重查",false,ready).on_click(cx.listener(move |ui,_,_,cx| {
                ui.inspect_stage(again.clone(),cx);
            }))));
        if !ready || data["id"].as_str() != Some(id) { return panel.child("尚未取得当前档的开战信息。"); }
        if data["contentHash"].as_str().is_none() || data["contentHash"].as_str() != lib.catalog.content_hash.as_deref() {
            return panel.child(div().text_color(p.warning).child("存档服务和关卡目录的版本不一致。请在「本机资源」核对内容包，再刷新。"));
        }
        let warn = |value: String| div().text_color(p.warning).child(value);
        let mut rows = div().flex().flex_col().gap_1();
        if let Some(other) = data["busy"].as_str() {
            rows = rows.child(warn(format!("上局 {} 尚未结算。请先回原客户端继续或正常结束。",label(&lib.catalog.stage_names,other))));
        }
        if let Some(reason) = data["issue"].as_str() { rows = rows.child(warn(reason.to_owned())); }
        for (i,required) in list(&data["prerequisites"]).iter().enumerate() {
            let Some(pre) = required[0].as_str() else {continue};
            let name = label(&lib.catalog.stage_names,pre);
            let rank = if required[1] == 3 { "三星" } else { "通关" };
            let next = pre.to_owned();
            rows = rows.child(div().flex().child(Button::new(("gate-prerequisite",i)).compact()
                .label(format!("还差 {name} · {rank}，查看前置"))
                .on_click(cx.listener(move |ui,_,_,cx| ui.inspect_stage(next.clone(),cx)))));
        }
        for req in list(&data["requirements"]) {
            let Some(char_id) = req[0].as_str() else {continue};
            rows = rows.child(format!("编队须带 {} · 精英 {} 或以上",caption(&lib.catalog,char_id),count(&req[1])));
        }
        if let Some(cost) = data["cost"].as_i64() {
            let ap = data["ap"].as_i64().unwrap_or(0);
            rows = rows.child(format!("当前理智 {ap} · 开战预扣 {cost} · 失败正常结算净耗 {}",count(&data["fail"])));
            if ap < cost { rows = rows.child(warn(format!("还差 {} 理智，请到仓库查看补给或等自然恢复。",cost-ap))); }
            rows = rows.child(format!("演习：{}",data["practice"].as_str().unwrap_or("待核对")))
                .child(format!("代理：{}",data["replay"].as_str().unwrap_or("待核对")))
                .child(format!("连续代理：{}",data["multi"].as_str().unwrap_or("待核对")))
                .child("普通关卡不支持剿灭扫荡。失败结算后重新开战，按当时理智和保护条件重查。");
        }
        if let Some(sweep) = data["sweep"].as_str() { rows = rows.child(format!("剿灭扫荡：{sweep}")); }
        panel.child(bounded_results(("gate-check",0),rows))
            .child(div().flex().flex_wrap().gap_2().children([
                ("gate-squad","检查编队",Tab::Squads), ("gate-items","查看补给",Tab::Items), ("gate-replays","核对录像",Tab::Replays)
            ].into_iter().map(|(id,title,tab)| button(id,title,false,true).on_click(cx.listener(move |ui,_,_,cx| {
                ui.saves.library.tab = tab; cx.notify();
            })))))
            .child(div().text_xs().text_color(p.muted).child(format!(
                "按服务时间 {}（UTC+8）核对。未提交开战，最终编队和专属玩法条件仍由游戏检查。",instant(&data["serverTime"]))))
    }
}
