use super::*;

impl Console {
    pub(super) fn mail_entry(
        &self,
        i: usize,
        entry: &Value,
        can_manage: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let id = entry["id"].as_i64();
        let (state, color) = if entry["expired"] == true {
            (tr("已过期"), p.muted)
        } else if entry["received"] == true {
            (tr("已领取"), p.good)
        } else if entry["claim"]["expired"] == true {
            (tr("附件已过期"), p.muted)
        } else {
            (tr("未领取"), p.accent)
        };
        let title = string(&entry["subject"]).to_owned();
        let mut line = col()
            .gap(px(8.))
            .pt(px(10.))
            .border_t_1()
            .border_color(p.border.opacity(0.35))
            .child(click(
                ("letter", i),
                row()
                    .gap(px(8.))
                    .child(bold(title.clone(), 15., p.text).truncate().flex_1())
                    .child(label(date(&entry["createdAt"]), 13., p.muted))
                    .child(label(state, 14., color)),
                cx,
                move |a, _, _| {
                    a.players.expanded = if a.players.expanded == id { None } else { id };
                },
            ));
        if let Some(id) = id
            && self.players.expanded == Some(id)
        {
            let mut meta = format!("#{id}　{}", string(&entry["from"]));
            if entry["expiresAt"].as_i64().is_some_and(|n| n > 0) {
                meta.push_str(&tr_format!("　邮件截止 {}", "  Mail expires {}", date(&entry["expiresAt"])));
            }
            let claim = &entry["claim"];
            if claim["deadline"].is_i64() && claim["deadline"] != entry["expiresAt"] {
                meta.push_str(&tr_format!("　领取截止 {}", "  Claim by {}", date(&claim["deadline"])));
            }
            if let Some(error) = claim["error"].as_str() {
                meta.push_str(&format!("　{}", diagnostic(error)));
            }
            line = line.child(label(meta, 13., p.muted)).child(code_block(
                tr_format!(
                    "{}\n附件　{}", "{}\nAttachments    {}",
                    string(&entry["content"]),
                    attachments(entry)
                ),
                p,
            ));
            if !self.readonly() && can_manage {
                line = line.child(self.mail_actions(i, id, entry, title, cx));
            }
        }
        line
    }

    fn mail_actions(
        &self,
        i: usize,
        id: i64,
        entry: &Value,
        title: String,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let mut actions = row().gap(px(8.));
        if entry["editable"] == true {
            let entry = entry.clone();
            actions = actions.child(command(
                ("edit-mail", i),
                "edit",
                tr("编辑"),
                false,
                p,
                cx,
                move |a, w, c| a.players.draft = Some(Draft::new(&entry, w, c)),
            ));
        }
        if entry["revocable"] == true {
            actions = actions.child(command(
                ("revoke-mail", i),
                "",
                tr("撤回"),
                false,
                p,
                cx,
                move |a, _, _| a.confirm_mail_revoke(id, &title),
            ));
        }
        actions
    }

    fn confirm_mail_revoke(&mut self, id: i64, title: &str) {
        let route = self.players.route("mails/revoke");
        self.confirm(
            tr_format!("撤回邮件 #{id}", "Recall mail #{id}"),
            tr_format!("{title}\n撤回后附件不会发放。", "{title}\nRecalled attachments will not be delivered."),
            tr("确认撤回"),
            move |a, w, c| {
                a.run(
                    tr("正在撤回邮件"),
                    move |s| s.post(&route, &json!({"id":id})),
                    move |a, _, w, c| {
                        if a.players.draft.as_ref().and_then(|d| d.id) == Some(id) {
                            a.players.draft = None;
                        }
                        a.player_tab(Tab::Mail(0), w, c);
                        a.notice(tr("邮件已撤回"), false, c)
                    },
                    w,
                    c,
                )
            },
        )
    }
}
