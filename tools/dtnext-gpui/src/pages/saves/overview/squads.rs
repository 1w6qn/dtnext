use super::*;

impl Desktop {
    fn squad_editable(&self) -> bool {
        !self.tasks.busy()
            && self.current_save_source()
            && self
                .service
                .as_ref()
                .is_some_and(|s| s.writable && !s.stopping)
            && self
                .saves
                .library
                .overview
                .as_ref()
                .is_some_and(|view| view.source == "live")
    }

    fn open_squad_slot(
        &mut self,
        squad_id: &str,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.squad_editable() || index >= 12 {
            return;
        }
        let lib = &mut self.saves.library;
        if let Some(draft) = &mut lib.squad_draft {
            if draft.id != squad_id {
                return;
            }
            draft.active = Some(index);
        } else {
            let Some(squad) = lib
                .overview
                .as_ref()
                .and_then(|v| v.squads.as_ref())
                .and_then(|rows| rows.iter().find(|row| row.id == squad_id))
            else {
                return;
            };
            let Some(mut original) = squad.member_instances.clone() else {
                return;
            };
            original.resize(12, None);
            lib.squad_draft = Some(SquadDraft {
                id: squad.id.clone(),
                slots: original.clone(),
                original,
                active: Some(index),
            });
        }
        lib.squad_query
            .update(cx, |field, cx| field.set_value(String::new(), window, cx));
        lib.squad_picker_page = 0;
        cx.notify();
    }

    fn choose_squad_member(&mut self, instance: Option<u64>, cx: &mut Context<Self>) {
        if !self.squad_editable() {
            return;
        }
        let lib = &mut self.saves.library;
        if let Some(draft) = &mut lib.squad_draft {
            if let Some(index) = draft.active.take() {
                if let Some(id) = instance {
                    if let Some(prior) = draft.slots.iter().position(|other| *other == Some(id)) {
                        draft.slots.swap(prior, index);
                    } else {
                        draft.slots[index] = Some(id);
                    }
                } else {
                    draft.slots[index] = None;
                }
            }
        }
        cx.notify();
    }

