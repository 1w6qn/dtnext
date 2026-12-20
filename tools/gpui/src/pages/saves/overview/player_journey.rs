//! Game-side actions remain in game. The desktop reads narrow projections, not raw receipts.
use super::*;
mod ledger;
mod preflight;
mod materials;
mod exchange;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Section {
    #[default]
    Progress,
    Gate,
    Materials,
    Exchange,
    Inbox,
    Ledger,
}

#[derive(Default)]
pub(super) struct JourneyView {
    pub(super) page: usize,
    section: Section,
    selected: Option<usize>,
    quantity: i64,
    stage: Option<String>,
    target: Option<u64>,
    goal: Option<materials::GoalKey>,
    filter: Option<&'static str>,
    epoch: u64,
    loading: bool,
    request: Option<(String,u64)>,
    response: Option<Value>,
    issue: Option<&'static str>,
}

impl JourneyView {
    fn reset(&mut self, section: Section) {
        *self = Self { section, epoch: self.epoch.wrapping_add(1), ..Default::default() };
    }
}

fn instant(timestamp: &Value) -> String {
    timestamp.as_i64().filter(|v| *v > 0)
        .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
        .map(|t| t.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
            .format("%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| "未记录".into())
}

fn count(n: &Value) -> String {
    n.as_i64().map(|v| v.to_string()).unwrap_or_else(|| "—".into())
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn caption(catalog: &DisplayCatalog, id: &str) -> String {
    catalog.items.get(id).or_else(|| catalog.operators.get(id))
        .cloned().unwrap_or_else(|| id.to_owned())
}

fn amounts(catalog: &DisplayCatalog, rows: &Value) -> String {
    list(rows).iter().filter_map(|v| Some(format!("{} × {}",caption(catalog,v[0].as_str()?),v[1].as_i64()?)))
        .collect::<Vec<_>>().join("、")
}

impl Desktop {
    pub(super) fn inspect_exchange(&mut self, cx: &mut Context<Self>) {
        self.saves.library.tab = Tab::Journey;
        self.saves.library.journey.reset(Section::Exchange);
        self.request_player_view("journeyShop".into(),cx);
        cx.notify();
    }

    pub(super) fn inspect_operator_costs(&mut self, instance: u64, cx: &mut Context<Self>) {
        self.saves.library.tab = Tab::Journey;
        let v = &mut self.saves.library.journey;
        v.reset(Section::Materials);
        v.target = Some(instance);
        self.request_player_view(format!("journeyTarget{instance}"), cx);
        cx.notify();
    }

    pub(crate) fn open_player_borrow(&mut self, cx: &mut Context<Self>) {
        if self.block_squad_exit("核对助战",cx) { return; }
        self.saves.library.tab = Tab::Journey;
        self.saves.library.journey.reset(Section::Progress);
        self.open_save_overview(cx);
        if !self.tasks.busy() { self.read_save_overview(true,cx); }
        cx.notify();
    }

    fn player_view_available(&self) -> bool {
        self.current_save_source() && self.service.is_some()
            && self.connections.target == crate::pages::remote_launch::LaunchTarget::Local
            && self.saves.library.overview.as_ref().is_some_and(|o| {
                o.found && o.uid.as_deref() == Some("1") && o.source == "live"
            })
    }

    /// One explicit read, bound to the same slot, service PID, content and projection revision.
    /// Do not pass mailbox text through the task reporting / command history system.
    fn request_player_view(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.player_view_available() { return; }
        let Some(service) = &self.service else { return };
        let origin = self.save_overview_source();
        let revision = self.saves.library.overview_revision;
        let view = &mut self.saves.library.journey;
        if view.section == Section::Materials {
            view.goal = view.material_goal();
        }
        view.loading = true;
        view.request = Some((key.clone(),revision));
        view.response = None;
        view.issue = None;
        view.selected = None;
        view.quantity = 1;
        view.epoch = view.epoch.wrapping_add(1);
        let epoch = view.epoch;
        let pid = service.id();
        let port = service.manage_port;
        let work = service.work.clone();
        let repo = self.repo.clone();
        let task = cx.background_executor().spawn(async move {
            let mut cmd = backend::desktop_job(&repo, "save-overview").ok()?;
            cmd.arg("-ServiceId").arg(pid.to_string()).arg("-ManagePort").arg(port.to_string())
                .arg("-ServiceWork").arg(path_text(&work)).arg("-Journey").arg(key);
            let output = cmd.output().ok()?;
            if !output.status.success() || output.stdout.len() > 512 * 1024 { return None; }
            let value = dtnext_json::from_slice::<Value>(&output.stdout).ok()?;
            (value.is_object() && value["serverTime"].as_i64().is_some()).then_some(value)
        });
        cx.spawn(async move |weak, cx| {
            let data = task.await;
            let _ = weak.update(cx, |ui, cx| {
                let view = &ui.saves.library.journey;
                if ui.save_overview_source() != origin || view.epoch != epoch
                    || !view.request.as_ref().is_some_and(|(_,n)| *n == revision) { return; }
                let valid = ui.player_view_available() && ui.saves.library.overview_revision == revision;
                let v = &mut ui.saves.library.journey;
                v.loading = false;
                v.response = data.filter(|_| valid);
                if v.response.is_none() {
                    v.issue = Some("详情未返回。请确认仍是当前本机服务，刷新存档再试。");
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn render_player_journey(
        &self, overview: &Overview, source: &str, cx: &mut Context<Self>,
    ) -> Div {
        let lib = &self.saves.library;
        let v = &lib.journey;
        let p = self.appearance.palette();
        let data = overview.journey.as_ref().unwrap_or(&Value::Null);
        let mut main = card(cx, "出战与收支", format!("{}档 · {source}", self.profiles.active().template.label()));
        main = main.child(div().flex().flex_wrap().gap_2().children([
            ("journey-progress", "进度与跨日", Section::Progress),
            ("journey-gate", "开战检查", Section::Gate),
            ("journey-cost", "还差什么", Section::Materials),
            ("journey-exchange", "活动兑换", Section::Exchange),
            ("journey-mail", "我的邮件", Section::Inbox),
            ("journey-ledger", "核对回执", Section::Ledger),
        ].into_iter().map(|(id, title, section)| {
            button(id, title, section == v.section, true).on_click(cx.listener(move |ui, _, window, cx| {
                if ui.saves.library.journey.section != section {
                    ui.saves.library.journey_query.update(cx, |field,cx| field.set_value("",window,cx));
                }
                ui.saves.library.journey.reset(section);
                if section == Section::Inbox { ui.request_player_view("journeyInbox0".into(), cx); }
                if section == Section::Exchange { ui.request_player_view("journeyShop".into(), cx); }
                cx.notify();
            }))
        })));
        // Refreshing the same save must neither strand an old spinner nor show stale mail or prices.
        if let Some((key,revision)) = &v.request {
            if *revision != lib.overview_revision {
                let key = key.clone();
                return main.child(div().flex().flex_wrap().items_center().gap_2()
                    .child("存档已刷新，旧详情已收起。")
                    .child(button("journey-renew","重新核对",false,self.player_view_available())
                        .on_click(cx.listener(move |ui,_,_,cx| ui.request_player_view(key.clone(),cx)))));
            }
        }
        if v.loading {
            return main.child(div().text_sm().child("正在读取当前存档…"));
        }
        if let Some(issue) = v.issue {
            main = main.child(div().text_sm().text_color(p.warning).child(issue));
        }
        main.child(match v.section {
            Section::Progress => self.player_progress(overview, data, cx),
            Section::Gate => self.player_preflight(overview, cx),
            Section::Materials => self.player_materials(overview,cx),
            Section::Exchange => self.player_exchange(cx),
            Section::Inbox => self.player_inbox(cx),
            Section::Ledger => self.player_ledger(data, cx),
        })
    }

    fn player_progress(&self, overview: &Overview, data: &Value, cx: &mut Context<Self>) -> Div {
        let lib = &self.saves.library;
        let p = self.appearance.palette();
        let calendar = &data["calendar"];
        let mut view = div().flex().flex_col().gap_2().text_sm();
        if self.profiles.active().template.maxed() {
            view = view.child(div().text_color(p.warning).child("满配测试档不能证明普通档已正常解锁、首通或跨日。"));
        }
        let ap = data["ap"].as_i64().or(overview.ap).map(|v| v.to_string()).unwrap_or_else(|| "—".into());
        let stage = overview.stage.as_deref().map(|id| label(&lib.catalog.stage_names,id)).unwrap_or("—");
        view = view.child(format!("理智 {ap} · 主线 {stage} · 有通关记录 {} 关", count(&data["cleared"])))
            .child(format!("注册 {} · 最近刷新 {} · 时区 UTC+8", instant(&data["registered"]), instant(&data["lastRefresh"])));
        if data["serverTime"].is_i64() {
            let current = |key: &str| match calendar[key].as_bool() {
                Some(true) => "已刷新", Some(false) => "待登录核对", None => "暂无记录",
            };
            let check_in = if calendar["checkInCurrent"] == true && calendar["canCheckIn"] == true {
                "可签到"
            } else { current("checkInCurrent") };
            view = view.child(format!("服务时间 {} · 签到 {check_in} · 信用商店 {}", instant(&data["serverTime"]), current("creditCurrent")))
                .child(format!("下一游戏日 {} · 下周任务 {} · 活动商店按各自期限", instant(&calendar["nextDay"]), instant(&calendar["nextWeek"])));
        } else {
            view = view.child(div().text_color(p.muted).child("未取得服务时钟。离线快照不推算今天是否可以签到。"));
        }
        let pending = &data["battle"];
        if let Some(id) = pending["stage"].as_str() {
            let name = label(&lib.catalog.stage_names,id);
            let message = if pending["settled"] == true {
                if pending["receipt"] == true { "已结算，同场同一请求可复取原回执。" }
                else { "已结算，请到回执核对。" }
            } else if pending["samePackage"] == false {
                "当前资源与开战时不同。请切回原发布与自定义内容，再刷新核对，不要重复开战。"
            } else if pending["sameSession"] == true && pending["settled"] == false {
                "同次登录仍有开战凭证。先回原客户端尝试继续；凭证不包含战斗画面和帧状态。"
            } else if pending["sameSession"] == false {
                "已换登录会话。不能凭服务记录恢复原帧；请先在游戏内核对上局处理结果。"
            } else { "未核实是否仍可续战。先回原客户端查看。" };
            view = view.child(format!("最近一场 · {name} · {message}"));
            if pending["settled"] == false && pending["samePackage"] != false {
                let version_note = if pending["samePackage"] == true {
                    "开战内容与当前服务一致。"
                } else {
                    "开战时的版本信息不完整，不能核实内容是否一致。"
                };
                view = view.child(div().text_xs().text_color(p.muted).child(version_note));
            }
            if let Some(id) = pending["assist"].as_str().filter(|id| !id.is_empty()) {
                let build = &pending["borrowed"];
                let who = caption(&lib.catalog,id);
                let relation = match pending["providerFriend"].as_bool() {
                    Some(true) => "好友", Some(false) => "非好友", None => "关系未记录",
                };
                view = view.child(format!("开战记录 · {relation}助战 {who}"));
                if build.is_object() {
                    let skill = build["skillIndex"].as_i64().filter(|v| *v >= 0)
                        .map(|v| format!("技能 {} · 等级 {} · 专精 {}",v + 1,count(&build["skillLevel"]),count(&build["mastery"])))
                        .unwrap_or_else(|| "未选择技能".into());
                    let module = build["module"].as_str()
                        .map(|id| format!("{} Lv.{}",label(&lib.catalog.module_names,id),count(&build["moduleLevel"])))
                        .unwrap_or_else(|| "无模组".into());
                    view = view.child(format!("提供方核对：精英 {} Lv.{} · {skill} · {module}",count(&build["phase"]),count(&build["level"])))
                        .child(div().text_xs().text_color(p.muted).child("显示开战时核对的助战配置。客户端若有等级压制，实际进图以游戏为准。"));
                } else {
                    view = view.child("此记录没有可核验的练度，未按现在的名片补填。");
                }
            }
            if pending["settled"] == false {
                let cost = pending["failureCost"].as_i64().map_or_else(
                    || "此模式按专属规则结算，请以游戏确认为准。".into(),
                    |v| format!("按本局正常失败结算，预扣 {}，净耗 {v} 理智。直接断开并不等于放弃结算。", count(&pending["charged"])),
                );
                view = view.child(div().text_color(p.warning).child(cost));
            }
        }
        let mut rows = div().flex().flex_col().gap_1();
        let mut seen = false;
        for item in list(&data["missions"]) {
            let Some(kind) = item[0].as_str() else { continue };
            let title = match kind { "DAILY" => "日常", "WEEKLY" => "周常", "MAIN" => "主线", t => t };
            rows = rows.child(format!("{title} · 进行中 {} · 已领 {}",count(&item[1]), count(&item[2])));
            seen = true;
        }
        if let Some(progress) = overview.progress.as_ref() {
            for row in list(&progress["stages"]) {
                let Some(id) = row["stageId"].as_str() else {continue};
                if !row["starts"].is_number() && !row["clears"].is_number() { continue; }
                rows = rows.child(format!("{} · 开战 {} · 通关 {}",label(&lib.catalog.stage_names,id),count(&row["starts"]),count(&row["clears"])));
                seen = true;
            }
        }
        if seen { view = view.child(bounded_results(("journey-missions",0), rows)); }
        view.child(div().flex().flex_wrap().gap_2()
            .child(button("journey-refresh","刷新存档",false,!self.tasks.busy())
                .on_click(cx.listener(|ui,_,_,cx| ui.read_save_overview(true,cx))))
            .when(!self.management_only, |row| row.child(button("journey-game","前往启动页",false,true)
                .on_click(cx.listener(|ui,_,_,cx| ui.navigate(Page::Launch,cx))))))
    }
}
