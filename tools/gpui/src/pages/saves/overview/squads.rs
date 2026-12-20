use super::*;
use anyhow::Context as _;
use super::squad_edit::{self, Answer, Draft, Members, Phase, Review, Scope};

impl Library {
    fn next_squad_serial(&mut self) -> u64 {
        self.squad_serial = self.squad_serial.wrapping_add(1);
        self.squad_serial
    }
}

impl Desktop {
    fn squad_scope(&self) -> Option<Scope> {
        let service = self.service.as_ref().filter(|s| s.writable && !s.stopping)?;
        let view = self.saves.library.overview.as_ref()?;
        if !self.current_save_source() || view.source != "live" || view.uid.as_deref() != Some("1")
            || self.connections.target != crate::pages::remote_launch::LaunchTarget::Local
            || !self.release().is_ok_and(|r|r.id==service.release_id)
        {
            return None;
        }
        let source = self.save_overview_source();
        Some(Scope {
            slot: source.slot,
            package: source.package,
            pid: service.id(),
            port: service.manage_port,
            work: service.work.clone(),
        })
    }

    fn squad_editable(&self) -> bool {
        !self.tasks.busy() && self.squad_scope().is_some() && self.live_write_guard().is_ok()
    }

    fn open_squad_slot(
        &mut self,
        squad_id: &str,
        index: usize,
        view: (u64, u64),
        serial: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.live_write_guard().is_err() { return; }
        let Some(scope) = self.squad_scope() else { return };
        let lib = &mut self.saves.library;
        if self.tasks.busy() || index >= squad_edit::SIZE
            || lib.display_revision() != view || lib.squad_serial != serial
        {
            return;
        }
        if lib.squad_draft.as_ref().is_some_and(|draft| {
            draft.id != squad_id || draft.scope != scope || draft.phase != Phase::Edit
        }) {
            return;
        }
        let next = lib.next_squad_serial();
        if lib.squad_draft.is_none() {
            let Some(original) = lib.overview.as_ref()
                .and_then(|v| v.squads.as_ref())
                .and_then(|rows| rows.iter().find(|row| row.id == squad_id))
                .and_then(|squad| squad.member_instances.as_deref())
            else { return };
            lib.squad_draft = Draft::new(scope, squad_id.to_owned(), original, next);
        }
        let Some(draft) = &mut lib.squad_draft else { return };
        draft.active = Some(index);
        draft.serial = next;
        lib.squad_notice = None;
        lib.notice = None;
        lib.squad_query.update(cx, |field, cx| field.set_value(String::new(), window, cx));
        lib.squad_picker_page = 0;
        cx.notify();
    }

    fn choose_squad_member(&mut self, pick: (u64, usize), instance: Option<u64>, cx: &mut Context<Self>) {
        if self.live_write_guard().is_err() { return; }
        let Some(scope) = self.squad_scope() else { return };
        let lib = &mut self.saves.library;
        if self.tasks.busy()
            || lib.squad_draft.as_ref().is_none_or(|draft| {
                draft.scope != scope || (draft.serial, draft.active) != (pick.0, Some(pick.1))
            })
            || instance.is_some_and(|id| lib.overview.as_ref().is_none_or(|view| {
                view.operators.iter().filter(|op| op.instance_id == Some(id)).count() != 1
            }))
        {
            return;
        }
        let next = lib.next_squad_serial();
        if let Some(draft) = &mut lib.squad_draft {
            draft.choose(next, instance);
            if !draft.blocks_exit() { lib.squad_draft = None; }
        }
        cx.notify();
    }

    fn close_squad_picker(&mut self, pick: (u64, usize), cx: &mut Context<Self>) {
        let lib = &mut self.saves.library;
        if lib.squad_draft.as_ref().is_none_or(|draft| {
            (draft.serial, draft.active) != (pick.0, Some(pick.1))
        }) {
            return;
        }
        let serial = lib.next_squad_serial();
        if let Some(draft) = &mut lib.squad_draft {
            draft.active = None;
            draft.serial = serial;
            if !draft.blocks_exit() { lib.squad_draft = None; }
        }
        cx.notify();
    }

