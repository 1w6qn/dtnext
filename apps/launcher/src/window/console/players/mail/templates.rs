use super::*;

impl Console {
    pub(super) fn mail_templates(&self, mut body: Div, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let v = &self.players;
        let filtered = v.mail_search.matching(
            list(&v.mail_templates["entries"]).iter(),
            &["subject", "key", "historyDate", "eligibility", "historicalSender"],
            cx,
        );
        let (page, entries) = v.mail_search.page(filtered);
        body = body.child(
            row()
                .gap(px(8.))
                .child(edit(&v.mail_search.input))
                .child(command(
                    "close-mail-templates",
                    "",
                    tr("关闭"),
                    false,
                    p,
                    cx,
                    |a, _, _| a.players.mail_templates = Value::Null,
                )),
        );
        body = body.child(label(
            tr_format!(
                "历史公开目录，共 {} 封；选入草稿后仍须确认，目录不是该玩家已收记录。", "{} messages from the public archive. Drafts need confirmation. This archive does not show the player's delivery history.",
                page.total
            ),
            14.,
            p.muted,
        ).whitespace_normal());
        let pager = page.buttons(row().gap(px(8.)), ["mt-prev", "mt-next"], p, cx);
        for (index, entry) in entries {
            body = body.child(self.mail_template_entry(index, entry, cx));
        }
        body.child(pager)
    }

    fn mail_template_entry(&self, index: usize, entry: &Value, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let documented = if string(&entry["historyDate"]).is_empty() {
            date(&entry["historyAt"])
        } else {
            string(&entry["historyDate"]).to_owned()
        };
        let tag = if entry["informationOnly"] == true {
            tr("史料不全，仅查阅")
        } else if string(&entry["collectionId"]).is_empty() {
            tr("普通模板")
        } else {
            tr("原生盖戳")
        };
        let mut line = col()
            .gap(px(3.))
            .child(bold(string(&entry["subject"]).to_owned(), 14., p.text))
            .child(label(
                format!("{documented} · {tag} · {}", string(&entry["eligibility"])),
                13.,
                p.muted,
            ))
            .child(label(attachments(entry), 13., p.muted));
        if !self.readonly() && entry["informationOnly"] != true {
            let entry = entry.clone();
            line = line.child(command(
                ("use-mail-template", index),
                "",
                tr("载入草稿"),
                false,
                p,
                cx,
                move |a, w, c| a.players.draft = Some(Draft::new(&entry, w, c)),
            ));
        }
        line
    }

    pub(super) fn load_mail_templates(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let route = self.players.route("mails/templates");
        let uid = self.players.uid().to_owned();
        self.run(
            tr("加载历史邮件与模板"),
            move |s| s.get(&route),
            move |a, rows, _, _| {
                if a.players.uid() == uid {
                    a.players.mail_templates = rows;
                    a.players.mail_search.first();
                }
            },
            w,
            cx,
        );
    }
}
