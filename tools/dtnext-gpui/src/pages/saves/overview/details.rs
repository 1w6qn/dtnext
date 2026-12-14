use super::*;

impl Desktop {
    pub(super) fn render_operator_info(
        &self,
        op: &Operator,
        source: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let lib = &self.saves.library;
        let p = self.appearance.palette();
        let meta = lib
            .catalog
            .operator_details
            .get(op.current_tmpl.as_deref().unwrap_or(&op.id))
            .or_else(|| lib.catalog.operator_details.get(&op.id));
        let name = label(&lib.catalog.operators, &op.id).to_owned();
        let time = op
            .gain_time
            .filter(|ts| *ts > 0)
            .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
            .map(|ts| {
                ts.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|| "—".into());
        card(cx, name, source)
            .child(
                button("operator-detail-back", "返回干员列表", false, true).on_click(cx.listener(
                    |ui, _, _, cx| {
                        ui.saves.library.operator_detail = None;
                        cx.notify();
                    },
                )),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(crate::game_ui::operator_thumb(
                        self.operator_art(&op.id, op.phase),
                        p,
                        72.,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                meta.and_then(|m| m.profession.as_deref())
                                    .map(profession_name)
                                    .unwrap_or("—")
                                    .to_owned(),
                            )
                            .child(
                                meta.and_then(|m| m.branch_name.as_deref())
                                    .unwrap_or("—")
                                    .to_owned(),
                            ),
                    ),
            )
            .child(
                div().flex().flex_wrap().gap_2().children([
                    badge(p, "稀有度", number(meta.and_then(|m| m.stars)), p.accent),
                    badge(p, "等级", number(op.level), p.text),
                    badge(p, "精英", number(op.phase), p.text),
                    badge(p, "潜能", number(op.potential.map(|n| n + 1)), p.text),
                    badge(p, "技能等级", number(op.skill_level), p.text),
                    badge(
                        p,
                        "信赖点数",
                        op.favor_point
                            .map(|n| format!("{n:.0}"))
                            .unwrap_or_else(|| "—".into()),
                        p.text,
                    ),
                    badge(p, "获得时间", time, p.text),
                ]),
            )
            .child(div().child(
                format!("模组：{}", op.current_equip.as_deref().filter(|id|!id.is_empty())
                .map(|id|label(&lib.catalog.module_names,id)).unwrap_or("未装备")),
            ))
            .children(
                op.skin
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .map(|id| div().text_sm().child(format!("当前时装：{id}"))),
            )
            .children(op.skills.iter().map(|skill| {
                div().child(format!(
                    "{} · {}",
                    label(&lib.catalog.skill_names, &skill.id),
                    if skill.unlock == Some(false) {
                        "未解锁".into()
                    } else {
                        format!("专精 {}", number(skill.specialize_level))
                    }
                ))
            }))
    }

    fn export_saved_replay(&mut self, stage: &str, record: &str, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let prepared = (|| -> anyhow::Result<_> {
            anyhow::ensure!(self.current_save_source(), "存档来源已变化，请刷新后重选录像");
            let dir = backend::report_dir(&self.repo, "save-replay")?;
            let output = dir.join("journal.json");
            let exe = backend::tool_binary(&self.repo, "server")?;
            let mut cmd = if let Some(service) = &self.service {
                anyhow::ensure!(!service.stopping, "请等待服务停止后刷新快照");
                let mut cmd = backend::desktop_script(&self.repo, "gpui/save-replay.ps1")?;
                cmd.arg("-ServiceId")
                    .arg(service.id().to_string())
                    .arg("-ManagePort")
                    .arg(service.manage_port.to_string())
                    .arg("-ServiceWork")
                    .arg(path_text(&service.work))
                    .arg("-ServerExe")
                    .arg(path_text(&exe))
                    .arg("-StageId")
                    .arg(stage)
                    .arg("-RecordId")
                    .arg(record)
                    .arg("-OutputPath")
                    .arg(path_text(&output));
                cmd
            } else {
                let path = self.profiles.active().snapshot_path(&self.repo);
                anyhow::ensure!(
                    backend::local(&path_text(&path))? == path,
                    "存档路径指向其他位置"
                );
                let mut cmd = backend::tool_command(&self.repo, "server", &["tmp", "gpui-build"])?;
                cmd.arg("--export-save-replay")
                    .arg(path_text(&path))
                    .args([
                        "--snapshot-uid",
                        "1",
                        "--replay-stage",
                        stage,
                        "--replay-record",
                        record,
                        "--replay-out",
                    ])
                    .arg(path_text(&output));
                cmd
            };
            cmd.current_dir(&self.repo);
            Ok(TaskCommand::json(
                cmd,
                dir,
                Report::OnSuccess(Self::receive_saved_replay),
            ))
        })();
        self.saves.library.replay_journal = None;
        self.start_task(prepared, cx);
    }

    fn receive_saved_replay(&mut self, receipt: &Value) -> anyhow::Result<Vec<String>> {
        anyhow::ensure!(self.current_save_source(), "存档来源已变化，请重新选择录像");
        let value = receipt["path"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("录像未返回文件路径"))?;
        let path = backend::local(value)?;
        let root = self.repo.join("run/native-gpui/reports").canonicalize()?;
        anyhow::ensure!(path.starts_with(&root) && path.is_file(), "录像文件无效");
        self.saves.library.replay_journal = Some(path_text(&path));
        Ok(vec!["录像就绪，可在回放检查中打开。".into()])
    }

    pub(super) fn render_saved_replays(
        &self,
        view: &Overview,
        source: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let lib = &self.saves.library;
        let query = lib.replay_query.read(cx).value().to_lowercase();
        let release = self.release().ok()
            .filter(|r| lib.catalog_path.as_ref() == Some(&r.package))
            .map(|r| r.id.as_str());
        let mut panel = card(cx, "保存的录像", source);
        let Some(rows) = &view.replays else {
            return panel
                .child("暂时无法读取录像列表。请刷新存档；如果本机服务正在运行，升级服务后再试。");
        };
        if rows.is_empty() {
            return panel.child("此档没有保存的录像。");
        }
        panel = panel
            .child("点选录像检查记录。不会切换资源；其他版本或来源未知时显示关卡 ID。")
            .child(
                div()
                    .w_full()
                    .max_w(px(420.))
                    .child(Input::new(&lib.replay_query).w_full()),
            );
        if lib.replay_journal.is_some() {
            panel = panel.child(
                button("save-replay-open", "打开回放检查", true, !self.tasks.busy()).on_click(
                    cx.listener(|ui, _, window, cx| {
                        if let Some(path) = ui.saves.library.replay_journal.clone() {
                            ui.field(Field::Replay)
                                .update(cx, |input, cx| input.set_value(path, window, cx));
                            ui.navigate(Page::Replay, cx);
                            ui.replay(cx);
                        }
                    }),
                ),
            );
        }
        let matches: Vec<_> = rows
            .iter()
            .filter(|row| {
                matches_query(
                    &query,
                    &row.stage_id,
                    row.title(&lib.catalog, release),
                )
            })
            .collect();
        let pages = matches.len().div_ceil(24).max(1);
        let page = lib.replay_page.min(pages - 1);
        panel
            .child(bounded_results(("save-replay-results", page), div().flex().flex_col().gap_1()
            .children(matches.is_empty().then(|| div().child("没有匹配的关卡。")))
            .children(
                matches
                    .iter().copied()
                    .skip(page * 24)
                    .take(24)
                    .enumerate()
                    .map(|(index, row)| {
                        let id = row.stage_id.clone();
                        let record = row.record_id.clone();
                        let kind = if row.current { "当前" } else { "历史" };
                        let time = row.started_at
                            .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
                            .map(|ts| ts.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string())
                            .unwrap_or_else(|| "时间未知".into());
                        let package = row.origin["contentHash"].as_str()
                            .and_then(|hash| hash.get(..8)).unwrap_or("资源未知");
                        let detail = match row.status.as_str() {
                            "unchecked" => format!("{time} · {package} · {}", record.get(..6).unwrap_or("?")),
                            "missing" => "正文缺失".into(),
                            "corrupt" => "录像损坏".into(),
                            "tooLarge" => "录像过大".into(),
                            _ => "请升级服务后刷新".into(),
                        };
                        Button::new(("save-replay-stage", index))
                            .label(format!("{} · {kind} · {detail}", row.title(&lib.catalog, release)))
                            .disabled(self.tasks.busy() || row.status != "unchecked" || record.is_empty())
                            .on_click(
                                cx.listener(move |ui, _, _, cx| ui.export_saved_replay(&id, &record, cx)),
                            )
                    }),
            )))

            .child(self.save_page_controls(
                Tab::Replays,
                page,
                pages,
                matches.len(),
                rows.len(),
                cx,
            ))
    }

    pub(super) fn render_shop_status(
        &self,
        overview: &Overview,
        source: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let lib = &self.saves.library;
        let p = self.appearance.palette();
        let Some(stores) = overview.shop_status.as_ref().and_then(Value::as_object) else {
            return card(
                cx,
                "商店状态",
                "未取得当前存档的商店状态。请刷新；旧版服务可能没有此数据。",
            );
        };
        let mut options: Vec<_> = stores
            .keys()
            .map(|key| (Some(key.clone()), shop_name(key).to_owned()))
            .collect();
        options.sort_by(|a, b| a.1.cmp(&b.1));
        options.insert(0, (None, "全部商店".into()));
        let mut panel = card(cx, "商店状态", source)
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("展示存档中已购与限购计数；不是实时货架，不会购买或刷新商店。"),
            )
            .child(picker(
                "save-shop-kind",
                format!(
                    "商店：{} ▾",
                    lib.shop_filter.as_deref().map(shop_name).unwrap_or("全部")
                ),
                options,
                lib.shop_filter.clone(),
                cx,
                |lib, key| {
                    lib.shop_filter = key;
                    lib.shop_page = 0;
                },
            ));
        let mut rows = Vec::new();
        for (key, node) in stores {
            if lib.shop_filter.as_deref().is_some_and(|name| name != key) {
                continue;
            }
            let groups = node
                .get("info")
                .and_then(Value::as_array)
                .map(|items| vec![("", items)])
                .unwrap_or_else(|| {
                    node.as_object()
                        .into_iter()
                        .flatten()
                        .filter_map(|(group, value)| {
                            Some((group.as_str(), value.get("info")?.as_array()?))
                        })
                        .collect()
                });
            for (group, items) in groups {
                let mut counts = std::collections::BTreeMap::<&str, i64>::new();
                for item in items {
                    if let (Some(id), Some(count)) = (item["id"].as_str(), item["count"].as_i64()) {
                        let value = counts.entry(id).or_default();
                        *value = (*value).max(count);
                    }
                }
                rows.extend(
                    counts
                        .into_iter()
                        .map(|(id, count)| (shop_name(key), group, id, count)),
                );
            }
            if key == "SOCIAL" {
                if let Some(spend) = node["costSocialPoint"].as_i64() {
                    panel = panel.child(badge(p, "信用商店已花费", spend.to_string(), p.text));
                }
                rows.extend(
                    node["charPurchase"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter_map(|(id, count)| {
                            Some((shop_name(key), "干员兑换", id.as_str(), count.as_i64()?))
                        }),
                );
            }
            if lib.shop_filter.is_some() {
                if let Some(group) = node["curGroupId"].as_str() {
                    panel = panel.child(div().text_sm().child(format!("当前商品组：{group}")));
                }
            }
        }
        let (page, pages) = page_bounds(lib.shop_page, rows.len());
        let count = rows.len();
        panel
            .child(bounded_results(("save-shop-results", page), div().flex().flex_col().gap_1()
            .children(rows.is_empty().then(|| div().child("没有已购或限购记录。")))
            .children(
                rows.into_iter()
                    .skip(page * DETAIL_PAGE_SIZE)
                    .take(DETAIL_PAGE_SIZE)
                    .map(|(shop, group, id, count)| {
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .bg(p.surface)
                            .rounded_md()
                            .p_2()
                            .child(format!(
                                "{shop}{}",
                                if group.is_empty() {
                                    String::new()
                                } else {
                                    format!(" · {group}")
                                }
                            ))
                            .child(
                                div().flex_1().child(
                                    lib.catalog
                                        .operators
                                        .get(id)
                                        .or_else(|| lib.catalog.items.get(id))
                                        .map_or(id, String::as_str)
                                        .to_owned(),
                                ),
                            )
                            .child(format!("已购 {count}"))
                    }),
            )))
            .child(self.save_page_controls(Tab::Shop, page, pages, count, count, cx))
    }
}
