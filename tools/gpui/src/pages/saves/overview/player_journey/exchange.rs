//! Preview one SKU against the current wallet. There is deliberately no write action.
use super::*;

fn prize(catalog: &DisplayCatalog, row: &Value) -> String {
    let title = row["name"].as_str().filter(|s| !s.is_empty()).map(str::to_owned)
        .or_else(|| row["item"].as_str().map(|id| caption(catalog,id)))
        .unwrap_or_else(|| row["id"].as_str().unwrap_or("未命名商品").to_owned());
    let units = row["units"].as_i64().unwrap_or_default();
    if units > 1 {format!("{title} × {units}")} else {title}
}

impl Desktop {
    pub(super) fn player_exchange(&self, cx: &mut Context<Self>) -> Div {
        let lib = &self.saves.library;
        let v = &lib.journey;
        let p = self.appearance.palette();
        let catalog = &lib.catalog;
        let mut panel = div().flex().flex_col().gap_2().text_sm();
        if !self.player_view_available() {
            return panel.child("请启动当前本机档后再查看活动商店。可换量按照该档的余额、开放进度和限购核算。");
        }
        let data = v.response.as_ref().unwrap_or(&Value::Null);
        let reload = button("exchange-home", "重读货架", false, true)
            .on_click(cx.listener(|ui,_,_,cx| ui.inspect_exchange(cx)));
        if data["contentHash"].as_str().is_none()
            || data["contentHash"].as_str() != catalog.content_hash.as_deref()
        {
            return panel.child("未取得与当前资源一致的货架，请刷新存档。").child(reload);
        }
        match data["shopReleaseMatch"].as_bool() {
            Some(false) => return panel.child(div().text_color(p.warning).child(
                "商店配置库和服务内容包不属于同一发布，已暂停兑换。请恢复同版配置和资源后重读货架。",
            )).child(reload),
            None => panel = panel.child(div().text_xs().text_color(p.muted).child(
                "服务缺少完整发布标记，暂不能核实货架配置与内容包是否同版。",
            )),
            Some(true) => {}
        }
        let at = instant(&data["serverTime"]);
        let Some(shop) = data["id"].as_str() else {
            panel = panel.child(div().flex().flex_wrap().items_center().gap_2().child(reload)
                .child(format!("{at}（UTC+8）· 仅列在兑换期内的活动商店")));
            let stores = list(&data["shops"]);
            if stores.is_empty() { return panel.child("当前没有可查的活动商店。"); }
            let mut entries = div().flex().flex_wrap().gap_2();
            for (index,row) in stores.iter().enumerate() {
                let Some(id) = row["id"].as_str() else { continue };
                let key = format!("journeyShop0_{id}");
                let name = row["name"].as_str().unwrap_or(id);
                let duplicate = stores.iter().any(|s| s["name"] == name && s["id"] != id);
                let title = if duplicate { format!("{name} · {id}") } else { name.to_owned() };
                entries = entries.child(Button::new(("exchange-select", index)).compact().label(title)
                    .on_click(cx.listener(move |ui,_,_,cx| ui.request_player_view(key.clone(),cx))));
            }
            return panel.child(bounded_results(("exchange-shops",0),entries));
        };
        let page = data["pageSize"].as_u64().unwrap_or(6).max(1) as usize;
        let start = data["offset"].as_u64().unwrap_or(0) as usize;
        let total = data["total"].as_u64().unwrap_or(0) as usize;
        let rows = list(&data["rows"]);
        let turn = |id, title: &'static str, to: usize, enabled| {
            let key = format!("journeyShop{to}_{shop}");
            button(id,title,false,enabled).on_click(cx.listener(move |ui,_,_,cx| {
                ui.request_player_view(key.clone(),cx);
            }))
        };
        let title = data["name"].as_str().unwrap_or(shop);
        let token = data["token"].as_str().filter(|id| !id.is_empty())
            .map(|id| caption(catalog,id)).unwrap_or_else(|| "活动代币".to_owned());
        let balance = rows.iter().find_map(|r| r["balance"].as_i64())
            .map(|n| format!("{token} {n}")).unwrap_or_else(|| "暂未核对钱包".into());
        panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
            .child(button("exchange-other", "换商店", false, true)
                .on_click(cx.listener(|ui,_,_,cx| ui.inspect_exchange(cx))))
            .child(format!("{title} · {balance} · {at}"))
            .child(turn("exchange-reload","刷新余额",start,true)))
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(turn("exchange-prev","上页",start.saturating_sub(page),start>0))
                .child(format!("{} / {} 页 · 共 {total} 件",start/page+1,total.div_ceil(page).max(1)))
                .child(turn("exchange-next","下页",start+page,start+page<total)));
        if rows.is_empty() { return panel.child("本页没有可核对的商品，请重新选择商店。"); }
        let mut shelf = div().flex().flex_col().gap_1();
        let selected = v.selected.or_else(|| rows.iter().position(|r| r["max"].as_i64().unwrap_or_default()>0));
        for (index,row) in rows.iter().enumerate() {
            let max = row["max"].as_i64().unwrap_or_default();
            let status = row["status"].as_str().unwrap_or("待核对");
            let progress = match (row["redeemed"].as_i64(),row["limit"].as_i64()) {
                (Some(n),Some(limit)) => format!("已兑 {n}/{limit}"),
                (Some(n),None) => format!("已兑 {n} · 不限购"),
                _ => "进度未核对".to_owned(),
            };
            let action = if max > 0 {format!("可换 {max} 份")} else {status.to_owned()};
            let choose = Button::new(("exchange-quote",index)).compact().rounded_full().label(action).disabled(max<=0);
            shelf = shelf.child(div().flex().flex_wrap().gap_2().items_center().rounded(px(16.)).p_3()
                .bg(if selected == Some(index) { p.selected } else { p.surface })
                .child(choose.on_click(cx.listener(move |ui,_,_,cx| {
                    let view = &mut ui.saves.library.journey;
                    view.selected = Some(index);
                    view.quantity = 1;
                    cx.notify();
                })))
                .child(prize(catalog,row)).child(format!("{progress} · 单价 {}",count(&row["price"]))));
        }
        if let Some(row) = selected.and_then(|i| rows.get(i)) {
            if let (Some(price),Some(coin),Some(max)) = (
                row["price"].as_i64().filter(|n| *n>=0),row["balance"].as_i64(),
                row["max"].as_i64().filter(|n| *n>0),
            ) {
                let n = v.quantity.clamp(1,max);
                let change = |id, text: &'static str, target: i64| {
                    let new = target.clamp(1,max);
                    button(id,text,false,n!=new).on_click(cx.listener(move |ui,_,_,cx| {
                        ui.saves.library.journey.quantity = new; cx.notify();
                    }))
                };
                if let Some(cost) = price.checked_mul(n).filter(|amount| *amount <= coin) {
                    panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
                        .child(prize(catalog,row)).child(change("exchange-minus","−1",n-1))
                        .child(format!("{n} 份")).child(change("exchange-add","+1",n.saturating_add(1)))
                        .child(change("exchange-add-ten","+10",n.saturating_add(10)))
                        .child(change("exchange-max","最多",max))
                        .child(format!("花 {cost} · 余 {} {token}",coin-cost)));
                }
                if row["step"] == true { panel = panel.child("阶梯商品一次只换当前一档，下一档价格请重新读取。"); }
            }
        }
        panel.child(div().text_color(p.muted).child("逐件预估，不合并占用余额。实际兑换和复刻奖励折算请在游戏中确认。"))
            .child(bounded_results(("exchange-items",start),shelf))
    }
}