    fn start_squad_io(&mut self, serial: u64, verify: bool, cx: &mut Context<Self>) {
        if !verify {
            if let Err(reason) = self.live_write_guard() {
                self.saves.library.squad_notice = Some(reason);
                cx.notify();
                return;
            }
        }
        let Some(scope) = self.squad_scope() else { return };
        if self.tasks.busy() { return; }
        let lib = &mut self.saves.library;
        let next = lib.squad_serial.wrapping_add(1);
        let Some(draft) = lib.squad_draft.as_ref().filter(|d| d.serial == serial && d.scope == scope) else { return };
        let phase = match (verify, draft.phase) {
            (true, Phase::Review(prior)) => Phase::Checking(prior),
            (false, _) if draft.can_save() => Phase::Sending,
            _ => return,
        };
        // Reuse the original intent on manual retries. Request serials only guard
        // the individual async replies; they cannot identify the committed write.
        if verify && draft.operation.is_none() { return; }
        let operation = draft.operation.clone().unwrap_or_else(|| {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default().as_nanos();
            format!("{:032x}", nanos ^ ((std::process::id() as u128) << 96) ^ u128::from(next))
        });
        let prepared = (|| -> anyhow::Result<TaskCommand> {
            let package = scope.package.as_ref().and_then(|p| p.file_name()?.to_str())
                .filter(|hash| backend::hex64(hash)).context("未确认本机服务的内容包，请重新载入")?;
            let mut cmd = backend::desktop_job(&self.repo, "save-squad")?;
            cmd.arg("-ServiceId").arg(scope.pid.to_string())
                .arg("-ManagePort").arg(scope.port.to_string())
                .arg("-ServiceWork").arg(path_text(&scope.work))
                .arg("-SquadId").arg(&draft.id)
                .arg("-OperationId").arg(&operation)
                .arg("-PackageHash").arg(package)
                .arg("-RequestId").arg(next.to_string());
            let directory = backend::report_dir(&self.repo, "squad-edit")?;
            let report = Report::OnSuccess(Self::apply_squad_edit);
            if verify {
                cmd.arg("-Verify");
                Ok(TaskCommand::json(cmd, directory, report)
                    .with_read_timeout(Duration::from_secs(8)))
            } else {
                let slots: Vec<_> = draft.slots.iter().map(|id| match id {
                    Some(id) => serde_json::json!({"charInstId": id}),
                    None => Value::Null,
                }).collect();
                let body = serde_json::json!({"slots":slots,"expectedMemberIds":draft.original});
                cmd.arg("-RequestJson").arg(serde_json::to_string(&body)?);
                Ok(TaskCommand::mutation(cmd, directory).with_report(report))
            }
        })();
        if prepared.is_ok() {
            if let Some(draft) = &mut lib.squad_draft {
                draft.phase = phase;
                draft.operation = Some(operation);
                draft.auto_check = !verify;
                draft.serial = next;
                lib.squad_serial = next;
                lib.squad_notice = None;
                lib.notice = None;
            }
        }
        self.start_task(prepared, cx);
    }

    fn write_observed_members(overview: &mut Overview, id: &str, instances: Members) {
        if let Some(squad) = overview.squads.as_mut().and_then(|rows| rows.iter_mut().find(|row| row.id == id)) {
            squad.members = instances.iter().map(|member| {
                overview.operators.iter()
                    .find(|op| member.is_some() && op.instance_id == *member)
                    .map(|op| op.id.clone())
            }).collect();
            squad.member_instances = Some(instances.into());
        }
    }

