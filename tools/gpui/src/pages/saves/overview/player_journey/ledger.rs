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
                crate::window::choice(open, selected, cx).on_click(cx.listener(move |ui,_,_,cx| {
                    ui.saves.library.journey.selected = (!selected).then_some(i);
                    cx.notify();
                }))));
            if !selected {continue}
            let deadline = if row["deadline"].is_i64() {
                format!("截止 {}",instant(&row["deadline"]))
            } else if row["verified"] == true { "无固定期限".into() } else { "期限待核对".into() };
            let mut body = div().flex().flex_col().gap_1().p_3().rounded(px(16.)).bg(p.surface)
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
                ("receipt-squad", "编队", Some("squad")),
            ].into_iter().map(|(id,title,kind)| {
                button(id,title,view.filter == kind,true).on_click(cx.listener(move |ui,_,_,cx| {
                    let v = &mut ui.saves.library.journey;
                    v.filter = kind; v.selected = None; v.page = 0;
                    cx.notify();
                }))
            })));
        panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
            .child("查回执编号、商品或编队确认号")
            .child(button("receipt-refresh","刷新",false,!self.tasks.busy())
                .on_click(cx.listener(|ui,_,_,cx| ui.read_save_overview(true,cx)))))
            .child(Input::new(&lib.journey_query));
        let query = crate::search_select::SearchQuery::new(&lib.journey_query.read(cx).value().to_string());
        let rows = list(&data["receipts"]).iter().rev().filter(|row| {
            view.filter.is_none_or(|kind| row["kind"] == kind || (kind == "shop" && row["kind"] == "store"))
        }).filter(|row| {
            if query.is_empty() { return true; }
            let id = row["subject"].as_str().unwrap_or_default();
            let action = row["action"].as_str().unwrap_or_default();
            let text = format!("#{} {id} {action} {}",count(&row["seq"]),instant(&row["at"]));
            let names = format!("{} {} {}",label(&lib.catalog.stage_names,id),
                amounts(&lib.catalog,&row["gifts"]),amounts(&lib.catalog,&row["first"]));
            query.matches(&text,&names)
        }).collect::<Vec<_>>();
        if rows.is_empty() {
            return panel.child("暂无匹配回执。只显示启用后记录的作战、寻访、兑换和编队提交，不推算旧账。");
        }
        let mut scroll = div().flex().flex_col().gap_1();
        for (i,row) in rows.iter().enumerate() {
            let subject = row["subject"].as_str().unwrap_or("—");
            let subject = match row["kind"].as_str() {
                Some("battle") => label(&lib.catalog.stage_names,subject).to_owned(),
                Some("squad") => format!("编队 {subject}"),
                Some("draw") => format!("寻访 · {subject}"),
                _ => format!("兑换 · {subject}"),
            };
            let Some(seq) = row["seq"].as_u64().and_then(|n| usize::try_from(n).ok()) else {continue};
            let selected = view.selected == Some(seq);
            let heading = format!("#{} · {} · {}",count(&row["seq"]),instant(&row["at"]),subject);
            let toggle = Button::new(("receipt-open",i)).compact().label(heading);
            scroll = scroll.child(div().flex().child(
                crate::window::choice(toggle, selected, cx).on_click(cx.listener(move |ui,_,_,cx| {
                    ui.saves.library.journey.selected = (!selected).then_some(seq);
                    cx.notify();
                }))));
            if !selected {continue}
            let action = row["action"].as_str().unwrap_or("未记录");
            let mut receipt = div().flex().flex_col().gap_1().p_3().rounded(px(16.)).bg(p.surface);
            if row["kind"] == "squad" && action.len()==32 && action.bytes().all(|b| b.is_ascii_hexdigit()) {
                let code = action.to_owned();
                receipt = receipt.child(div().flex().flex_wrap().items_center().gap_2()
                    .child(format!("操作确认号：{action}"))
                    .child(button("receipt-squad-copy","复制确认号",false,true)
                        .on_click(cx.listener(move |_,_,_,cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(code.clone()))))));
            } else { receipt = receipt.child(action.to_owned()); }
            for change in list(&row["amounts"]) {
                let sep = if row["kind"] == "battle" {" / "} else {" → "};
                let wallet = caption(&lib.catalog,change[0].as_str().unwrap_or(""));
                receipt = receipt.child(format!("{wallet}：{}{sep}{}",count(&change[1]),count(&change[2])));
            }
            if matches!(row["kind"].as_str(), Some("store" | "draw")) {
                receipt = receipt.child(div().text_xs().text_color(p.muted).child(
                    if list(&row["amounts"]).is_empty() { "本次未记录可核对的净扣减，不代表标价为零。" }
                    else { "余额按本次提交前后核对，包含当次刷新与返还，可能不同于标价。" }));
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
