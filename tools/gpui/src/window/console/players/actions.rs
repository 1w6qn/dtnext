mod mail {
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
                                chrono::DateTime::parse_from_rfc3339(value)
                                    .map(|date| date.timestamp())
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
                    body = body
                        .child(bold(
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
                        );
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
                    .min(filtered.len().saturating_sub(1) / 12);
                body = body.child(row().gap(px(8.)).child(edit(&v.mail_template_query)).child(
                    command(
                        "close-mail-templates",
                        "",
                        "关闭",
                        false,
                        p,
                        cx,
                        |a, _, _| a.players.mail_templates = Value::Null,
                    ),
                ));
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
                if (page + 1) * 12 < filtered.len() {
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
                for (index, entry) in filtered.into_iter().skip(page * 12).take(12).enumerate() {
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
                        let entry = (*entry).clone();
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
                    body = body.child(line);
                }
                body = body.child(pager);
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

        fn load_mail_templates(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
}

mod saves {
    use super::*;

    impl Console {
        pub(super) fn pick_save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
            let uid = self.players.target.read(cx).value().trim().to_owned();
            if uid.is_empty() {
                return self.notice("请填写目标私服 UID", true, cx);
            }
            let request = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("选择官服存档 JSON".into()),
            });
            cx.spawn_in(w, async move |this, cx| {
                let Ok(result) = request.await else {
                    return;
                };
                let _ = this.update_in(cx, |app, w, cx| {
                    let path = match result {
                        Ok(Some(mut paths)) if !paths.is_empty() => paths.remove(0),
                        Err(e) => return app.notice(e.to_string(), true, cx),
                        _ => return,
                    };
                    let route = format!("players/{}/import-save?mode=", encode(&uid));
                    app.run(
                        "正在预览存档",
                        move |session| {
                            ensure!(
                                path.metadata()?.len() <= 8 * 1024 * 1024,
                                "存档不能超过 8 MiB"
                            );
                            let data: Value = serde_json::from_slice(&std::fs::read(&path)?)
                                .context("读取存档 JSON 失败")?;
                            let preview = session.post(&format!("{route}preview"), &data)?;
                            ensure!(
                                preview["uid"] == uid && preview["applied"] == false,
                                "未收到有效的导入预览"
                            );
                            let exists =
                                preview["existed"].as_bool().context("未提供目标存档状态")?;
                            let detail = format!(
                                "目标私服 UID {uid}\n来源 {}　官服 UID {}　等级 {}\n{}",
                                string(&preview["nickname"]),
                                string(&preview["sourceUid"]),
                                preview["level"],
                                path.display()
                            );
                            let apply_route = if exists {
                                let guard = preview["guard"]
                                    .as_str()
                                    .filter(|guard| backend::hex64(guard))
                                    .context("未提供存档预览凭据，请更新本地服务")?;
                                format!("{route}replace&guard={guard}")
                            } else {
                                format!("{route}create")
                            };
                            Ok((exists, detail, apply_route, uid, data))
                        },
                        |a, (exists, detail, route, uid, data), _, _| {
                            let action = if exists {
                                "覆盖存档"
                            } else {
                                "创建存档"
                            };
                            a.confirm(format!("确认{action}"), detail, action, move |a, w, c| {
                                a.run(
                                    "正在导入存档",
                                    move |s| {
                                        let result = s.post(&route, &data)?;
                                        ensure!(
                                            result["uid"] == uid && result["applied"] == true,
                                            "未确认导入结果，请刷新核对"
                                        );
                                        let message = format!("存档已导入，{}", s.sync_save(&uid));
                                        Ok((uid, message))
                                    },
                                    move |a, (uid, message), w, c| {
                                        a.players.query.update(c, |q, c| q.set_value(uid, w, c));
                                        a.players.importing = false;
                                        a.players.draft = None;
                                        a.search_players(false, w, c);
                                        a.notice(message, false, c);
                                    },
                                    w,
                                    c,
                                )
                            })
                        },
                        w,
                        cx,
                    );
                });
            })
            .detach();
        }

        pub(super) fn fast_forward(&mut self, w: &mut Window, cx: &mut Context<Self>) {
            let Ok(seconds @ 1..=86400) =
                self.players.seconds.read(cx).value().trim().parse::<u32>()
            else {
                return self.notice("快进时长应为 1 至 86400 秒的整数", true, cx);
            };
            let uid = self.players.uid().to_owned();
            let route = self.players.route("building/fast-forward");
            self.run(
                "正在预览快进",
                move |s| {
                    let preview = s.post(&route, &json!({"deltaTime":seconds}))?;
                    ensure!(
                        preview["uid"] == uid && preview["applied"] == false,
                        "未收到有效的快进预览"
                    );
                    Ok((
                        uid,
                        route,
                        preview["serial"].as_u64().context("缺少快进序号")?,
                    ))
                },
                move |a, (uid, route, serial), _, _| {
                    a.confirm(
                        "基建快进预览",
                        format!(
                            "将 UID {uid} 的基建快进 {seconds} 秒。进度将保存，其他玩法时钟不变。"
                        ),
                        "确认快进",
                        move |a, w, c| {
                            a.run(
                                "正在快进基建",
                                move |s| {
                                    let result = s
                                        .post(
                                            &route,
                                            &json!({"deltaTime":seconds,"expectedSerial":serial}),
                                        )
                                        .context("请核对基建进度后再重试")?;
                                    ensure!(
                                        result["uid"] == uid
                                            && result["applied"] == true
                                            && result["serial"] == serial + 1,
                                        "未确认快进结果，请先核对基建进度"
                                    );
                                    Ok(s.sync_save(&uid))
                                },
                                move |a, sync, w, c| {
                                    a.player_tab(Tab::Partition("building".into()), w, c);
                                    a.notice(format!("基建已快进 {seconds} 秒，{sync}"), false, c);
                                },
                                w,
                                c,
                            )
                        },
                    )
                },
                w,
                cx,
            )
        }

        pub(super) fn backups(&self, cx: &Context<Self>) -> Div {
            let p = self.theme.palette();
            let v = &self.players;
            let entries = list(&v.data["entries"]);
            let mut body = col().gap(px(12.)).child(label(
                format!(
                    "{} / {} 个备份位　恢复需预留一个空位",
                    entries.len(),
                    v.data["limit"]
                ),
                14.,
                p.muted,
            ));
            if !self.readonly() {
                body = body.child(row().gap(px(8.)).child(edit(&v.remark)).child(command(
                    "backup",
                    "archive",
                    "创建备份",
                    true,
                    p,
                    cx,
                    |a, w, c| {
                        let label = a.players.remark.read(c).value().trim().to_owned();
                        let uid = a.players.uid().to_owned();
                        let pending = a.players.pending_backup.entry(uid).or_default();
                        if pending["label"] != label {
                            let id = uuid::Uuid::new_v4().simple().to_string();
                            *pending = json!({"action":"create","label":label,"id":id});
                        }
                        let body = pending.clone();
                        a.write_backup(body, w, c)
                    },
                )));
            }
            if entries.is_empty() {
                return body.child(empty("暂无备份", p));
            }
            for (i, entry) in entries.iter().enumerate() {
                let name = match string(&entry["label"]) {
                    "" => "手动备份",
                    name => name,
                };
                let when = date(&entry["createdAt"]);
                let id = entry["id"].clone();
                let compatible = entry["packageHash"] == v.data["currentPackageHash"];
                let mut line = row()
                    .gap(px(6.))
                    .pt(px(10.))
                    .border_t_1()
                    .border_color(p.border.opacity(0.35))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(bold(name.to_owned(), 15., p.text).truncate())
                            .child(label(
                                format!(
                                    "{when} · {:.1} KiB",
                                    entry["size"].as_f64().unwrap_or_default() / 1024.
                                ),
                                13.,
                                p.muted,
                            ))
                            .when(!compatible, |d| {
                                d.child(label("需切回原内容包", 13., p.warning))
                            }),
                    );
                if !self.readonly() {
                    let detail = format!("UID {}\n{name} · {when}", v.uid());
                    if compatible {
                        let id = id.clone();
                        let detail = detail.clone();
                        line = line.child(command(
                            ("restore", i),
                            "",
                            "恢复",
                            false,
                            p,
                            cx,
                            move |a, w, c| a.preview_restore(id.clone(), detail.clone(), w, c),
                        ));
                    }
                    line = line.child(command(
                        ("delete", i),
                        "",
                        "删除",
                        false,
                        p,
                        cx,
                        move |a, _, _| {
                            let body = json!({"action":"delete","id":id});
                            a.confirm(
                                "删除备份",
                                format!("{detail}\n仅删除这份备份，当前存档不变。"),
                                "删除备份",
                                move |a, w, c| a.write_backup(body, w, c),
                            )
                        },
                    ));
                }
                body = body.child(line);
            }
            body
        }

        fn preview_restore(
            &mut self,
            id: Value,
            mut detail: String,
            w: &mut Window,
            cx: &mut Context<Self>,
        ) {
            let route = self.players.route("backups");
            let body = json!({"action":"preview","id":id});
            self.run(
                "正在比对存档",
                move |s| s.post(&route, &body),
                move |a, preview, _, c| {
                    if preview["equal"] == true {
                        return a.notice("当前存档和备份一致", false, c);
                    }
                    if preview["canRestore"] != true {
                        return a.notice("请先腾出一个备份位", true, c);
                    }
                    for (key, title) in
                        [("added", "新增"), ("removed", "移除"), ("changed", "改写")]
                    {
                        let keys = list(&preview[key]);
                        if !keys.is_empty() {
                            detail.push_str(&format!(
                                "\n{title}　{}",
                                keys.iter().map(string).collect::<Vec<_>>().join("、")
                            ));
                        }
                    }
                    detail.push_str(
                        "\n恢复会自动备份当前存档并通知本机游戏同步。邮件、社交和支付记录保持不变。",
                    );
                    let body = json!({"action":"restore","id":id,"guard":preview["guard"]});
                    a.confirm(
                        "恢复玩家存档",
                        detail,
                        "确认恢复",
                        move |a, w, c| a.write_backup(body, w, c),
                    )
                },
                w,
                cx,
            )
        }

        fn write_backup(&mut self, body: Value, w: &mut Window, cx: &mut Context<Self>) {
            let route = self.players.route("backups");
            let uid = self.players.uid().to_owned();
            let action = body["action"].clone();
            self.run(
                "正在更新备份",
                move |s| {
                    let result = s.post(&route, &body)?;
                    let sync = (body["action"] == "restore" && result["applied"] == true)
                        .then(|| s.sync_save(&uid));
                    Ok((result, sync))
                },
                move |a, (result, sync), w, c| {
                    let message = match string(&action) {
                        "create" => {
                            let uid = a.players.uid().to_owned();
                            a.players.pending_backup.remove(&uid);
                            a.players.remark.update(c, |s, c| s.set_value("", w, c));
                            if result["alreadyCreated"] == true {
                                "已确认备份存在"
                            } else {
                                "备份已创建"
                            }
                        }
                        "restore" if result["applied"] == true => "存档已恢复，已保留恢复前备份",
                        "restore" => "无需恢复",
                        _ => "备份已删除",
                    };
                    a.player_tab(Tab::Backups, w, c);
                    if let Some(status) = sync {
                        a.notice(format!("{message}，{status}"), false, c)
                    } else {
                        a.notice(message, false, c)
                    }
                },
                w,
                cx,
            )
        }
    }
}
