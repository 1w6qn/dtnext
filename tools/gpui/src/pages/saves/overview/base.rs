//! Base room cards and explicit submission against this window's private service.
use super::*;
use gpui::SharedString;
use serde_json::json;

#[derive(Default)]
pub(super) struct BaseView {
    floor: Option<String>,
    room: Option<String>,
    confirm: Option<Plan>,
    notice: Option<(bool, String)>,
}

#[derive(Clone)]
struct Plan {
    request: Value,
    title: String,
    detail: &'static str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Model {
    initialized: bool,
    #[serde(default)]
    has_layout: bool,
    #[serde(default)]
    rooms: Vec<Room>,
    drones: Option<i64>,
    drone_max: Option<i64>,
    power: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Room {
    id: String,
    floor: Option<String>,
    room_id: String,
    level: i64,
    state: i64,
    #[serde(default)]
    staff: Vec<u64>,
    #[serde(default)]
    choices: Vec<String>,
    max_level: Option<i64>,
    #[serde(default)]
    degradable: bool,
    #[serde(default)]
    demolishable: bool,
    completion: Option<i64>,
    electricity: Option<i64>,
}

fn title(id: &str) -> &str {
    match id {
        "CONTROL" => "控制中枢", "POWER" => "发电站", "MANUFACTURE" => "制造站",
        "TRADING" => "贸易站", "DORMITORY" => "宿舍", "MEETING" => "会客室",
        "HIRE" => "办公室", "WORKSHOP" => "加工站", "TRAINING" => "训练室",
        "PRIVATE" => "私室", "RECYCLE" => "回收站", "SHOP" => "商店",
        "CORRIDOR" => "走廊", "ELEVATOR" => "电梯", "NONE" => "空舱",
        other => other,
    }
}

fn floor_name(key: &str) -> String {
    if let Some(n) = key.strip_prefix("storey_").and_then(|n| n.parse::<i64>().ok()) {
        return if n > 0 { format!("楼层 {n}") } else { "中枢层".into() };
    }
    if let Some(n) = key.strip_prefix('B').and_then(|n| n.parse::<u32>().ok()) {
        return format!("地下 {n} 层");
    }
    if key == "flat" { "已知房间".into() } else { key.to_owned() }
}

impl Room {
    fn title(&self) -> &str {
        if self.state == -1 { "未清理" } else { title(&self.room_id) }
    }

    fn subtitle(&self) -> String {
        match self.state {
            -1 => "等待清理".into(),
            0 => "可建造".into(),
            1 => format!("施工中 · 目标 Lv.{}", self.level),
            2 => format!("Lv.{} · {} 人进驻", self.level, self.staff.len()),
            _ => "未知状态".into(),
        }
    }