    fn save_squad_draft(&mut self, cx: &mut Context<Self>) {
        if !self.squad_editable() {
            return;
        }
        let prepared = (|| -> anyhow::Result<TaskCommand> {
            let service = self.service.as_ref().unwrap();
            let draft = self
                .saves
                .library
                .squad_draft
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("先选择编队成员"))?;
            anyhow::ensure!(draft.original != draft.slots, "编队没有改动");
            let slots: Vec<_> = draft
                .slots
                .iter()
                .map(|id| match id {
                    Some(id) => serde_json::json!({"charInstId": id}),
                    None => Value::Null,
                })
                .collect();
            let body = serde_json::json!({"slots":slots,"expectedMemberIds":draft.original});
            let mut cmd = backend::desktop_script(&self.repo, "gpui/save-squad.ps1")?;
            cmd.arg("-ServiceId")
                .arg(service.id().to_string())
                .arg("-ManagePort")
                .arg(service.manage_port.to_string())
                .arg("-ServiceWork")
                .arg(path_text(&service.work))
                .arg("-SquadId")
                .arg(&draft.id)
                .arg("-RequestJson")
                .arg(serde_json::to_string(&body)?);
            Ok(TaskCommand::mutation(cmd, backend::report_dir(&self.repo, "squad-edit")?)
                .with_report(Report::OnSuccess(Self::apply_squad_edit)))
        })();
        self.start_task(prepared, cx);
    }

    fn apply_squad_edit(&mut self, result: &Value) -> anyhow::Result<Vec<String>> {
        anyhow::ensure!(self.current_save_source() && self.service.is_some(), "本机服务已切换，请刷新核对");
        let lib = &mut self.saves.library;
        let draft = lib
            .squad_draft
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("编队编辑状态已失效，请刷新"))?;
        let ids: Vec<_> = result["slots"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("编队保存回执缺失，请刷新"))?
            .iter()
            .map(|slot| slot["charInstId"].as_u64().filter(|id| *id > 0))
            .collect();
        anyhow::ensure!(result["squadId"].as_u64().is_some_and(|id| id.to_string() == draft.id)
            && ids == draft.slots, "编队回执与提交内容不符，请刷新核对");
        let overview = lib
            .overview
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("存档已切换，请刷新"))?;
        let squad = overview
            .squads
            .as_mut()
            .and_then(|rows| rows.iter_mut().find(|row| row.id == draft.id))
            .ok_or_else(|| anyhow::anyhow!("编队已切换，请刷新"))?;
        squad.members = ids
            .iter()
            .map(|inst| {
                overview
                    .operators
                    .iter()
                    .find(|op| inst.is_some() && op.instance_id == *inst)
                    .map(|op| op.id.clone())
            })
            .collect();
        squad.member_instances = Some(ids);
        lib.squad_draft = None;
        lib.notice = Some("已保存编队；若游戏已打开编队界面，请退出该界面后重新同步。".into());
        Ok(vec!["已保存本机服编队。".into()])
    }

    fn render_squad_picker(
        &self,
        overview: &Overview,
        draft: &SquadDraft,
        active: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.appearance.palette();
        let lib = &self.saves.library;
        let query = lib.squad_query.read(cx).value().to_lowercase();
        let mut matches: Vec<_> = overview
            .operators
            .iter()
            .filter(|op| {
                op.instance_id.is_some()
                    && matches_query(&query, &op.id, label(&lib.catalog.operators, &op.id))
            })
            .collect();
        matches.sort_by(|a, b| {
            label(&lib.catalog.operators, &a.id)
                .cmp(label(&lib.catalog.operators, &b.id))
                .then(a.id.cmp(&b.id))
        });
        let pages = matches.len().div_ceil(16).max(1);
        let page = lib.squad_picker_page.min(pages - 1);
        card(
            cx,
            format!("选择第 {} 位干员", active + 1),
            "选择后先预览编队，点「保存编队」才会生效。",
        )
        .child(div().w_full().child(Input::new(&lib.squad_query).w_full()))
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    button(
                        "squad-slot-clear",
                        "清空此位",
                        false,
                        self.squad_editable() && draft.slots[active].is_some(),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.choose_squad_member(None, cx))),
                )
                .child(
                    button("squad-slot-close", "返回编队", false, true).on_click(cx.listener(
                        |ui, _, _, cx| {
                            if let Some(draft) = &mut ui.saves.library.squad_draft {
                                draft.active = None;
                            }
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("squad-picker-prev", "上一页", false, page > 0).on_click(cx.listener(
                        move |ui, _, _, cx| {
                            ui.saves.library.squad_picker_page = page.saturating_sub(1);
                            cx.notify();
                        },
                    )),
                )
                .child(div().child(format!("{} / {pages}", page + 1)))
                .child(
                    button("squad-picker-next", "下一页", false, page + 1 < pages).on_click(
                        cx.listener(move |ui, _, _, cx| {
                            ui.saves.library.squad_picker_page = (page + 1).min(pages - 1);
                            cx.notify();
                        }),
                    ),
                ),
        )
        .children(
            matches
                .is_empty()
                .then(|| div().child("没有匹配的已拥有干员。")),
        )
        .child(
            div().flex().flex_wrap().gap_2().children(
                matches
                    .into_iter()
                    .skip(page * 16)
                    .take(16)
                    .enumerate()
                    .map(|(index, op)| {
                        let instance = op.instance_id;
                        let prior = draft.slots.iter().position(|slot| *slot == instance);
                        let name = label(&lib.catalog.operators, &op.id);
                        let title = match prior {
                            Some(index) if index == active => format!("{name} · 当前"),
                            Some(index) => format!("{name} · 与第 {} 位互换", index + 1),
                            None => name.to_owned(),
                        };
                        Button::new(("squad-pick", index))
                            .w(px(260.))
                            .max_w_full()
                            .disabled(!self.squad_editable())
                            .when(draft.slots[active] == instance, |b| b.primary())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(crate::game_ui::operator_thumb(
                                        self.operator_art(&op.id, op.phase),
                                        p,
                                        30.,
                                    ))
                                    .child(div().min_w_0().truncate().child(title)),
                            )
                            .on_click(
                                cx.listener(move |ui, _, _, cx| {
                                    ui.choose_squad_member(instance, cx)
                                }),
                            )
                    }),
            ),
        )
    }

    pub(super) fn render_squad_overview(
        &self,
        overview: &Overview,
        source: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.appearance.palette();
        let lib = &self.saves.library;
        if let Some(draft) = &lib.squad_draft {
            if let Some(active) = draft.active {
                return self.render_squad_picker(overview, draft, active, cx);
            }
        }
        let writable = self.squad_editable();
        let service_writable = self
            .service
            .as_ref()
            .is_some_and(|service| service.writable && !service.stopping);
        let mut panel = card(
            cx,
            "编队",
            if overview.squad_defaults {
                "空编队预览 · 下次启动本机服务时初始化"
            } else {
                source
            },
        );
        let guidance = if writable {
            "点一个槽位选择干员，确认后保存。"
        } else if service_writable && self.tasks.busy() {
            "任务运行中，完成后可继续编辑。"
        } else if service_writable {
            "当前是快照；点上方「刷新」读取本机服务的编队。"
        } else {
            "只读预览。要修改，请用「允许存档写入」启动本机服务。"
        };
        panel = panel.child(div().text_sm().text_color(p.muted).child(guidance));
        if let Some(draft) = &lib.squad_draft {
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().text_sm().text_color(p.muted).child(
                        if draft.original != draft.slots {
                            "尚未保存"
                        } else {
                            "没有改动"
                        },
                    ))
                    .child(
                        button(
                            "squad-save",
                            "保存编队",
                            true,
                            writable && draft.original != draft.slots,
                        )
                        .on_click(cx.listener(|ui, _, _, cx| ui.save_squad_draft(cx))),
                    )
                    .child(
                        button("squad-cancel", "取消修改", false, !self.tasks.busy()).on_click(
                            cx.listener(|ui, _, _, cx| {
                                ui.saves.library.squad_draft = None;
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        let Some(squads) = &overview.squads else {
            return panel.child("暂无可读的编队数据。");
        };
        for (i, squad) in squads.iter().enumerate() {
            let id = squad.id.clone();
            let current = lib.squad_draft.as_ref().filter(|draft| draft.id == id);
            let editable = writable
                && squad.member_instances.is_some()
                && (lib.squad_draft.is_none() || current.is_some());
            let title = squad
                .name
                .as_deref()
                .filter(|n| !n.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("编队 {}", i + 1));
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .bg(p.surface)
                    .child(div().child(title))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children((0..12).map(|index| {
                                let squad_id = id.clone();
                                let char_id = if let Some(draft) = current {
                                    draft.slots[index].and_then(|inst| {
                                        overview
                                            .operators
                                            .iter()
                                            .find(|op| op.instance_id == Some(inst))
                                            .map(|op| op.id.as_str())
                                    })
                                } else {
                                    squad.members.get(index).and_then(Option::as_deref)
                                };
                                let visible = char_id
                                    .map(|id| label(&lib.catalog.operators, id))
                                    .unwrap_or("空位");
                                let item = div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .when_some(char_id, |tile, id| {
                                        tile.child(crate::game_ui::operator_thumb(
                                            self.operator_art(id, None),
                                            p,
                                            24.,
                                        ))
                                    })
                                    .child(format!("{:02} {visible}", index + 1));
                                Button::new(("squad-slot", i * 12 + index))
                                    .child(item)
                                    .disabled(!editable)
                                    .on_click(cx.listener(move |ui, _, window, cx| {
                                        ui.open_squad_slot(&squad_id, index, window, cx)
                                    }))
                            })),
                    ),
            );
        }
        panel
    }
}
