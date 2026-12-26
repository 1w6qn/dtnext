use super::*;

const PAGE_SIZE: usize = 12;

impl Console {
    pub(super) fn mail_templates(&self, mut body: Div, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let v = &self.players;
        let query = v.mail_template_query.read(cx).value().trim().to_lowercase();
        let filtered: Vec<_> = list(&v.mail_templates["entries"])
            .iter()
            .filter(|entry| {
                query.is_empty()
                    || [
                        "subject",
                        "key",
                        "historyDate",
                        "eligibility",
                        "historicalSender",
                    ]
                    .iter()
                    .any(|key| string(&entry[*key]).to_lowercase().contains(&query))
            })
            .collect();
        let page = v
            .mail_template_page
            .min(filtered.len().saturating_sub(1) / PAGE_SIZE);
        body = body.child(
            row()
                .gap(px(8.))
                .child(edit(&v.mail_template_query))
                .child(command(
                    "close-mail-templates",
                    "",
                    "关闭",
                    false,
                    p,
                    cx,
                    |a, _, _| a.players.mail_templates = Value::Null,
                )),
        );
        body = body.child(label(
            format!(
                "历史公开目录，共 {} 封；选入草稿后仍须确认，目录不是该玩家已收记录。",
                filtered.len()
            ),
            14.,
            p.muted,
        ));
        let mut pager = row().gap(px(8.));
        if page > 0 {
            pager = pager.child(command(
                "mt-prev",
                "",
                "上一页",
                false,
                p,
                cx,
                move |a, _, _| a.players.mail_template_page = page - 1,
            ));
        }
        if (page + 1) * PAGE_SIZE < filtered.len() {
            pager = pager.child(command(
                "mt-next",
                "",
                "下一页",
                false,
                p,
                cx,
                move |a, _, _| a.players.mail_template_page = page + 1,
            ));
        }
        for (index, entry) in filtered
            .into_iter()
            .skip(page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .enumerate()
        {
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
            "史料不全，仅查阅"
        } else if string(&entry["collectionId"]).is_empty() {
            "普通模板"
        } else {
            "原生盖戳"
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
                "载入草稿",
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
            "加载历史邮件与模板",
            move |s| s.get(&route),
            move |a, rows, _, _| {
                if a.players.uid() == uid {
                    a.players.mail_templates = rows;
                    a.players.mail_template_page = 0;
                }
            },
            w,
            cx,
        );
    }
}
