use super::*;

impl Console {
    pub(super) fn mail_retry(&self, body: Div, request: &Value, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let request = request.clone();
        body.child(div().text_color(p.warning).child(format!(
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
        )
    }

    pub(super) fn mail_editor(&self, mut body: Div, draft: &Draft, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        if !draft.collection.is_empty() {
            body = body.child(
                row()
                    .gap(px(8.))
                    .child(label(
                        format!("原生盖戳：{}", draft.collection),
                        14.,
                        p.muted,
                    ))
                    .child(command(
                        "unstamp-mail",
                        "",
                        "取消盖戳（可自由修改）",
                        false,
                        p,
                        cx,
                        |a, _, _| {
                            if let Some(draft) = a.players.draft.as_mut() {
                                draft.collection.clear();
                            }
                        },
                    )),
            );
        }
        body.child(bold(
            draft
                .id
                .map(|id| format!("编辑邮件 #{id}"))
                .unwrap_or_else(|| "新建邮件".to_owned()),
            16.,
            p.text,
        ))
        .child(Input::new(&draft.sender))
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
        )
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
                if !string(&mail["collectionId"]).is_empty() {
                    message.push_str(&format!(
                        "\n本地补发盖戳 {}，领取才归档；不代表曾在官服收取。",
                        string(&mail["collectionId"])
                    ));
                }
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
