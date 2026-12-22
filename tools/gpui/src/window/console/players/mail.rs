use super::*;

pub(super) struct Draft {
    id: Option<i64>,
    subject: Entity<InputState>,
    content: Entity<InputState>,
    items: Entity<InputState>,
    days: Entity<InputState>,
}

impl Draft {
    fn new(entry: &Value, w: &mut Window, cx: &mut Context<Console>) -> Self {
        let days = entry["expiresAt"]
            .as_i64()
            .zip(entry["createdAt"].as_i64())
            .map(|(to, from)| ((to - from + 43200) / 86400).clamp(1, 90))
            .unwrap_or(30);
        let items = list(&entry["items"])
            .iter()
            .map(|i| format!("{} {}", string(&i["id"]), i["count"]))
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
                    .placeholder("附件每行填写物品 ID 和数量，例如 4001 1000")
                    .default_value(items)
            }),
            days: cx.new(|c| InputState::new(w, c).default_value(days.to_string())),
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
            ensure!(fields.next().is_none(), "每行只能填写一项附件");
            items.push(json!({"id":id,"count":count}));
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
            "expireDays":days,"items":items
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
            format!("{title} × {}", item["count"])
        })
        .collect::<Vec<_>>()
        .join("、")
}

impl Console {
    pub(super) fn mailbox(&self, offset: u64, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let v = &self.players;
        let entries = list(&v.data["entries"]);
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
        let mut body = col().gap(px(12.));
        let pending = v.pending_mail.get(v.uid());
        if !self.readonly() {
            if let Some(request) = pending {
                let request = request.clone();
                body = body
                    .child(div().text_color(p.warning).child(format!(
                        "《{}》尚未确认投递结果，可用原请求重试。",
                        string(&request["draft"]["subject"])
                    )))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(command(
                                "mail-retry",
                                "",
                                "重试原请求",
                                true,
                                p,
                                cx,
                                move |a, w, c| a.send_mail(request.clone(), w, c),
                            ))
                            .child(command(
                                "mail-clear",
                                "",
                                "结束重试",
                                false,
                                p,
                                cx,
                                |a, _, _| {
                                    let uid = a.players.uid().to_owned();
                                    a.confirm(
                                        "结束重试",
                                        "请先核对邮箱。结束后再次发送会作为新邮件投递。",
                                        "结束重试",
                                        move |a, _, _| {
                                            a.players.pending_mail.remove(&uid);
                                            a.players.draft = None;
                                        },
                                    )
                                },
                            )),
                    );
            } else if let Some(draft) = &v.draft {
                body = body
                    .child(bold(
                        draft
                            .id
                            .map(|id| format!("编辑邮件 #{id}"))
                            .unwrap_or_else(|| "新建邮件".to_owned()),
                        16.,
                        p.text,
                    ))
                    .child(Input::new(&draft.subject))
                    .child(Input::new(&draft.content))
                    .child(Input::new(&draft.items))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(label("有效天数", 14., p.muted))
                            .child(edit(&draft.days))
                            .child(command(
                                "mail-cancel",
                                "",
                                "取消",
                                false,
                                p,
                                cx,
                                |a, _, _| a.players.draft = None,
                            ))
                            .child(command(
                                "mail-preview",
                                "",
                                "预览邮件",
                                true,
                                p,
                                cx,
                                Self::preview_mail,
                            )),
                    );
            } else {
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
        body = body.child(bar);
        if entries.is_empty() {
            return body.child(empty("暂无已入箱邮件", p));
        }
        for (i, entry) in entries.iter().enumerate() {
            let id = entry["id"].as_i64();
            let (state, color) = if entry["expired"] == true {
                ("已过期", p.muted)
            } else if entry["received"] == true {
                ("已领取", p.good)
            } else {
                ("未领取", p.accent)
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
                && v.expanded == Some(id)
            {
                let mut meta = format!("#{id}　{}", string(&entry["from"]));
                if entry["expiresAt"].as_i64().is_some_and(|n| n > 0) {
                    meta.push_str(&format!("　截止 {}", date(&entry["expiresAt"])));
                }
                line = line.child(label(meta, 13., p.muted)).child(code_block(
                    format!(
                        "{}\n附件　{}",
                        string(&entry["content"]),
                        attachments(entry)
                    ),
                    p,
                ));
                if !self.readonly() && pending.is_none() {
                    let mut actions = row().gap(px(8.));
                    if entry["editable"] == true {
                        let entry = entry.clone();
                        actions = actions.child(command(
                            ("edit-mail", i),
                            "edit",
                            "编辑",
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
                            "撤回",
                            false,
                            p,
                            cx,
                            move |a, _, _| {
                                let route = a.players.route("mails/revoke");
                                a.confirm(
                                    format!("撤回邮件 #{id}"),
                                    format!("{title}\n撤回后附件不会发放。"),
                                    "确认撤回",
                                    move |a, w, c| {
                                        a.run(
                                            "正在撤回邮件",
                                            move |s| s.post(&route, &json!({"id":id})),
                                            move |a, _, w, c| {
                                                if a.players.draft.as_ref().and_then(|d| d.id)
                                                    == Some(id)
                                                {
                                                    a.players.draft = None;
                                                }
                                                a.player_tab(Tab::Mail(0), w, c);
                                                a.notice("邮件已撤回", false, c)
                                            },
                                            w,
                                            c,
                                        )
                                    },
                                )
                            },
                        ));
                    }
                    line = line.child(actions);
                }
            }
            body = body.child(line);
        }
        body
    }

    fn preview_mail(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.players.draft else {
            return;
        };
        let id = form.id;
        let draft = match form.parse(cx) {
            Ok(d) => d,
            Err(e) => return self.notice(e.to_string(), true, cx),
        };
        let route = self.players.route("mails/preview");
        let body = json!({"draft":draft});
        self.run(
            "正在预览邮件",
            move |s| s.post(&route, &body),
            move |a, result, _, _| {
                let mail = &result["draft"];
                let mut message = format!(
                    "目标 UID {}　有效期 {} 天\n标题　{}\n附件　{}\n正文　{}",
                    string(&mail["uid"]),
                    mail["expireDays"],
                    string(&mail["subject"]),
                    attachments(mail),
                    string(&mail["content"])
                );
                let key = uuid::Uuid::new_v4().simple().to_string();
                let mut request = json!({"draft":draft,"digest":result["digest"],"key":key});
                let submit = if let Some(id) = id {
                    request["id"] = json!(id);
                    message.push_str(&format!("\n替换邮件 #{id} 并重新计算有效期。"));
                    "保存修改"
                } else {
                    "发送邮件"
                };
                a.confirm("邮件预览", message, submit, move |a, w, c| {
                    a.send_mail(request, w, c)
                })
            },
            w,
            cx,
        )
    }

    fn send_mail(&mut self, request: Value, w: &mut Window, cx: &mut Context<Self>) {
        let editing = request.get("id").is_some();
        let uid = self.players.uid().to_owned();
        let route = self.players.route(if editing {
            "mails/update"
        } else {
            "mails/send"
        });
        self.players
            .pending_mail
            .insert(uid.clone(), request.clone());
        self.run(
            "正在提交邮件",
            move |s| s.post(&route, &request),
            move |a, receipt, w, c| {
                a.players.pending_mail.remove(&uid);
                a.players.draft = None;
                let message = if receipt["alreadySent"] == true {
                    "已确认此前操作"
                } else if editing {
                    "邮件已更新"
                } else {
                    "邮件已发送"
                };
                a.player_tab(Tab::Mail(0), w, c);
                a.notice(format!("{message} · #{}", receipt["id"]), false, c)
            },
            w,
            cx,
        )
    }
}
