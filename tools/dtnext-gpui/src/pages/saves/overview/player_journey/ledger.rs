use super::*;

fn mail_status(row: &Value) -> &'static str {
    if row["received"].is_i64() { "已领取" }
    else if row["expired"] == true { "已过期" }
    else if row["verified"] != true { "待核对" }
    else { "未领取" }
}

impl Desktop {
    pub(super) fn player_inbox(&self, cx: &mut Context<Self>) -> Div {
        let lib = &self.saves.library;
        let view = &lib.journey;
        let p = self.appearance.palette();
        let mut panel = div().flex().flex_col().gap_2().text_sm();
        if !self.player_view_available() {
            return panel.child("本机服务未连接当前档。启动对应本机档后再看邮件，无需进入管理端。");
        }
        let data = view.response.as_ref().unwrap_or(&Value::Null);
        let rows = list(&data["rows"]);
        let start = data["offset"].as_u64().unwrap_or(0) as usize;
        let total = data["total"].as_u64().unwrap_or(0) as usize;
        let turn = |id, title: &'static str, to: usize, enabled: bool| {
            button(id, title, false, enabled).on_click(cx.listener(move |ui, _, _, cx| {
                ui.request_player_view(format!("journeyInbox{to}"),cx);
            }))
        };
        let first = if rows.is_empty() {0} else {start + 1};
        let last = if rows.is_empty() {0} else {start + rows.len()};
        panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
            .child(format!("玩家邮箱 · {first}–{last} / {total}"))
            .child(turn("inbox-prev","上页",start.saturating_sub(8),start > 0))
            .child(turn("inbox-next","下页",last,last < total && !rows.is_empty()))
            .child(turn("inbox-reload","刷新领取结果",start,true)));
        if data["batchAt"].is_i64() {
            panel = panel.child(format!("最近一次有入账的批领 · {}（UTC+8）",instant(&data["batchAt"])));
        }
        if rows.is_empty() {
            return panel.child(if data["total"].is_null() {
                "暂时没有可读的本机邮箱。请在游戏中进入邮箱，再刷新。"
            } else { "当前页没有普通邮件。问卷请在游戏中查看。" });
        }
        let mut list_view = div().flex().flex_col().gap_1();
        for (i,row) in rows.iter().enumerate() {
            let selected = view.selected == Some(i);
            let title = row["subject"].as_str().filter(|s| !s.is_empty()).unwrap_or("无标题");
            let result = match row["batch"].as_str() {
                Some("credited") => " · 本批到账", Some("expired") => " · 本批过期跳过",
                Some("already") => " · 本批前已领", _ => "",
            };
            let open = Button::new(("journey-mail-row",i)).compact()
                .label(format!("{}{}  {}",mail_status(row), result, title));
            list_view = list_view.child(div().flex().child(
                (if selected {open.primary()} else {open}).on_click(cx.listener(move |ui,_,_,cx| {
                    ui.saves.library.journey.selected = (!selected).then_some(i);
                    cx.notify();
                }))));
            if !selected {continue}
            let deadline = if row["deadline"].is_i64() {
                format!("截止 {}",instant(&row["deadline"]))
            } else if row["verified"] == true { "无固定期限".into() } else { "期限待核对".into() };
            let mut body = div().flex().flex_col().gap_1().p_2().rounded_md().bg(p.surface)
                .child(format!("{} · {deadline}（UTC+8）",row["from"].as_str().unwrap_or("发件人未记录")))
                .child(row["body"].as_str().unwrap_or("").to_owned());
            if !list(&row["items"]).is_empty() {
                body = body.child(format!("附件：{}",amounts(&lib.catalog,&row["items"])));
            }
            if row["received"].is_i64() { body = body.child(format!("领取于 {}",instant(&row["received"]))); }
            if row["shortened"] == true { body = body.child("长邮件已截短，请在游戏内查看全文。"); }
            list_view = list_view.child(body);
        }
        panel.child(bounded_results(("journey-inbox",start),list_view))
            .child(div().text_xs().text_color(p.muted)
                .child("仅查看本档玩家邮件。领取请在游戏邮箱确认，再点「刷新领取结果」。不会跳转到管理登录。"))
    }

    pub(super) fn player_ledger(&self, data: &Value, cx: &mut Context<Self>) -> Div {
        let lib = &self.saves.library;
        let view = &lib.journey;
        let p = self.appearance.palette();
        let mut panel = div().flex().flex_col().gap_2().text_sm()
            .child(div().flex().flex_wrap().gap_2().children([
                ("receipt-all", "全部", None), ("receipt-battle", "作战", Some("battle")),
                ("receipt-draw", "寻访", Some("draw")), ("receipt-shop", "兑换", Some("shop")),
            ].into_iter().map(|(id,title,kind)| {
                button(id,title,view.filter == kind,true).on_click(cx.listener(move |ui,_,_,cx| {
                    let v = &mut ui.saves.library.journey;
                    v.filter = kind; v.selected = None; v.page = 0;
                    cx.notify();
                }))
            })));
        let rows = list(&data["receipts"]).iter().rev().filter(|row| {
            view.filter.is_none_or(|kind| row["kind"] == kind || (kind == "shop" && row["kind"] == "store"))
        }).collect::<Vec<_>>();
        if rows.is_empty() {
            return panel.child("暂无对应回执。仅记录启用此功能后成功提交的作战、寻访和兑换，不推算旧账。");
        }
        let mut scroll = div().flex().flex_col().gap_1();
        for (i,row) in rows.iter().enumerate() {
            let subject = row["subject"].as_str().unwrap_or("—");
            let subject = if row["kind"] == "battle" { label(&lib.catalog.stage_names,subject) } else { subject };
            let selected = view.selected == Some(i);
            let heading = format!("#{} · {} · {}",count(&row["seq"]),instant(&row["at"]),subject);
            let toggle = Button::new(("receipt-open",i)).compact().label(heading);
            scroll = scroll.child(div().flex().child(
                (if selected {toggle.primary()} else {toggle}).on_click(cx.listener(move |ui,_,_,cx| {
                    ui.saves.library.journey.selected = (!selected).then_some(i);
                    cx.notify();
                }))));
            if !selected {continue}
            let mut receipt = div().flex().flex_col().gap_1().p_2().rounded_md().bg(p.surface)
                .child(row["action"].as_str().unwrap_or("未记录").to_owned());
            for change in list(&row["amounts"]) {
                let sep = if row["kind"] == "battle" {" / "} else {" → "};
                receipt = receipt.child(format!("{}：{}{sep}{}",change[0].as_str().unwrap_or(""),count(&change[1]),count(&change[2])));
            }
            if row["kind"] == "draw" && list(&row["amounts"]).is_empty() {
                receipt = receipt.child("常规合成玉和寻访券无变化，活动专券等未在此统计。");
            }
            if !list(&row["first"]).is_empty() {
                receipt = receipt.child(format!("首通：{}",amounts(&lib.catalog,&row["first"])));
            }
            if !list(&row["gifts"]).is_empty() {
                receipt = receipt.child(format!("明细：{}",amounts(&lib.catalog,&row["gifts"])));
            }
            if row["shortened"] == true { receipt = receipt.child("本条仅展示部分明细。"); }
            scroll = scroll.child(receipt);
        }
        panel = panel.child(bounded_results(("journey-receipts",rows.len()),scroll));
        panel.child(div().text_xs().text_color(p.muted)
            .child("按提交顺序保留最近最多 48 条（UTC+8）。同一秒可能有多次操作，请按编号核对，不会直接改账。"))
    }
}
