use super::*;

impl Console {
    pub(super) fn pick_save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let uid = self.players.target.read(cx).value().trim().to_owned();
        if uid.is_empty() {
            return self.notice(tr("请填写目标私服 UID"), true, cx);
        }
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择官服存档 JSON").into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let Ok(result) = request.await else {
                return;
            };
            let _ = this.update_in(cx, |app, w, cx| {
                let path = match result {
                    Ok(Some(mut paths)) if !paths.is_empty() => paths.remove(0),
                    Err(e) => return app.notice(error_text(&e), true, cx),
                    _ => return,
                };
                let route = format!("players/{}/import-save?mode=", encode(&uid));
                app.run(
                    tr("正在预览存档"),
                    move |session| {
                        ensure!(
                            path.metadata()?.len() <= 8 * 1024 * 1024,
                            tr("存档不能超过 8 MiB")
                        );
                        let data: Value = serde_json::from_slice(&std::fs::read(&path)?)
                            .context(tr("读取存档 JSON 失败"))?;
                        let preview = session.post(&format!("{route}preview"), &data)?;
                        ensure!(
                            preview["uid"] == uid && preview["applied"] == false,
                            tr("未收到有效的导入预览")
                        );
                        let exists = preview["existed"].as_bool().context(tr("未提供目标存档状态"))?;
                        let detail = tr_format!(
                            "目标私服 UID {uid}\n来源 {}　官服 UID {}　等级 {}\n{}", "Destination UID {uid}\nSource {}  Official UID {}  Level {}\n{}",
                            string(&preview["nickname"]),
                            string(&preview["sourceUid"]),
                            preview["level"],
                            path.display()
                        );
                        let apply_route = if exists {
                            let guard = preview["guard"]
                                .as_str()
                                .filter(|guard| backend::hex64(guard))
                                .context(tr("未提供存档预览凭据，请更新本地服务"))?;
                            format!("{route}replace&guard={guard}")
                        } else {
                            format!("{route}create")
                        };
                        Ok((exists, detail, apply_route, uid, data))
                    },
                    |a, (exists, detail, route, uid, data), _, _| {
                        let action = if exists {
                            tr("覆盖存档")
                        } else {
                            tr("创建存档")
                        };
                        a.confirm(tr_format!("确认{action}", "Confirm · {action}"), detail, action, move |a, w, c| {
                            a.run(
                                tr("正在导入存档"),
                                move |s| {
                                    let result = s.post(&route, &data)?;
                                    ensure!(
                                        result["uid"] == uid && result["applied"] == true,
                                        tr("未确认导入结果，请刷新核对")
                                    );
                                    let message = tr_format!("存档已导入，{}", "Save imported. {}", tr(s.sync_save(&uid)));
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
        let Ok(seconds @ 1..=86400) = self.players.seconds.read(cx).value().trim().parse::<u32>()
        else {
            return self.notice(tr("快进时长应为 1 至 86400 秒的整数"), true, cx);
        };
        let uid = self.players.uid().to_owned();
        let route = self.players.route("building/fast-forward");
        self.run(
            tr("正在预览快进"),
            move |s| {
                let preview = s.post(&route, &json!({"deltaTime":seconds}))?;
                ensure!(
                    preview["uid"] == uid && preview["applied"] == false,
                    tr("未收到有效的快进预览")
                );
                Ok((
                    uid,
                    route,
                    preview["serial"].as_u64().context(tr("缺少快进序号"))?,
                ))
            },
            move |a, (uid, route, serial), _, _| {
                a.confirm(
                    tr("基建快进预览"),
                    tr_format!("将 UID {uid} 的基建快进 {seconds} 秒。进度将保存，其他玩法时钟不变。", "Advance the base for UID {uid} by {seconds} seconds. Progress will be saved. Other game clocks stay unchanged."),
                    tr("确认快进"),
                    move |a, w, c| {
                        a.run(
                            tr("正在快进基建"),
                            move |s| {
                                let result = s
                                    .post(
                                        &route,
                                        &json!({"deltaTime":seconds,"expectedSerial":serial}),
                                    )
                                    .context(tr("请核对基建进度后再重试"))?;
                                ensure!(
                                    result["uid"] == uid
                                        && result["applied"] == true
                                        && result["serial"] == serial + 1,
                                    tr("未确认快进结果，请先核对基建进度")
                                );
                                Ok(tr(s.sync_save(&uid)))
                            },
                            move |a, sync, w, c| {
                                a.player_tab(Tab::Partition("building".into()), w, c);
                                a.notice(tr_format!("基建已快进 {seconds} 秒，{sync}", "Advanced base time by {seconds} seconds. {sync}"), false, c);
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
            tr_format!(
                "{} / {} 个备份位　恢复需预留一个空位", "{} / {} backup slots used. Leave one slot free to restore.",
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
                tr("创建备份"),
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
            return body.child(empty(tr("暂无备份"), p));
        }
        for (i, entry) in entries.iter().enumerate() {
            let name = match string(&entry["label"]) {
                "" => tr("手动备份"),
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
                            d.child(label(tr("需切回原内容包"), 13., p.warning))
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
                        tr("恢复"),
                        false,
                        p,
                        cx,
                        move |a, w, c| a.preview_restore(id.clone(), detail.clone(), w, c),
                    ));
                }
                line = line.child(command(
                    ("delete", i),
                    "",
                    tr("删除"),
                    false,
                    p,
                    cx,
                    move |a, _, _| {
                        let body = json!({"action":"delete","id":id});
                        a.confirm(
                            tr("删除备份"),
                            tr_format!("{detail}\n仅删除这份备份，当前存档不变。", "{detail}\nThis deletes only the backup. The current save stays intact."),
                            tr("删除备份"),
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
            tr("正在比对存档"),
            move |s| s.post(&route, &body),
            move |a, preview, _, c| {
                if preview["equal"] == true {
                    return a.notice(tr("当前存档和备份一致"), false, c);
                }
                if preview["canRestore"] != true {
                    return a.notice(tr("请先腾出一个备份位"), true, c);
                }
                for (key, title) in [("added", tr("新增")), ("removed", tr("移除")), ("changed", tr("改写"))]
                {
                    let keys = list(&preview[key]);
                    if !keys.is_empty() {
                        detail.push_str(&format!(
                            "\n{title}　{}",
                            keys.iter().map(string).collect::<Vec<_>>().join(tr("、"))
                        ));
                    }
                }
                detail.push_str(
                    tr("\n恢复会自动备份当前存档并通知本机游戏同步。邮件、社交和支付记录保持不变。"),
                );
                let body = json!({"action":"restore","id":id,"guard":preview["guard"]});
                a.confirm(
                    tr("恢复玩家存档"),
                    detail,
                    tr("确认恢复"),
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
            tr("正在更新备份"),
            move |s| {
                let result = s.post(&route, &body)?;
                let sync = (body["action"] == "restore" && result["applied"] == true)
                    .then(|| tr(s.sync_save(&uid)));
                Ok((result, sync))
            },
            move |a, (result, sync), w, c| {
                let message = match string(&action) {
                    "create" => {
                        let uid = a.players.uid().to_owned();
                        a.players.pending_backup.remove(&uid);
                        a.players.remark.update(c, |s, c| s.set_value("", w, c));
                        if result["alreadyCreated"] == true {
                            tr("已确认备份存在")
                        } else {
                            tr("备份已创建")
                        }
                    }
                    "restore" if result["applied"] == true => tr("存档已恢复，已保留恢复前备份"),
                    "restore" => tr("无需恢复"),
                    _ => tr("备份已删除"),
                };
                a.player_tab(Tab::Backups, w, c);
                if let Some(status) = sync {
                    a.notice(tr_format!("{message}，{status}", "{message}. {status}"), false, c)
                } else {
                    a.notice(message, false, c)
                }
            },
            w,
            cx,
        )
    }
}
