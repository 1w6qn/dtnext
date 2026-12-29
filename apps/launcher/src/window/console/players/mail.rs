mod compose;
mod inbox;
mod templates;

use super::*;

pub(super) struct Draft {
    id: Option<i64>,
    subject: Entity<InputState>,
    content: Entity<InputState>,
    items: Entity<InputState>,
    days: Entity<InputState>,
    sender: Entity<InputState>,
    collection: String,
}

impl Draft {
    fn new(entry: &Value, w: &mut Window, cx: &mut Context<Console>) -> Self {
        let days = entry["expiresAt"]
            .as_i64()
            .zip(entry["createdAt"].as_i64())
            .map(|(to, from)| ((to - from + 43200) / 86400).clamp(1, 90))
            .or_else(|| entry["expireDays"].as_i64())
            .unwrap_or(30);
        let items = list(&entry["items"])
            .iter()
            .map(|i| {
                let mut line = format!("{} {}", string(&i["id"]), i["count"]);
                if let Some(end) = i["expiresAt"].as_i64().filter(|end| *end > 0) {
                    line.push_str(&format!(" {end}"));
                }
                line
            })
            .collect::<Vec<_>>()
            .join("\n");
        Self {
            id: entry["id"].as_i64(),
            subject: cx.new(|c| {
                InputState::new(w, c)
                    .placeholder("邮件标题")
                    .default_value(string(&entry["subject"]).to_owned())
            }),
            content: cx.new(|c| {
                InputState::new(w, c)
                    .auto_grow(3, 7)
                    .placeholder("正文")
                    .default_value(string(&entry["content"]).to_owned())
            }),
            items: cx.new(|c| {
                InputState::new(w, c)
                    .auto_grow(2, 5)
                    .placeholder("附件每行：物品 ID 数量 [独立过期时刻：Unix秒或RFC3339]")
                    .default_value(items)
            }),
            days: cx.new(|c| InputState::new(w, c).default_value(days.to_string())),
            sender: cx.new(|c| {
                InputState::new(w, c)
                    .placeholder("发件人原生ID（空为罗德岛）")
                    .default_value(string(&entry["senderId"]).to_owned())
            }),
            collection: string(&entry["collectionId"]).to_owned(),
        }
    }

    fn parse(&self, cx: &Context<Console>) -> Result<Value> {
        let mut items = Vec::new();
        for line in self
            .items
            .read(cx)
            .value()
            .lines()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            let mut fields = line.split_whitespace();
            let id = fields.next().context("请填写物品 ID")?;
            let count = fields
                .next()
                .and_then(|n| n.parse::<i64>().ok())
                .context("附件每行填写物品 ID 和数量")?;
            let expires = fields
                .next()
                .map(|value| {
                    value
                        .parse::<i64>()
                        .or_else(|_| {
                            chrono::DateTime::parse_from_rfc3339(value).map(|date| date.timestamp())
                        })
                        .context("附件期限填写Unix秒或RFC3339时间")
                })
                .transpose()?;
            ensure!(fields.next().is_none(), "每行只能填写一项附件");
            items.push(json!({"id":id,"count":count,"expiresAt":expires}));
        }
        let days = self
            .days
            .read(cx)
            .value()
            .trim()
            .parse::<i64>()
            .context("有效期应为 1 至 90 天")?;
        Ok(json!({
            "subject":self.subject.read(cx).value().as_str(),
            "content":self.content.read(cx).value().as_str(),
            "expireDays":days,"items":items,"senderId":self.sender.read(cx).value().as_str(),"collectionId":self.collection
        }))
    }
}

fn attachments(entry: &Value) -> String {
    let items = list(&entry["items"]);
    if items.is_empty() {
        return "无".to_owned();
    }
    items
        .iter()
        .map(|item| {
            let id = string(&item["id"]);
            let name = string(&item["name"]);
            let title = if name.is_empty() {
                id.to_owned()
            } else {
                format!("{name} [{id}]")
            };
            {
                let expiry = item["expiresAt"]
                    .as_i64()
                    .filter(|end| *end > 0)
                    .map(|_| format!("（截止{}）", date(&item["expiresAt"])))
                    .unwrap_or_default();
                format!("{title} × {}{expiry}", item["count"])
            }
        })
        .collect::<Vec<_>>()
        .join("、")
}

impl Console {
    pub(super) fn mailbox(&self, offset: u64, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let v = &self.players;
        let entries = list(&v.data["entries"]);
        let mut bar = self.mail_page_bar(offset, cx);
        let mut body = col().gap(px(12.));
        let pending = v.pending_mail.get(v.uid());
        if !self.readonly() {
            if let Some(request) = pending {
                body = self.mail_retry(body, request, cx);
            } else if let Some(draft) = &v.draft {
                body = self.mail_editor(body, draft, cx);
            } else {
                bar = bar.child(command(
                    "mail-templates",
                    "mail",
                    "历史邮件与模板",
                    false,
                    p,
                    cx,
                    Self::load_mail_templates,
                ));
                bar = bar.child(command(
                    "new-mail",
                    "mail",
                    "新建邮件",
                    false,
                    p,
                    cx,
                    |a, w, c| a.players.draft = Some(Draft::new(&Value::Null, w, c)),
                ));
            }
        }
        if v.draft.is_none() && !v.mail_templates.is_null() && pending.is_none() {
            body = self.mail_templates(body, cx);
        }
        body = body.child(bar);
        if entries.is_empty() {
            return body.child(empty("暂无已入箱邮件", p));
        }
        for (i, entry) in entries.iter().enumerate() {
            body = body.child(self.mail_entry(i, entry, pending.is_none(), cx));
        }
        body
    }

    fn mail_page_bar(&self, offset: u64, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let v = &self.players;
        let total = v.data["total"].as_u64().unwrap_or_default();
        let limit = v.data["limit"].as_u64().unwrap_or_default();
        let mut bar = row()
            .gap(px(6.))
            .child(label(format!("共 {total} 封"), 14., p.muted).flex_1());
        if offset > 0 {
            bar = bar.child(command(
                "mail-prev",
                "",
                "上一页",
                false,
                p,
                cx,
                move |a, w, c| a.player_tab(Tab::Mail(offset.saturating_sub(limit)), w, c),
            ));
        }
        if offset + limit < total {
            bar = bar.child(command(
                "mail-next",
                "",
                "下一页",
                false,
                p,
                cx,
                move |a, w, c| a.player_tab(Tab::Mail(offset + limit), w, c),
            ));
        }
        bar
    }
}
