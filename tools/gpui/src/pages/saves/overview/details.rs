use super::*;
use gpui_component::StyledExt as _;

fn replay_kind(row: &SavedReplay) -> &'static str {
    if row.current { "当前" } else { "历史" }
}

fn replay_status(row: &SavedReplay) -> String {
    let time = row.started_at.and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
        .map(|ts| ts.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "时间未知".into());
    let short = row.record_id.get(..8).unwrap_or("—");
    match row.status.as_str() {
        "unchecked" => format!("{time} · {short}"),
        "missing" => format!("{time} · 正文缺失"),
        "corrupt" => format!("{time} · 录像损坏"),
        "tooLarge" => format!("{time} · 录像过大"),
        _ => "请升级服务后刷新".into(),
    }
}


impl Desktop {
    pub(super) fn render_operator_info(
        &self,
        op: &Operator,
        source: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let lib = &self.saves.library;
        let p = self.appearance.palette();
        let (name, meta) = op.presentation(&lib.catalog);
        let portrait = self.save_operator_art(op, cx);
        let art_source = portrait.image.as_ref().map(|_| {
            if portrait.reference { "本机参考，未证实属于所选发行。" } else { "所选发行的头像已核验。" }
        });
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
        div().flex().flex_col().min_w_0().gap_4().p_5().bg(p.panel).rounded(px(24.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_4()
                    .items_center()
                    .child(crate::game_ui::operator_thumb(portrait.image, p, 96.).rounded(px(24.)))
                    .child(
                        div().flex().flex_col().min_w_0().gap_1()
                            .child(div().flex().flex_wrap().items_center().gap_2()
                                .child(div().text_2xl().font_weight(gpui::FontWeight::BOLD).child(name.to_owned()))
                                .child(div().rounded_full().bg(p.selected).text_color(p.accent).text_sm().px_3().py_1()
                                    .child(format!("{} · {}",
                                        meta.and_then(|m| m.profession.as_deref()).map(profession_name).unwrap_or("—"),
                                        meta.and_then(|m| m.branch_name.as_deref()).unwrap_or("—")))))
                            .child(div().text_sm().text_color(p.muted).child(format!("{} · {source}", op.active_id())))
                            .when_some(art_source, |col, message| {
                                col.child(div().text_xs().text_color(p.muted).child(message))
                            }),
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
            .when_some(op.instance_id, |d, id| d.child(div().flex().child(
                button("operator-costs","技能和模组 · 还差什么",false,true)
                    .on_click(cx.listener(move |ui,_,_,cx| ui.inspect_operator_costs(id,cx)))
            )))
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
            .when(!op.skills.is_empty(), |panel| panel.child(
                div().flex().flex_col().gap_1().rounded(px(18.)).overflow_hidden()
                    .children(op.skills.iter().map(|skill| {
                        div().flex().flex_wrap().items_center().justify_between().gap_2()
                            .rounded(px(6.)).bg(p.surface).px_4().py_3()
                            .child(label(&lib.catalog.skill_names, &skill.id).to_owned())
                            .child(div().text_sm().text_color(p.muted).child(if skill.unlock == Some(false) {
                                "未解锁".into()
                            } else {
                                format!("专精 {}", number(skill.specialize_level))
                            }))
                    }))
            ))
    }

    fn replay_scope(&self) -> anyhow::Result<replay_browser::Scope> {
        anyhow::ensure!(self.current_save_source(), "存档来源已变化，请刷新后重选录像");
        let slot = self.profiles.active();
        Ok(replay_browser::Scope {
            slot: slot.id.clone(),
            path: if let Some(service) = &self.service { service.work.clone() }
                else { slot.snapshot_path(&self.repo) },
            service: self.service.as_ref().map(crate::service::LocalService::id),
        })
    }

    fn selected_replay(&self) -> Option<&SavedReplay> {
        let selected = self.saves.library.replay_browser.selected.as_ref()?;
        self.saves.library.overview.as_ref()?.replays.as_ref()?.iter()
            .find(|row| row.stage_id == selected.stage && row.record_id == selected.record && row.origin == selected.origin)
    }

    fn replay_request(&self, stem: &str, action: replay_browser::Action) -> anyhow::Result<replay_browser::Request> {
        let scope = self.replay_scope()?;
        let key = self.saves.library.replay_browser.selected.clone().ok_or_else(|| anyhow::anyhow!("请先选择录像"))?;
        anyhow::ensure!(self.selected_replay().is_some(), "录像未出现在当前快照，请刷新重选");
        let directory = backend::report_dir(&self.repo, stem)?;
        Ok(replay_browser::Request { key, scope, directory, action })
    }

    fn export_saved_replay(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() { return; }
        let prepared = (|| -> anyhow::Result<_> {
            anyhow::ensure!(self.selected_replay().is_some_and(|r| r.status == "unchecked"), "此录像不可提取");
            let req = self.replay_request("save-replay", replay_browser::Action::Export)?;
            let output = req.directory.join("journal.json");
            let mut cmd = if let Some(service) = &self.service {
                let mut cmd = backend::desktop_job(&self.repo, "save-replay")?;
                cmd.arg("-ServiceId").arg(service.id().to_string())
                    .arg("-ManagePort").arg(service.manage_port.to_string())
                    .arg("-ServiceWork").arg(path_text(&req.scope.path))
                    .arg("-StageId").arg(&req.key.stage)
                    .arg("-RecordId").arg(&req.key.record)
                    .arg("-OutputPath").arg(path_text(&output));
                cmd
            } else {
                anyhow::ensure!(backend::local(&path_text(&req.scope.path))? == req.scope.path, "存档路径指向其他位置");
                let mut cmd = backend::tool_command(&self.repo, "server", &["tmp", "gpui-build"])?;
                cmd.arg("--export-save-replay").arg(path_text(&req.scope.path))
                    .arg("--snapshot-uid").arg(&req.key.uid)
                    .arg("--replay-stage").arg(&req.key.stage)
                    .arg("--replay-record").arg(&req.key.record)
                    .arg("--replay-out").arg(path_text(&output));
                cmd
            };
            cmd.current_dir(&self.repo);
            let task = TaskCommand::json(cmd, req.directory.clone(), Report::OnSuccess(Self::receive_saved_replay));
            self.saves.library.replay_browser.pending = Some(req);
            Ok(task)
        })();
        self.start_task(prepared, cx);
    }

    fn receive_saved_replay(&mut self, receipt: &Value) -> anyhow::Result<Vec<String>> {
        let scope = self.replay_scope()?;
        let directory = self.tasks.directory.as_deref().ok_or_else(|| anyhow::anyhow!("提取任务没有报告目录"))?;
        let browser = &mut self.saves.library.replay_browser;
        let ready = browser.pending(&scope, directory)?.accept_export(receipt)?;
        self.workspace.ledger.confirm(Page::SaveLibrary, "提取录像事件", Some(ready.path()));
        browser.ready = Some(ready);
        browser.pending = None;
        Ok(vec!["已提取 Journal，可打开检查；不需要启动游戏。".into()])
    }

    fn verify_replay_resources(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() { return; }
        let prepared = (|| -> anyhow::Result<_> {
            let root = self.resources.scanned_root.clone().ok_or_else(|| anyhow::anyhow!("请先在本机资源扫描资源库"))?;
            let req = self.replay_request("replay-resource", replay_browser::Action::Verify(root.clone()))?;
            let identity = replay_browser::ExactRelease::of(&req.key.origin).ok_or_else(|| anyhow::anyhow!("没有可核对的完整开战发布身份"))?;
            let mut cmd = backend::tool_command(&self.repo, "data-package", &["tmp","gpui-build"])?;
            cmd.args(["verify", "--resource-root"]).arg(path_text(&root))
                .args(["--release",identity.id,"--expect-content-hash",identity.hash,"--json"]);
            let task = TaskCommand::json(cmd, req.directory.clone(), Report::OnResult(Self::receive_replay_resources));
            self.saves.library.replay_browser.pending = Some(req);
            Ok(task)
        })();
        self.start_task(prepared, cx);
    }

    fn receive_replay_resources(&mut self, receipt: &Value, success: bool) -> anyhow::Result<Vec<String>> {
        let scope = self.replay_scope()?;
        let root = self.resources.scanned_root.as_ref().ok_or_else(|| anyhow::anyhow!("资源目录已变化，请重新核对"))?;
        let directory = self.tasks.directory.as_deref().ok_or_else(|| anyhow::anyhow!("校验任务没有报告目录"))?;
        let browser = &mut self.saves.library.replay_browser;
        let verified = browser.finish_resources(&scope, directory, root, receipt, success)?;
        if verified {
            Ok(vec!["已核对原始发布及内容包；没有切换当前资源。".into()])
        } else {
            Ok(receipt["issues"].as_array().into_iter().flatten().take(8)
                .filter_map(|i| i["detail"].as_str().map(str::to_owned)).collect())
        }
    }

    fn open_saved_replay_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tasks.busy() { return; }
        let result = (|| -> anyhow::Result<_> {
            let scope = self.replay_scope()?;
            let ready = self.saves.library.replay_browser.ready(&scope)?;
            Ok((ready.path(), ready.read()?))
        })();
        match result {
            Ok((path, doc)) => {
                self.field(Field::Replay).update(cx, |input, cx| input.set_value(path_text(&path), window, cx));
                self.navigate(Page::Replay, cx);
                self.show_replay(Ok((path, doc)), cx);
            }
            Err(error) => {
                self.tasks.reject(Page::SaveLibrary, format!("{error:#}"));
                cx.notify();
            }
        }
    }

    fn replay_resource_hint(&self, row: &SavedReplay, cx: &mut Context<Self>) -> Div {
        let root = self.resources.scanned_root.as_ref();
        let browser = &self.saves.library.replay_browser;
        let origin = &row.origin;
        let identified = replay_browser::ExactRelease::of(origin);
        use replay_browser::Guidance;
        let state = match browser.guidance(origin, root.map(PathBuf::as_path)) {
            Guidance::Unscanned => "未扫描资源库。先在「本机资源」选择并扫描目录。",
            Guidance::Missing => "缺少原始发布。请导入对应的完整发布，不能用同版本号的另一份替代。",
            Guidance::Verified => "原始资源上次核对通过。只检查，不切换资源。",
            Guidance::Failed => "原始发布核对失败。请恢复录制时的完整发布，再重新核对。",
            Guidance::Unchecked => "找到原始发布；核对通过后才确认内容匹配。",
            Guidance::Custom => "此录像使用额外自定义内容，原始发布不能代替它。仍可查看 Journal。",
            Guidance::PackageOnly => "只记录了内容包，未记录完整发布。不会按版本号猜测。",
            Guidance::Unknown => "旧录像未记录资源来源。仍可查看 Journal。",
        };
        let busy = self.tasks.busy();
        let go = button("saved-replay-resource-library", "本机资源", false, !busy).on_click(cx.listener(
            |ui, _, _, cx| {
                ui.resource_tab = crate::pages::releases::ResourceTab::Library;
                ui.navigate(Page::Releases, cx);
            },
        ));
        let mut result = div().flex().flex_col().gap_1().child(div().child(state));
        if let Some(identity) = identified {
            let versions = &origin["release"];
            let client = versions["clientVersion"].as_str().unwrap_or("未知");
            let resources = versions["resVersion"].as_str().unwrap_or("未知");
            let id = identity.id.to_owned();
            let summary = format!("客户端 {client} · 资源 {resources} · 发布 {}", &id[..8]);
            result = result
                .child(div().text_sm().child(summary))
                .child(div().flex().flex_wrap().gap_2()
                    .child(button("saved-replay-verify", "核对原始资源", false, root.is_some() && !busy)
                        .on_click(cx.listener(|ui, _, _, cx| ui.verify_replay_resources(cx))))
                    .child(button("saved-replay-copy-release", "复制发布 ID", false, true)
                        .on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(id.clone())))))
                    .child(go));
        } else {
            result = result.child(go);
        }
        result
    }
    pub(super) fn render_saved_replays(
        &self,
        view: &Overview,
        source: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let lib = &self.saves.library;
        let query = lib.replay_query.read(cx).value().to_lowercase();
        let busy = self.tasks.busy();
        let source_current = self.current_save_source();
        let browser = &lib.replay_browser;
        let p = self.appearance.palette();
        let mut panel = card(cx, "保存的录像", source);
        let Some(rows) = &view.replays else {
            return panel.child("暂时无法读取录像列表。请刷新存档；运行中旧服务请更新后重试。");
        };
        if rows.is_empty() {
            return panel.child("此档没有保存的录像。");
        }
        let exact_catalog = self.release().ok()
            .filter(|_| self.display_catalog_ready())
            .filter(|r| self.selected_replay().is_some_and(|row| row.origin["release"]["releaseId"] == r.id))
            .filter(|_| browser.check.as_ref().is_some_and(|(root, verified)| *verified && self.resources.scanned_root.as_ref() == Some(root)))
            .map(|r| r.id.as_str());
        if let Some(row) = self.selected_replay().filter(|_| source_current) {
            let title = row.title(&lib.catalog, exact_catalog);
            panel = panel
                .child(div().font_bold().child(format!("已选 {title} · {}", replay_kind(row))))
                .child(self.replay_resource_hint(row, cx))
                .child(div().flex().flex_wrap().gap_2()
                    .child(button("saved-replay-export", "提取 Journal", true, !busy && row.status == "unchecked")
                        .on_click(cx.listener(|ui, _, _, cx| ui.export_saved_replay(cx))))
                    .when(!self.management_only, |row| row.child(button("saved-replay-open", "打开回放检查", false,
                        !busy && self.replay_scope().ok().is_some_and(|scope| browser.ready(&scope).is_ok()))
                        .on_click(cx.listener(|ui, _, window, cx| ui.open_saved_replay_report(window, cx))))));
        } else {
            panel = panel.child("选择一条录像查看来源并提取。不会启动游戏。");
        }
        panel = panel.child(div().w_full().max_w(px(420.)).child(Input::new(&lib.replay_query).w_full()));
        let matches: Vec<_> = rows.iter().filter(|row| {
            let title = row.title(&lib.catalog, exact_catalog);
            let release = &row.origin["release"];
            let candidates = [
                row.stage_id.as_str(), title, row.record_id.as_str(),
                release["releaseId"].as_str().unwrap_or(""),
                release["clientVersion"].as_str().unwrap_or(""),
                release["resVersion"].as_str().unwrap_or(""),
            ];
            query.split_whitespace().all(|word| candidates.iter().any(|v| v.to_lowercase().contains(word)))
        }).collect();
        let pages = matches.len().div_ceil(24).max(1);
        let page = lib.replay_page.min(pages - 1);
        panel.child(bounded_results(("save-replay-results", page), div().flex().flex_col().gap_1()
            .children(matches.is_empty().then(|| div().child("没有匹配的录像。")))
            .children(matches.iter().copied().skip(page * 24).take(24).enumerate().map(|(i,row)| {
                let key = replay_browser::RecordKey {
                    stage:row.stage_id.clone(), record:row.record_id.clone(),
                    uid:view.uid.clone().unwrap_or_default(), origin:row.origin.clone(),
                };
                let selected = browser.selected.as_ref() == Some(&key);
                let title = format!("{} · {}",row.title(&lib.catalog, exact_catalog),replay_kind(row));
                div().min_w_0().child(Button::new(("save-replay-stage", i))
                        .ghost().w_full().justify_start().h_auto().rounded(px(14.)).py_2().px_3()
                        .bg(if selected { p.selected } else { p.surface })
                        .child(glyph("game-ui/replay.svg", p.accent, 24.))
                        .child(div().flex().flex_col().items_start().gap_1()
                            .child(div().text_color(p.text).font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                            .child(div().text_sm().text_color(p.muted).child(replay_status(row))))
                        .disabled(!source_current || key.uid.is_empty() || !backend::hex64(&key.record))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if ui.current_save_source() {
                                ui.saves.library.replay_browser.select(key.clone());
                                cx.notify();
                            }
                        })))
            }))))
            .child(self.save_page_controls(Tab::Replays, page, pages, matches.len(), rows.len(), cx))
    }


    pub(super) fn render_shop_status(
        &self,
        overview: &Overview,
        source: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let lib = &self.saves.library;
        let p = self.appearance.palette();
        let exchange = button("save-exchange", "活动商店 · 可换多少", false, true)
            .on_click(cx.listener(|ui,_,_,cx| ui.inspect_exchange(cx)));
        let Some(stores) = overview.shop_status.as_ref().and_then(Value::as_object) else {
            return card(
                cx,
                "商店状态",
                "未取得当前存档的商店状态。请刷新；旧版服务可能没有此数据。",
            ).child(exchange);
        };
        let mut options: Vec<_> = stores
            .keys()
            .map(|key| (Some(key.clone()), shop_name(key).to_owned()))
            .collect();
        options.sort_by(|a, b| a.1.cmp(&b.1));
        options.insert(0, (None, "全部商店".into()));
        let mut panel = card(cx, "商店状态", source).child(exchange)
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
                None, cx,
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
                            .rounded(px(14.))
                            .p_3()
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