    fn apply_squad_edit(&mut self, value: &Value) -> anyhow::Result<Vec<String>> {
        let scope = self.squad_scope().context("本机服务已切换，不应用旧编队回执")?;
        let lib = &mut self.saves.library;
        let draft = lib.squad_draft.as_mut().context("编队草稿已切换，不应用旧回执")?;
        let overview = lib.overview.as_mut().context("存档已切换，不应用旧编队回执")?;
        anyhow::ensure!(overview.squads.as_ref().is_some_and(|rows| rows.iter().any(|row| row.id == draft.id)),
            "编队已切换，不应用旧回执");
        let checking = matches!(draft.phase, Phase::Checking(_));
        let answer = draft.answer(&scope, value);
        let notice = match answer {
            Answer::Stale => anyhow::bail!("收到已失效的编队回执，未应用"),
            Answer::Saved(members) | Answer::Matches(members) => {
                Self::write_observed_members(overview, &draft.id, members);
                let note = if checking {
                    if value["committed"] == true {
                        "已按操作号查到保存回执，当前编队一致。没有再次写入。"
                    } else {
                        "当前编队与草稿一致，未查到本次操作回执。没有再次写入。"
                    }
                } else {
                    "已保存编队。若游戏停留在编队页，请退出该页后重新同步。"
                };
                if value["committed"] == true {
                    self.workspace.ledger.confirm(Page::SaveLibrary, "保存编队", None);
                }
                lib.squad_draft = None;
                note
            }
            Answer::Review { observed } => {
                if let Some(members) = observed {
                    Self::write_observed_members(overview, &draft.id, members);
                    if draft.phase == Phase::Review(Review::Original) {
                        "未查到本次回执，仍是原编队。可沿用本次操作号重试。"
                    } else if value["committed"] == true {
                        "本次已提交，但编队之后又有变更。请按当前成员重新编辑，不要重试。"
                    } else {
                        "当前编队有其他改动，草稿未覆盖它。请取消草稿后按当前编队重新编辑。"
                    }
                } else if checking {
                    "未取得有效编队核对结果，可再次只读核对。"
                } else if draft.phase == Phase::Review(Review::Conflict) {
                    "提交被拒绝：编队已变化。先核对当前成员。"
                } else {
                    "未确认提交结果。先只读核对，不会自动再次保存。"
                }
            }
        };
        lib.squad_notice = Some(notice);
        Ok(vec![notice.into()])
    }

    pub(crate) fn finish_squad_job(&mut self) {
        let lib = &mut self.saves.library;
        if let Some(draft) = &mut lib.squad_draft {
            let checking = matches!(draft.phase, Phase::Checking(_));
            if draft.unanswered() {
                lib.squad_notice = Some(if checking {
                    "核对已取消或未返回；请再次核对。"
                } else {
                    "未收到编队提交回执。先只读核对，不会自动再次保存。"
                });
            }
        }
    }

    pub(crate) fn check_unconfirmed_squad(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.page != Page::SaveLibrary { return; }
        let Some(scope) = self.squad_scope() else { return };
        let Some(draft) = self.saves.library.squad_draft.as_mut() else { return };
        if !draft.auto_check || draft.scope != scope ||
            draft.phase != Phase::Review(Review::Unconfirmed) { return; }
        draft.auto_check = false;
        let serial = draft.serial;
        self.start_squad_io(serial, true, cx);
    }