    fn plan(&self, kind: &str, offer: Option<&str>, name: String, detail: &'static str) -> Plan {
        let action = match offer {
            Some(room) => json!({"kind":kind,"room":room}),
            None => json!({"kind":kind}),
        };
        Plan {
            request: json!({"slot":self.id,"expectedState":self.state,"expectedLevel":self.level,
                "expectedRoom":self.room_id,"action":action}),
            title: name,
            detail,
        }
    }
}

impl Desktop {
    pub(super) fn render_base(&self, overview: &Overview, source: &str, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let view = &self.saves.library.base;
        let Some(model) = overview.building.as_ref().and_then(|raw| serde_json::from_value::<Model>(raw.clone()).ok())
        else {
            return card(cx, "基建", "暂未取得基建数据。进入基建后再刷新，可在游戏运行时只读排班。")
                .child(button("base-plan-readonly", "查看排班", false, !self.tasks.busy())
                    .on_click(cx.listener(|ui, _, _, cx| ui.plan_active_base(cx))))
                .when_some(view.notice.as_ref(), |e, (_, notice)| e.child(notice.clone()));
        };
        if !model.initialized {
            return card(cx, "基建尚未开放", "此存档还没有基建记录。");
        }
        let guard = self.live_write_guard();
        let write = model.has_layout && guard.is_ok();
        let enabled = write && !self.tasks.busy();
        let mut floors = Vec::new();
        for room in &model.rooms {
            let key = room.floor.as_deref().unwrap_or("flat");
            if !floors.contains(&key) { floors.push(key); }
        }
        let active = view.floor.as_deref().filter(|key| floors.contains(key)).or_else(|| floors.first().copied());
        let drones = model.drones.map(|n| match model.drone_max {
            Some(max) => format!("{n}/{max}"), None => n.to_string(),
        });
        let stats = model.power.map(|n| format!("{n:+}"));
        let mut output = card(cx, "基建", source.to_owned())
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(button("base-plan-active", "给此存档排班", true, !self.tasks.busy() && self.current_save_source())
                    .on_click(cx.listener(|ui, _, _, cx| ui.plan_active_base(cx))))
                .when_some(drones, |e, s| e.child(badge(p, "无人机", s, p.accent)))
                .when_some(stats, |e, s| e.child(badge(p, "电力余额", s, p.accent))));
        if !write {
            output = output.child(div().text_sm().text_color(p.muted)
                .child(guard.err().unwrap_or("缺少房间布局，暂时只能查看。")));
        }
        if let Some((ok, notice)) = &view.notice {
            output = output.child(div().text_sm().text_color(if *ok {p.accent} else {p.danger}).child(notice.clone()));
        }
        if floors.is_empty() {
            return output.child("没有可显示的房间。");
        }
        if floors.len() > 1 {
            output = output.child(div().flex().flex_wrap().gap_2().children(
                floors.into_iter().enumerate().map(|(index, key)| {
                    let chosen = key.to_owned();
                    let b = Button::new(("base-floor",index)).label(floor_name(key));
                    crate::window::choice(b, active == Some(key), cx)
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            let v = &mut ui.saves.library.base;
                            v.floor = Some(chosen.clone());
                            v.room = None;
                            v.confirm = None;
                            cx.notify();
                        }))
                })
            ));
        }
        let rows = model.rooms.iter().filter(|r| Some(r.floor.as_deref().unwrap_or("flat")) == active);
        output = output.child(div().flex().flex_wrap().gap_2().children(rows.enumerate().map(|(i, r)| {
            let id = r.id.clone();
            let picked = view.room.as_ref() == Some(&id);
            let b = Button::new(("base-room",i)).ghost().h(px(72.)).w(px(148.)).justify_start()
                .rounded(px(16.)).bg(if picked { p.selected } else { p.surface })
                .child(div().flex().gap_2().items_center()
                    .child(glyph("game-ui/base.svg", p.accent, 24.))
                    .child(div().flex().flex_col().items_start().gap_1()
                        .child(r.title().to_owned())
                        .child(div().text_xs().text_color(p.muted).child(r.subtitle()))));
            b.on_click(cx.listener(move |ui,_,_,cx| {
                let v = &mut ui.saves.library.base;
                v.room = Some(id.clone());
                v.confirm = None;
                cx.notify();
            }))
        })));
        if let Some(room) = model.rooms.iter().find(|room| view.room.as_ref() == Some(&room.id)) {
            output = output.child(self.render_base_room(room, overview, enabled, write, cx));
        }
        output
    }

    fn render_base_room(&self, room: &Room, overview: &Overview, enabled: bool, write: bool, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let view = &self.saves.library.base;
        let station = room.staff.iter().map(|id| {
            let name = overview.operators.iter().find(|op| op.instance_id == Some(*id))
                .map(|op| label(&self.saves.library.catalog.operators, &op.id).to_owned());
            name.unwrap_or_else(|| format!("#{id}"))
        }).collect::<Vec<_>>();
        let mut panel = div().flex().flex_col().gap_2().rounded(px(20.)).bg(p.surface).p_4()
            .child(div().child(format!("{} · {}", room.title(), room.id)))
            .child(div().text_sm().text_color(p.muted)
                .child(if station.is_empty() { "未进驻干员".into() } else { station.join("、") }));
        if let Some(power) = room.electricity {
            panel = panel.child(div().text_sm().child(format!("电力 {power:+}")));
        }
        if room.state == 1 {
            let elapsed = room.completion.is_some_and(|t| now() >= t);
            let text = if elapsed { "施工时间已到，可尝试验收。" }
                else { "施工尚未就绪，时间以本机服务为准。" };
            panel = panel.child(div().text_sm().text_color(p.muted).child(text));
        }
        if let Some(plan) = &view.confirm {
            return panel.child(div().child(plan.title.clone())).child(plan.detail)
                .child(div().flex().flex_wrap().gap_2()
                    .child(button("base-confirm", "确认执行", true, enabled)
                        .on_click(cx.listener(|ui, _, _, cx| ui.submit_base_plan(cx))))
                    .child(button("base-cancel", "取消", false, true)
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.saves.library.base.confirm = None;
                            cx.notify();
                        }))));
        }
        if !write { return panel; }
        let mut choices: Vec<(String, Plan, bool)> = Vec::new();
        match room.state {
            -1 => choices.push(("清理舱室".into(), room.plan("clean",None,"清理舱室".into(),"会消耗清理材料，由服务端核对楼层和连通性。"), true)),
            0 => {
                for offer in &room.choices {
                    let name = format!("建造{}", title(offer));
                    choices.push((name.clone(),room.plan("build",Some(offer),name,"会消耗建材或无人机。提交前不会修改存档。"),true));
                }
            }
            1 => choices.push(("确认完工".into(),room.plan("finish",None,"确认完工".into(),"需达到施工时间；不会消耗无人机强制完工。"),room.completion.is_none_or(|t| now() >= t))),
            2 => {
                if room.max_level.is_some_and(|max| room.level < max) {
                    choices.push(("升级".into(),room.plan("upgrade",None,format!("升级至 Lv.{}",room.level+1),"会消耗建材或无人机；执行后进入施工。"),true));
                }
                if room.degradable && room.level > 1 {
                    choices.push(("降级".into(),room.plan("downgrade",None,format!("降至 Lv.{}",room.level-1),"会降低设施容量。进驻超过下一级上限时不会执行。"),true));
                }
                if room.demolishable {
                    choices.push(("拆除".into(),room.plan("demolish",None,format!("拆除{}",room.title()),"房间将恢复为空舱，不退建材。仅允许未进驻、无在制或待领取产物的一级生产设施。"),true));
                }
            }
            _ => {}
        }
        if choices.is_empty() {
            return panel.child(div().text_sm().text_color(p.muted).child("当前房间没有可执行的操作。"));
        }
        panel.child(div().flex().flex_wrap().gap_2().children(choices.into_iter().enumerate()
            .map(|(index,(text, plan, ready))| {
                Button::new(("base-room-action", index)).label(SharedString::from(text))
                    .disabled(!enabled || !ready)
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        let state = &mut ui.saves.library.base;
                        state.notice = None;
                        state.confirm = Some(plan.clone());
                        cx.notify();
                    }))
            })))
    }

    fn submit_base_plan(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() { return; }
        let result = (|| -> anyhow::Result<TaskCommand> {
            let plan = self.saves.library.base.confirm.as_ref()
                .ok_or_else(|| anyhow::anyhow!("请先选择房间操作"))?;
            let service = self.service.as_ref()
                .filter(|s| s.writable && !s.stopping)
                .ok_or_else(|| anyhow::anyhow!("当前没有可写的本机服务"))?;
            let package = self.live_write_guard().map_err(anyhow::Error::msg)?;
            let mut cmd = backend::desktop_job(&self.repo, "save-base-room")?;
            cmd.arg("-ServiceId").arg(service.id().to_string())
                .arg("-ManagePort").arg(service.manage_port.to_string())
                .arg("-ServiceWork").arg(path_text(&service.work))
                .arg("-PackageHash").arg(package)
                .arg("-RequestJson").arg(serde_json::to_string(&plan.request)?);
            Ok(TaskCommand::mutation(cmd, backend::report_dir(&self.repo, "base-room")?)
                .with_report(Report::OnSuccess(Self::receive_base_plan)))
        })();
        self.saves.library.base.confirm = None;
        self.start_task(result, cx);
    }

    fn receive_base_plan(&mut self, value: &Value) -> anyhow::Result<Vec<String>> {
        anyhow::ensure!(self.current_save_source() && self.service.as_ref().is_some_and(|s| !s.stopping
            && value["serviceId"].as_u64() == Some(u64::from(s.id()))), "本机服务已切换，请刷新核对");
        anyhow::ensure!(value["packageHash"].as_str() == Some(self.live_write_guard().map_err(anyhow::Error::msg)?),
            "版本回执不符，请刷新核对，不要重复提交");
        let library = &mut self.saves.library;
        if let Some(current) = library.overview.as_mut().filter(|v| v.source == "live") {
            current.building = value.get("building").filter(|value| !value.is_null()).cloned();
        }
        let saved = value["saved"].as_bool() == Some(true);
        let notice = match (saved, value["building"].is_null()) {
            (true, true) => "已提交变更，但未能重读基建，请刷新核对。",
            (true, false) => "房间状态已更新。",
            (false, _) => value["notice"].as_str().unwrap_or("未收到确认，请刷新核对。"),
        };
        library.base.notice = Some((saved, notice.into()));
        anyhow::ensure!(saved, "{notice}");
        self.workspace.ledger.confirm(Page::SaveLibrary, "更新设施", None);
        Ok(vec![notice.into()])
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .ok().and_then(|v| i64::try_from(v.as_secs()).ok()).unwrap_or_default()
}