    fn render_squad_picker(
        &self,
        overview: &Overview,
        draft: &Draft,
        active: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.appearance.palette();
        let lib = &self.saves.library;
        let pick = (draft.serial, active);
        let query = lib.squad_query.read(cx).value().to_lowercase();
        let mut matches: Vec<_> = overview
            .operators
            .iter()
            .filter(|op| {
                op.instance_id.is_some_and(squad_edit::valid_instance)
                    && matches_query(&query, &op.id, label(&lib.catalog.operators, &op.id))
            })
            .collect();
        matches.sort_by(|a, b| {
            label(&lib.catalog.operators, &a.id)
                .cmp(label(&lib.catalog.operators, &b.id))
                .then(a.id.cmp(&b.id)).then(a.instance_id.cmp(&b.instance_id))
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
                    .on_click(cx.listener(move |ui, _, _, cx| ui.choose_squad_member(pick, None, cx))),
                )
                .child(
                    button("squad-slot-close", "返回编队", false, true).on_click(cx.listener(
                        move |ui, _, _, cx| ui.close_squad_picker(pick, cx),
                    )),
                )
                .child(
                    button("squad-picker-prev", "上一页", false, page > 0).on_click(cx.listener(
                        move |ui, _, _, cx| {
                            let lib = &mut ui.saves.library;
                            if lib.squad_draft.as_ref().is_some_and(|d| (d.serial,d.active) == (pick.0,Some(pick.1))) {
                                lib.squad_picker_page = page.saturating_sub(1);
                                cx.notify();
                            }
                        },
                    )),
                )
                .child(div().child(format!("{} / {pages}", page + 1)))
                .child(
                    button("squad-picker-next", "下一页", false, page + 1 < pages).on_click(
                        cx.listener(move |ui, _, _, cx| {
                            let lib = &mut ui.saves.library;
                            if lib.squad_draft.as_ref().is_some_and(|d| (d.serial,d.active) == (pick.0,Some(pick.1))) {
                                lib.squad_picker_page = (page + 1).min(pages - 1);
                                cx.notify();
                            }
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
                                    ui.choose_squad_member(pick, instance, cx)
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
        let scope = self.squad_scope();
        let draft = lib.squad_draft.as_ref().filter(|d| scope.as_ref() == Some(&d.scope));
        if let Some((draft, active)) = draft.and_then(|d| d.active.map(|active| (d, active))) {
            return self.render_squad_picker(overview, draft, active, cx);
        }
        let writable = self.squad_editable();
        let view = lib.display_revision();
        let serial = lib.squad_serial;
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
            self.live_write_guard().err().unwrap_or("请刷新本机服务的编队。")
        } else {
            "只读预览。要修改，请用「允许存档写入」启动本机服务。"
        };
        panel = panel.child(div().text_sm().text_color(p.muted).child(guidance));
        panel = panel.when_some(lib.squad_notice, |panel, note| {
            panel.child(div().text_sm().text_color(p.muted).child(note))
        });
        if let Some(draft) = draft {
            let token = draft.serial;
            let status = match draft.phase {
                Phase::Sending => "正在提交，等待回执",
                Phase::Checking(_) => "正在只读核对",
                Phase::Review(_) => "保留草稿，未再次提交",
                Phase::Edit if draft.dirty() => "尚未保存：高亮的是更改槽位",
                _ => "没有改动",
            };
            panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().text_sm().text_color(p.muted).child(status))
                .when(matches!(draft.phase, Phase::Edit | Phase::Review(Review::Original)), |row| {
                    let title = if draft.phase == Phase::Edit { "保存编队" } else { "重试提交" };
                    row.child(button("squad-save", title, true, writable && draft.can_save())
                        .on_click(cx.listener(move |ui, _, _, cx| ui.start_squad_io(token, false, cx))))
                })
                .when(matches!(draft.phase, Phase::Review(_)), |row| {
                    row.child(button("squad-verify", "核对当前编队", true, !self.tasks.busy() && scope.is_some())
                        .on_click(cx.listener(move |ui, _, _, cx| ui.start_squad_io(token, true, cx))))
                })
                .child(button("squad-cancel", "取消草稿", false, !self.tasks.busy()).on_click(
                    cx.listener(move |ui, _, _, cx| {
                        let Some(scope) = ui.squad_scope() else { return };
                        if ui.tasks.busy() { return; }
                        let lib = &mut ui.saves.library;
                        if lib.squad_draft.as_ref().is_some_and(|d| d.serial == token && d.scope == scope) {
                            let uncertain = lib.squad_draft.as_ref().is_some_and(|d| matches!(d.phase, Phase::Review(_)));
                            lib.squad_draft = None;
                            lib.next_squad_serial();
                            lib.notice = None;
                            lib.squad_notice = Some(if uncertain {
                                "已放弃草稿。取消不撤销可能已提交的编队；可刷新查看当前成员。"
                            } else { "已取消未保存的编队修改。" });
                            cx.notify();
                        }
                    }),
                )));
        }
        if let Some(draft) = draft.filter(|d| d.dirty()) {
            let changes = draft.changes(|instance| {
                overview.operators.iter().find(|op| op.instance_id == Some(instance))
                    .map(|op| label(&lib.catalog.operators, &op.id).to_owned())
                    .unwrap_or_else(|| format!("实例 #{instance}"))
            });
            panel = panel.child(div().flex().flex_wrap().gap_2().text_sm()
                .children(changes.into_iter().map(|desc| div().child(desc))));
            if let Some(code) = draft.operation.as_ref() {
                panel = panel.child(div().text_xs().text_color(p.muted).child(format!("本次操作 · {code}")));
            }
        }
        let Some(squads) = &overview.squads else {
            return panel.child("暂无可读的编队数据。");
        };
        if squads.is_empty() { return panel.child("此档暂无编队。"); }
        let selected = draft.and_then(|d| squads.iter().position(|s| s.id == d.id))
            .unwrap_or(lib.squad_index.min(squads.len() - 1));
        let page = selected / 6;
        let first = page * 6;
        let mut bar = div().flex().flex_wrap().gap_1().items_center();
        for i in first..(first + 6).min(squads.len()) {
            bar = bar.child(crate::window::choice(Button::new(("squad-index", i))
                .label(format!("第 {} 队", i + 1)).disabled(draft.is_some()), selected == i, cx)
                .on_click(cx.listener(move |ui, _, _, cx| {
                    let lib = &mut ui.saves.library;
                    if lib.squad_draft.is_none() && lib.display_revision() == view && lib.squad_serial == serial {
                        lib.squad_index = i;
                        lib.next_squad_serial();
                        lib.squad_notice = None;
                        cx.notify();
                    }
                })));
        }
        if squads.len() > 6 {
            for (key, title, target) in [
                ("squad-prev", "前六队", first.checked_sub(6)),
                ("squad-next", "后六队", (first + 6 < squads.len()).then_some(first + 6))
            ] {
                bar = bar.child(button(key, title, false, target.is_some() && draft.is_none())
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        let lib = &mut ui.saves.library;
                        let Some(target) = target else { return };
                        if lib.squad_draft.is_none() && lib.display_revision() == view && lib.squad_serial == serial {
                            lib.squad_index = target;
                            lib.next_squad_serial();
                            lib.squad_notice = None;
                            cx.notify();
                        }
                    })));
            }
        }
        panel = panel.child(bar);
        if let Some((i, squad)) = squads.iter().enumerate().nth(selected) {
            let id = squad.id.clone();
            let current = draft.filter(|draft| draft.id == id);
            let editable = writable && squad_edit::valid_squad_id(&id)
                && squad.member_instances.as_ref().is_some_and(|original| {
                    original.len() <= squad_edit::SIZE && original.iter().flatten().all(|id| squad_edit::valid_instance(*id))
                })
                && (draft.is_none() || current.is_some_and(|d| d.phase == Phase::Edit));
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
                    .p_4()
                    .rounded(px(20.))
                    .bg(p.surface)
                    .child(div().text_lg().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children((0..squad_edit::SIZE).map(|index| {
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
                                let visible = |character: Option<&str>, instance: Option<u64>| {
                                    character.map(|id| label(&lib.catalog.operators, id).to_owned())
                                        .or_else(|| instance.map(|id| format!("实例 #{id}")))
                                        .unwrap_or_else(|| "空位".into())
                                };
                                let observed = squad.member_instances.as_ref().and_then(|m| m.get(index)).copied().flatten();
                                let proposed = current.map_or(observed, |d| d.slots[index]);
                                let label = visible(char_id, proposed);
                                let changed = current.is_some_and(|d| d.original[index] != d.slots[index]);
                                let different = current.is_some_and(|d| d.phase == Phase::Review(Review::Different) && proposed != observed);
                                let item = div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .when_some(char_id, |tile, id| {
                                        tile.child(crate::game_ui::operator_thumb(
                                            self.operator_art(id, None),
                                            p,
                                            32.,
                                        ).rounded(px(10.)))
                                    })
                                    .child(if different {
                                        format!("{:02} 草稿：{label} · 当前：{}", index + 1,
                                            visible(squad.members.get(index).and_then(Option::as_deref), observed))
                                    } else { format!("{:02} {label}", index + 1) })
                                    .when(changed, |row| row.text_color(p.accent));
                                Button::new(("squad-slot", i * 12 + index))
                                    .rounded(px(14.)).h_auto().py_2().bg(if changed { p.selected } else { p.panel })
                                    .child(item)
                                    .disabled(!editable)
                                    .on_click(cx.listener(move |ui, _, window, cx| {
                                        ui.open_squad_slot(&squad_id, index, view, serial, window, cx)
                                    }))
                            })),
                    ),
            );
        }
        panel
    }
}
