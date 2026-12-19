use super::*;
use serde_json::json;

const ROWS: usize = 6;

#[derive(Default)]
pub(super) struct StrongholdView {
    season: Option<String>,
    section: Section,
    page: usize,
    draft: Option<Draft>,
    notice: Option<(bool, String)>,
    leave: Option<LeaveIntent>,
    lineup_pick: Option<(String, i64)>,
    ai_preview_revision: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Progress,
    Check,
    Strategies,
    Modes,
}

#[derive(Clone)]
struct Draft {
    activity: String,
    version: String,
    field: String,
    name: String,
    old: i64,
    value: Option<i64>,
    round_revision: Option<String>,
    bounds: (i64, i64),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoundEditor {
    activity: String,
    version: String,
    round: u8,
    revision: String,
    coin: i64,
    hp: i64,
    max_hp: i64,
    #[serde(default)]
    lineup: Vec<RoundUnit>,
    ai_plan: Option<AiPlan>,
    companion: Option<CoBoard>,
    #[serde(default)]
    companion_available: bool,
}

#[derive(Deserialize)]
struct CoBoard {
    budget: i32,
    cells: Vec<i32>,
    assigned: Vec<i32>,
    spent: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AiPlan {
    reserve: i32,
    after_visible_actions_coin: i32,
    actions: Vec<AiMove>,
    ready_recommended: bool,
}

#[derive(Deserialize)]
struct AiMove {
    action: String,
    args: serde_json::Value,
}

impl AiMove {
    fn label(&self) -> String {
        match self.action.as_str() {
            "shopBuy" => format!("招募商店第 {} 格", self.args["slotId"].as_i64().unwrap_or_default() + 1),
            "changePosition" => self.args["positions"].as_array().and_then(|positions| positions.last())
                .map(|unit| format!("部署棋子 #{} 到第 {} 行第 {} 列",
                    unit["instId"].as_i64().unwrap_or_default(),
                    unit["position"].as_i64().unwrap_or_default() >> 16,
                    unit["position"].as_i64().unwrap_or_default() & 0xffff
                )).unwrap_or_else(|| "调整站位".into()),
            "shopUpgrade" => "有余钱，提升商店等级".into(),
            "shopRefresh" => "刷新一次，再按新商店重算".into(),
            _ => "保留现状".into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoundUnit {
    id: i64,
    label: String,
    deployed: bool,
}

#[derive(Deserialize)]
struct Model {
    seasons: Vec<Season>,
    busy: Option<bool>,
    #[serde(rename = "roomActive")]
    room_active: Option<bool>,
    #[serde(default)]
    persistent: bool,
    room: Option<Room>,
    #[serde(rename = "roundEditor")]
    round_editor: Option<RoundEditor>,
    #[serde(default, rename = "roomUnavailable")]
    room_unavailable: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LeaveIntent { Pause, Exit, Abandon }

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Room {
    valid: bool,
    activity: String,
    version: String,
    phase: String,
    lobby: bool,
    disbands: bool,
    others_alive: bool,
    has_catalog: bool,
    #[serde(default)]
    has_release_baseline: bool,
    global_bans: Vec<String>,
    taken_bands: Vec<String>,
    seats: Vec<Seat>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Seat {
    number: u64,
    mine: bool,
    leader: bool,
    ready: bool,
    settled: bool,
    round: u64,
    client_observed: bool,
    assets_observed: bool,
    issues: Vec<String>,
    http_age: Option<u64>,
    team_age: Option<u64>,
    battle_age: Option<u64>,
    load_age: Option<u64>,
    battle_joins: Option<u64>,
}

fn age(seconds: Option<u64>) -> String {
    match seconds {
        None => "未观察到".to_owned(),
        Some(v) if v < 60 => format!("{v} 秒前"),
        Some(v) if v < 3600 => format!("{} 分钟前", v / 60),
        Some(v) => format!("{} 小时前", v / 3600),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LastResume {
    round: u64,
    matched: Option<bool>,
    settled_at: Option<i64>,
}

fn instant(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "时间未知".to_owned())
}


#[derive(Deserialize)]
struct Season {
    id: String,
    version: String,
    current: bool,
    solo: Option<SoloProgress>,
    #[serde(rename = "lastResume")]
    last_resume: Option<LastResume>,
    trophies: Option<i64>,
    balance: Option<i64>,
    earned: Option<i64>,
    strategies: Vec<Strategy>,
    modes: Vec<Mode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SoloProgress {
    version: String,
    mode: String,
    phase: String,
    resume_phase: Option<String>,
    round: Option<u64>,
    hp: Option<i64>,
    coin: Option<i64>,
    matching: Option<bool>,
    #[serde(default)]
    mode_bans: Vec<String>,
    #[serde(default)]
    global_bans: Vec<String>,
    personal_bans: Option<Vec<String>>,
    selected_group: Option<Vec<String>>,
    resume_until: Option<i64>,
    checked_round: Option<u64>,
    resume_matched: Option<bool>,
}

/// A local checkpoint alone cannot establish that the current service can resume it.
pub(super) fn resumable(value: &Value) -> bool {
    let Ok(model) = Model::deserialize(value) else { return false };
    model.persistent && model.busy == Some(true) && model.room_active == Some(false)
        && !model.room_unavailable && model.room.is_none()
        && model.seasons.iter().any(|season| season.current && season.solo.as_ref().is_some_and(|run| {
            run.version == season.version && run.phase == "paused"
                && run.matching == Some(true) && run.resume_until.is_none()
                && matches!(run.resume_phase.as_deref(), Some("preparation" | "specialPreparation" | "battle"))
                && run.round.is_some_and(|v| v > 0) && run.checked_round == run.round
                && run.resume_matched.is_none()
        }))
}

impl SoloProgress {
    fn summary(&self) -> String {
        let phase = match self.phase.as_str() {
            "briefing" => "开局情报",
            "strategy" => "策略选择",
            "diy" => "自选干员",
            "loading" => "场景加载",
            "specialPreparation" => "机变选择",
            "preparation" => "准备中",
            "battle" => "作战中",
            "finished" => "待结算",
            "paused" => match self.resume_phase.as_deref() {
                Some("battle") => "作战暂离",
                Some("specialPreparation") => "机变选择暂离",
                Some("preparation") => "准备阶段暂离",
                _ => "已暂离",
            },
            _ => "阶段未知",
        };
        let mut parts = vec![localized(&self.mode).to_owned(), self.version.clone(), phase.to_owned()];
        if let Some(round) = self.round.filter(|round| *round > 0) {
            parts.push(format!("第 {round} 回合"));
        }
        if let Some(hp) = self.hp {
            parts.push(format!("目标生命 {hp}"));
        }
        if let Some(coin) = self.coin {
            parts.push(format!("资金 {coin}"));
        }
        parts.join(" · ")
    }
}

#[derive(Deserialize)]
struct Strategy {
    id: String,
    name: String,
    unlocked: bool,
    progress: Option<i64>,
    target: Option<i64>,
}

#[derive(Deserialize)]
struct Mode {
    name: String,
    wins: i64,
    unlocked: bool,
}

fn localized(name: &str) -> &str {
    match name {
        "mode_single_normal" => "单人模拟",
        "mode_single_fast" => "极速模拟",
        "mode_multi_normal" => "协作模拟",
        _ => name,
    }
}

impl Desktop {
    fn stronghold_check(&self, model: &Model, season: &Season, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let mut details = div().flex().flex_col().gap_2();
        let room = model.room.as_ref().filter(|room| room.activity == season.id);
        let solo = season.solo.as_ref();
        let restriction = |title: &str, ids: &[String]| div().text_sm().child(format!("{title}：{}",
            if ids.is_empty() { "未记录".to_owned() } else { ids.join("、") }));
        if let Some(room) = room {
            let phase = match room.phase.as_str() {
                "building" => "组队", "matching" => "匹配", "briefing" => "开局情报",
                "strategy" => "策略", "diy" => "自选干员", "loading" => "进图加载",
                "specialPreparation" => "机变", "preparation" => "休整", "battle" => "作战",
                "helpBattle" => "支援", "finished" => "待结算", _ => "未知阶段",
            };
            let mut members = div().flex().flex_col().gap_2();
            for seat in &room.seats {
                let mut checks = Vec::new();
                if !seat.client_observed { checks.push("游戏版本未上报"); }
                if !seat.assets_observed { checks.push("活动资源未上报"); }
                if !room.has_catalog { checks.push("缺活动目录"); }
                let compatibility = if !seat.issues.is_empty() {
                    format!("{}不一致，准备阶段需修复", seat.issues.join("、"))
                } else if !checks.is_empty() {
                    checks.join(" · ")
                } else if room.seats.len() < 2 {
                    "等待队友核对版本".to_owned()
                } else if room.seats.iter().any(|s| !s.issues.is_empty() || !s.client_observed || !s.assets_observed) {
                    "本席已上报，仍需核对队友".to_owned()
                } else if !room.has_release_baseline {
                    "各席上报一致，服务缺少完整版本信息，尚不能核实服务端版本".to_owned()
                } else {
                    "各席上报版本与服务版本一致，活动期次和内容包匹配".to_owned()
                };
                members = members.child(div().flex().flex_col().gap_1().p_2().rounded_md().bg(p.surface)
                    .child(div().text_sm().child(format!("{} 号位{}{} · 第 {} 回合 · {}",
                        seat.number, if seat.mine { "（你）" } else { "" }, if seat.leader { " · 队长" } else { "" },
                        seat.round, if seat.settled { "已结算" } else if seat.ready { "已准备" } else { "未准备" })))
                    .child(div().text_sm().text_color(if seat.issues.is_empty() { p.text } else { p.warning }).child(compatibility))
                    .child(div().text_xs().text_color(p.muted).child(format!(
                        "游戏 HTTP {} · 组队通道 {} · 战斗通道 {}（接入 {} 次） · 加载确认 {}",
                        age(seat.http_age), age(seat.team_age), age(seat.battle_age),
                        seat.battle_joins.unwrap_or_default(), age(seat.load_age)))));
            }
            details = details.child(div().text_sm().child(format!(
                    "{} · {phase} · {}", room.version, if room.valid { "当前席位房间有效" } else { "房间已失效或已结算" })))
                .child(div().text_xs().text_color(p.muted).child(
                    "显示刷新时本次服务实际收到的请求；不是实时在线状态。通道接入不等于已进图。"))
                .child(bounded_results(("stronghold-channel-check", room.seats.len()), members))
                .child(restriction("全局禁用盟约", &room.global_bans))
                .child(restriction("队伍已选策略，不可重复", &room.taken_bands));
        } else if let Some(run) = solo {
            details = details.child(div().text_sm().child(match run.matching {
                    Some(true) => "原内容包和模拟模式匹配。",
                    Some(false) => "当前资源与原局不匹配。请切回原版本，勿新建覆盖。",
                    None => "离线快照不能核对服务端资源。",
                }))
                .child(restriction("模式固定禁用", &run.mode_bans))
                .child(restriction("两组共用禁用", &run.global_bans))
                .when_some(run.selected_group.as_ref(), |d, rows| d.child(restriction("当前核心盟约", rows)))
                .when_some(run.personal_bans.as_ref(), |d, rows| d.child(restriction("个人所选组禁用", rows)));
            if let Some(round) = run.checked_round {
                let reason = match run.resume_matched {
                    Some(true) => "恢复时回合、生命、棋盘、盟约与商店一致",
                    Some(false) => "恢复时有差异，请先核对，勿继续覆盖",
                    None => "已保存暂离检查点，等待游戏内恢复",
                };
                details = details.child(div().text_sm().child(format!("第 {round} 回合 · {reason}")));
            }
            if model.persistent && model.room_active == Some(false) && !model.room_unavailable
                && season.current && run.version == "V3_1_1" && run.version == season.version
                && run.matching == Some(true) && run.phase == "paused"
                && run.resume_phase.as_deref() == Some("preparation")
                && run.checked_round.is_some() && run.checked_round == run.round
                && run.resume_matched.is_none()
            {
                details = details.child(div().text_sm().text_color(p.muted).child(
                    "本局是主动暂离，原回合休整已保存。回游戏可点「断线重连」。实测此续局路径会显示「出现超时异常，战斗将重新进行」，确认后回到原回合；请核对回合与整备，不要点放弃。此说明不适用于实际断线。"));
            }
            if let Some(ts) = run.resume_until {
                details = details.child(div().text_sm().text_color(p.warning)
                    .child(format!("旧赛季限时接回：{} 前（本机时间）", instant(ts))));
            }
        } else if let Some(last) = &season.last_resume {
            let check = match last.matched {
                Some(true) => "恢复时状态一致", Some(false) => "恢复时状态有差异", None => "未收到恢复对照",
            };
            details = details.child(div().text_sm().child(format!("上局第 {} 回合暂离 · {check} · {} 已结算",
                last.round, last.settled_at.map(instant).unwrap_or_default())));
        } else {
            details = details.child(div().text_sm().text_color(p.muted).child(if model.room_unavailable {
                "房间库暂不可用，无法核对队友或战斗通道。"
            } else if model.room_active == Some(true) {
                "房间数据尚未就绪，或属于其他赛季。请稍后刷新。"
            } else {
                "当前没有可读的模拟。离线快照不能核对联合房间。"
            }));
        }

        let selected = self.saves.library.stronghold.leave;
        let choices = div().flex().flex_wrap().items_center().gap_2()
            .child(div().text_sm().text_color(p.muted).child("查看操作后果"))
            .children([
                ("stronghold-pause-info", "暂离", LeaveIntent::Pause),
                ("stronghold-exit-info", "退出", LeaveIntent::Exit),
                ("stronghold-abandon-info", "放弃", LeaveIntent::Abandon),
            ].into_iter().map(|(key, name, intent)| {
                button(key, name, selected == Some(intent), true)
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.saves.library.stronghold.leave = Some(intent);
                        cx.notify();
                    }))
            }));
        let explanation = match (selected, room, solo) {
            (None, _, _) => "只读预览。实际操作需回游戏内确认，不会在这里更改对局。",
            (Some(LeaveIntent::Pause), Some(_), _) => "联合模拟不能全队暂停。断开后队友与回合计时仍继续，尽快重连。",
            (Some(LeaveIntent::Pause), _, Some(run)) if run.phase == "paused" =>
                "已主动暂离，不是网络中断。回游戏终端选继续，不会重新结算或另开一局。",
            (Some(LeaveIntent::Pause), _, Some(run)) if run.phase == "battle" =>
                "若游戏内提供暂离，将保留本回合起点，不保存战斗帧，不在此时结算。",
            (Some(LeaveIntent::Pause), _, Some(run)) if matches!(run.phase.as_str(), "preparation" | "specialPreparation") =>
                "在单人休整或支持的机变选择阶段暂离，保留原回合，不结算。旧赛季请留意期限。",
            (Some(LeaveIntent::Pause), _, _) => "当前没有已确认可暂离的阶段。",
            (Some(LeaveIntent::Exit), Some(room), _) if room.lobby && room.disbands =>
                "此时退出会解散房间，队友也需重新组队，不产生作战结算。",
            (Some(LeaveIntent::Exit), Some(room), _) if room.lobby =>
                "退出当前席位，不保留回原席位的承诺。队友可继续组队，未开战不结算。",
            (Some(LeaveIntent::Exit), Some(_), _) =>
                "关闭客户端不是暂离。对局和队友仍在继续，超时后可能无法接回。",
            (Some(LeaveIntent::Exit), _, _) =>
                "在选人阶段退出会离开队伍，不结算。已有单人进度时，先在游戏内暂离再关闭客户端。",
            (Some(LeaveIntent::Abandon), Some(room), _) if room.lobby =>
                "尚未进入战斗，请核对退出队伍的影响。",
            (Some(LeaveIntent::Abandon), Some(room), _) if room.others_alive =>
                "永久结束本席作战，不能续局。队友仍可继续；主动提前退出不发本席奖励。",
            (Some(LeaveIntent::Abandon), _, _) =>
                "永久结束本局，不能恢复。按实际结算规则处理，不等于通关或保证有奖励。",
        };
        details.child(choices)
            .child(div().text_sm().child(explanation))
            .child(div().flex().child(button("stronghold-refresh-check", "刷新本局状态", false, !self.tasks.busy())
                .on_click(cx.listener(|ui, _, _, cx| ui.read_save_overview(true, cx)))))
    }

    pub(super) fn render_stronghold(
        &self,
        overview: &Overview,
        source: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.appearance.palette();
        let view = &self.saves.library.stronghold;
        let Some(model) = overview
            .stronghold
            .as_ref()
            .and_then(|raw| Model::deserialize(raw).ok())
        else {
            return card(
                cx,
                "卫戍协议",
                "暂未读到卫戍协议数据。请刷新存档；若本机服务仍是旧版，请正常重启服务。",
            );
        };
        let Some(season) = model
            .seasons
            .iter()
            .find(|s| view.season.as_ref() == Some(&s.id))
            .or_else(|| model.seasons.iter().find(|s| s.solo.is_some()))
            .or_else(|| model.seasons.iter().find(|s| s.current))
            .or_else(|| model.seasons.last())
        else {
            return card(
                cx,
                "卫戍协议",
                "此档暂无赛季记录。先在游戏里进入一次卫戍协议，再刷新存档。",
            );
        };
        let reason = if let Err(reason) = self.live_write_guard() {
            Some(reason)
        } else if model.busy != Some(false) {
            Some("请先退出协作房间，或结束并结算当前模拟，然后刷新。")
        } else if !season.current {
            Some("这不是正在开放的赛季，只能查看。")
        } else if !model.persistent
            || !self
                .service
                .as_ref()
                .is_some_and(|s| s.writable && !s.stopping)
        {
            Some("当前服务只读。要修改，请在设置中启用存档写入后重新启动本机服务。")
        } else {
            None
        };
        let can_edit = reason.is_none() && !self.tasks.busy();
        let round_editor = model.round_editor.as_ref().filter(|edit| {
            season.id == edit.activity && season.version == edit.version
                && self.live_write_guard().is_ok()
        });
        let mut output = card(cx, "卫戍协议", format!("{} · {}", season.version, source));
        if model.seasons.len() > 1 {
            output = output.child(div().flex().flex_wrap().gap_2().children(
                model.seasons.iter().enumerate().map(|(i, s)| {
                    let id = s.id.clone();
                    let b = Button::new(("stronghold-season", i)).label(s.version.clone());
                    (if s.id == season.id { b.primary() } else { b }).on_click(cx.listener(
                        move |ui, _, _, cx| {
                            let view = &mut ui.saves.library.stronghold;
                            view.season = Some(id.clone());
                            view.page = 0;
                            view.draft = None;
                            view.notice = None;
                            view.leave = None;
                            cx.notify();
                        },
                    ))
                }),
            ));
        }
        if let Some(run) = &season.solo {
            output = output.child(div().text_sm().text_color(p.text).child(run.summary()));
        } else if let Some(reason) = overview.snapshot_issue(&["dnExt"]) {
            output = output.child(div().text_sm().text_color(p.muted)
                .child(format!("单人续局状态未知。{reason}")));
        }
        if model.room_active == Some(true) {
            output = output.child(div().text_sm().child("联合模拟正在组队或对局中。"));
        } else if overview.source == "snapshot" {
            output = output.child(div().text_sm().text_color(p.muted).child("离线快照不含联合房间状态。"));
        }
        if let Some(reason) = reason {
            if round_editor.is_none() {
                output = output.child(div().text_sm().text_color(p.muted).child(reason));
            }
        }
        if let Some((ok, notice)) = view.notice.as_ref() {
            output = output.child(
                div()
                    .text_sm()
                    .text_color(if *ok { p.accent } else { p.danger })
                    .child(notice.clone()),
            );
        }
        if let Some(draft) = view.draft.as_ref() {
            return output.child(self.render_stronghold_draft(
                draft,
                if let Some(revision) = &draft.round_revision {
                    !self.tasks.busy() && round_editor.is_some_and(|edit| &edit.revision == revision)
                } else {
                    can_edit && draft.activity == season.id && draft.version == season.version
                },
                cx,
            ));
        }
        if let Some(edit) = round_editor {
            let buttons = [
                ("stronghold-round-coin", "修改局内资金", "局内资金", "roundCoin", edit.coin, (0, 255)),
                ("stronghold-round-hp", "修改局内生命", "局内生命", "roundHp", edit.hp, (1, edit.max_hp)),
            ].into_iter().map(|(id, label, name, field, old, bounds)| {
                let draft = Draft {
                    activity: edit.activity.clone(), version: edit.version.clone(),
                    field: field.into(), name: name.into(), old, value: None,
                    round_revision: Some(edit.revision.clone()), bounds,
                };
                button(id, label, false, !self.tasks.busy()).on_click(cx.listener(move |ui, _, window, cx| {
                    ui.saves.library.stronghold_value.update(cx, |entry, cx| {
                        entry.set_value(draft.old.to_string(), window, cx);
                    });
                    ui.saves.library.stronghold.draft = Some(draft.clone());
                    ui.saves.library.stronghold.notice = None;
                    cx.notify();
                }))
            });
            output = output.child(
                div().flex().flex_col().gap_2().p_2()
                    .child(format!("本机单人休整编辑 · 第 {} 回合", edit.round))
                    .child(div().text_sm().text_color(p.muted).child("只编辑当前暂离记录；断线重连后从游戏查看变更。不会推进回合或添加干员。"))
                    .child(div().flex().gap_2().children(buttons)),
            );
            if edit.companion_available || edit.companion.is_some() {
                let on = edit.companion.is_some();
                let draft = Draft {
                    activity: edit.activity.clone(), version: edit.version.clone(),
                    field: "roundCompanion".into(),
                    name: if on { "关闭本局规则队友，保留所有棋子".into() } else {
                        "开启本局规则队友：每轮最多用2金币，只在自己的两个后排格放棋。不替你准备或提交战报。".into()
                    },
                    old: i64::from(on), value: Some(i64::from(!on)),
                    round_revision: Some(edit.revision.clone()), bounds: (0, 1),
                };
                let mut panel = div().flex().flex_col().gap_2().p_2()
                    .child(button("stronghold-companion",
                        if on { "关闭本局规则队友" } else { "开启本局规则队友（本机单人共板）" },
                        false, self.service.as_ref().is_some_and(|svc| svc.writable) && !self.tasks.busy())
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.saves.library.stronghold.draft = Some(draft.clone());
                            cx.notify();
                        })));
                if let Some(agent) = &edit.companion {
                    let cells = agent.cells.iter().map(|p| format!("({},{})", p >> 16, p & 0xffff))
                        .collect::<Vec<_>>().join("、");
                    panel = panel.child(format!("后排 {cells}：队友棋子 {}；本轮花费 {}/{} 金币",
                        agent.assigned.len(), agent.spent, agent.budget));
                }
                output = output.child(panel);
            }
            if let Some(plan) = &edit.ai_plan {
                let revision = edit.revision.clone();
                let visible = view.ai_preview_revision.as_deref() == Some(revision.as_str());
                let preview = button("stronghold-ai-preview",
                    if visible { "收起规则 AI 建议" } else { "预览规则 AI 建议" }, false, true)
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        let rendered = &mut ui.saves.library.stronghold.ai_preview_revision;
                        *rendered = if rendered.as_deref() == Some(revision.as_str()) {
                            None
                        } else { Some(revision.clone()) };
                        cx.notify();
                    }));
                let mut panel = div().flex().flex_col().gap_2().p_2().child(preview);
                if visible {
                    panel = panel.child(div().text_sm().text_color(p.muted)
                        .child("预览不会写档。执行只使用本局资金和编队，不替你准备就绪或打仗。"))
                        .child(format!("留存下限 {}／执行建议后余 {}",
                            plan.reserve, plan.after_visible_actions_coin));
                    for (idx, step) in plan.actions.iter().enumerate() {
                        panel = panel.child(format!("{}. {}", idx + 1, step.label()));
                    }
                    if !plan.actions.is_empty() {
                        let draft = Draft {
                            activity: edit.activity.clone(), version: edit.version.clone(),
                            field: "roundAiPrepare".into(),
                            name: format!("执行 {} 项准备动作，资金 {} → {}",
                                plan.actions.len(), edit.coin, plan.after_visible_actions_coin),
                            old: edit.coin, value: Some(i64::from(plan.after_visible_actions_coin)),
                            round_revision: Some(edit.revision.clone()), bounds: (0, 0),
                        };
                        panel = panel.child(button("stronghold-ai-apply", "确认这些准备动作", true,
                            self.service.as_ref().is_some_and(|svc| svc.writable) && !self.tasks.busy())
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.saves.library.stronghold.draft = Some(draft.clone());
                                cx.notify();
                            })));
                    }
                    panel = panel.child(if plan.ready_recommended {
                        "已有可上阵单位，可考虑准备就绪"
                    } else { "继续补阵或刷新后重算" });
                }
                output = output.child(panel);
            }
            let selected = view.lineup_pick.as_ref().and_then(|(revision, id)| {
                if *revision != edit.revision { return None; }
                edit.lineup.iter().find(|row| row.deployed && row.id == *id)
            });
            if edit.lineup.iter().any(|row| row.deployed)
                && edit.lineup.iter().any(|row| !row.deployed)
            {
                let battle = edit.lineup.iter().filter(|unit| unit.deployed).map(|unit| {
                    let pick = (edit.revision.clone(), unit.id);
                    let button = Button::new(("select-deployed", unit.id as usize))
                        .label(format!("{} #{}", unit.label, unit.id));
                    let button = if selected.is_some_and(|row| row.id == unit.id) {
                        button.primary()
                    } else { button };
                    button.on_click(cx.listener(move |ui, _, _, cx| {
                        if !ui.tasks.busy() {
                            ui.saves.library.stronghold.lineup_pick = Some(pick.clone());
                            cx.notify();
                        }
                    }))
                });
                let reserve = edit.lineup.iter().filter(|unit| !unit.deployed).filter_map(|unit| {
                    let board = selected?;
                    let draft = Draft {
                        activity: edit.activity.clone(), version: edit.version.clone(),
                        field: "roundSwap".into(), name: format!("{} 下场，{} 上场", board.label, unit.label),
                        old: board.id, value: Some(unit.id), round_revision: Some(edit.revision.clone()),
                        bounds: (0, 0),
                    };
                    Some(Button::new(("select-reserve", unit.id as usize))
                        .label(format!("{} #{}", unit.label, unit.id))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if !ui.tasks.busy() {
                                ui.saves.library.stronghold.draft = Some(draft.clone());
                                ui.saves.library.stronghold.notice = None;
                                cx.notify();
                            }
                        })))
                });
                output = output.child(div().flex().flex_col().gap_2().p_2()
                    .child("调整阵容：先选下场干员，再选上场干员")
                    .child(div().flex().flex_wrap().gap_2().children(battle))
                    .child(div().flex().flex_wrap().gap_2().children(reserve)));
            }
        }
        output = output.child(
            div().flex().flex_wrap().gap_2().children(
                [
                    (Section::Progress, "stronghold-progress", "进度"),
                    (Section::Check, "stronghold-check", "连接与续局"),
                    (Section::Strategies, "stronghold-strategies", "策略"),
                    (Section::Modes, "stronghold-modes", "模拟模式"),
                ]
                .map(|(section, id, name)| {
                    button(id, name, view.section == section, true).on_click(cx.listener(
                        move |ui, _, _, cx| {
                            ui.saves.library.stronghold.section = section;
                            ui.saves.library.stronghold.page = 0;
                            cx.notify();
                        },
                    ))
                }),
            ),
        );
        if view.section == Section::Check {
            return output.child(self.stronghold_check(&model, season, cx));
        }
        if view.section == Section::Progress {
            let mut metrics = div().flex().flex_wrap().gap_3();
            for (i, (key, name, value)) in [
                ("trophies", "奖杯", season.trophies),
                ("balance", "赛季商店余额", season.balance),
                ("earned", "赛季累计获取", season.earned),
            ]
            .into_iter()
            .enumerate()
            {
                let mut metric =
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .min_w(px(136.))
                        .p_2()
                        .child(badge(
                            p,
                            name,
                            value.map_or_else(|| "—".into(), |n| n.to_string()),
                            p.accent,
                        ));
                if reason.is_none()
                    && key != "earned"
                    && let Some(old) = value
                {
                    let draft = Draft {
                        activity: season.id.clone(),
                        version: season.version.clone(),
                        field: key.into(),
                        name: name.into(),
                        old,
                        value: None,
                        round_revision: None,
                        bounds: (0, i32::MAX.into()),
                    };
                    metric = metric.child(
                        Button::new(("stronghold-metric", i))
                            .label("修改")
                            .disabled(!can_edit)
                            .on_click(cx.listener(move |ui, _, window, cx| {
                                let start = draft.old.to_string();
                                ui.saves
                                    .library
                                    .stronghold_value
                                    .update(cx, |entry, cx| entry.set_value(start, window, cx));
                                ui.saves.library.stronghold.draft = Some(draft.clone());
                                ui.saves.library.stronghold.notice = None;
                                cx.notify();
                            })),
                    );
                }
                metrics = metrics.child(metric);
            }
            return output.child(metrics);
        }
        let count = if view.section == Section::Strategies {
            season.strategies.len()
        } else {
            season.modes.len()
        };
        if count == 0 {
            return output.child("此赛季没有记录。");
        }
        let total = count.div_ceil(ROWS);
        let page = view.page.min(total - 1);
        let mut rows = div().flex().flex_col().gap_1();
        if view.section == Section::Strategies {
            for (i, strategy) in season
                .strategies
                .iter()
                .enumerate()
                .skip(page * ROWS)
                .take(ROWS)
            {
                let progress = match (strategy.progress, strategy.target) {
                    (Some(value), Some(target)) if target > 0 => format!(" · {value}/{target}"),
                    _ => String::new(),
                };
                let status = if strategy.unlocked {
                    "已解锁"
                } else {
                    "未解锁"
                };
                let mut row = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .p_2()
                    .child(format!("{} · {status}{progress}", strategy.name));
                if !strategy.unlocked && reason.is_none() {
                    let draft = Draft {
                        activity: season.id.clone(),
                        version: season.version.clone(),
                        field: format!("strategy:{}", strategy.id),
                        name: strategy.name.clone(),
                        old: 0,
                        value: Some(1),
                        round_revision: None,
                        bounds: (0, 1),
                    };
                    row = row.child(
                        Button::new(("stronghold-unlock", i))
                            .label("解锁")
                            .disabled(!can_edit)
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.saves.library.stronghold.draft = Some(draft.clone());
                                ui.saves.library.stronghold.notice = None;
                                cx.notify();
                            })),
                    );
                }
                rows = rows.child(row);
            }
        } else {
            for mode in season.modes.iter().skip(page * ROWS).take(ROWS) {
                let status = if mode.unlocked {
                    "已解锁"
                } else {
                    "未解锁"
                };
                rows = rows.child(div().p_2().child(format!(
                    "{} · {status} · 通关 {} 次",
                    localized(&mode.name),
                    mode.wins
                )));
            }
        }
        output.child(rows).when(total > 1, |out| {
            out.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        button("stronghold-prev", "上一页", false, page > 0).on_click(cx.listener(
                            move |ui, _, _, cx| {
                                ui.saves.library.stronghold.page = page.saturating_sub(1);
                                cx.notify();
                            },
                        )),
                    )
                    .child(format!("{} / {total}", page + 1))
                    .child(
                        button("stronghold-next", "下一页", false, page + 1 < total).on_click(
                            cx.listener(move |ui, _, _, cx| {
                                ui.saves.library.stronghold.page = (page + 1).min(total - 1);
                                cx.notify();
                            }),
                        ),
                    ),
            )
        })
    }

    fn render_stronghold_draft(&self, draft: &Draft, enabled: bool, cx: &mut Context<Self>) -> Div {
        let value = self
            .saves
            .library
            .stronghold_value
            .read(cx)
            .value()
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|n| (draft.bounds.0..=draft.bounds.1).contains(n));
        let preview = if draft.field.starts_with("strategy:") {
            format!("解锁「{}」？不会补发奖励或增加通关次数。", draft.name)
        } else if matches!(draft.field.as_str(), "roundSwap" | "roundAiPrepare" | "roundCompanion") {
            draft.name.clone()
        } else if let Some(next) = draft.value {
            format!("{}：{} → {}", draft.name, draft.old, next)
        } else {
            format!("修改{} · 当前 {}", draft.name, draft.old)
        };
        let mut panel = div().flex().flex_col().gap_2().child(preview);
        if draft.value.is_none() {
            panel = panel
                .child(
                    div()
                        .w(px(230.))
                        .child(Input::new(&self.saves.library.stronghold_value)),
                )
                .child(div().text_sm().child(format!("请输入 {} 到 {} 的整数。", draft.bounds.0, draft.bounds.1)));
        }
        panel.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(if draft.value.is_some() {
                    button("stronghold-editor-confirm", "确认写入", true, enabled)
                        .on_click(cx.listener(|ui, _, _, cx| ui.submit_stronghold(cx)))
                } else {
                    button(
                        "stronghold-editor-preview",
                        "预览修改",
                        true,
                        enabled && value.is_some_and(|v| v != draft.old),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(draft) = ui.saves.library.stronghold.draft.as_mut() {
                            draft.value = value;
                        }
                        cx.notify();
                    }))
                })
                .child(
                    button("stronghold-editor-cancel", "取消", false, true).on_click(cx.listener(
                        |ui, _, _, cx| {
                            ui.saves.library.stronghold.draft = None;
                            cx.notify();
                        },
                    )),
                ),
        )
    }

    fn submit_stronghold(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let result = (|| -> anyhow::Result<TaskCommand> {
            let draft = self
                .saves
                .library
                .stronghold
                .draft
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("请先选择要修改的字段"))?;
            let value = draft.value.ok_or_else(|| anyhow::anyhow!("请先预览修改"))?;
            let package = self.live_write_guard().map_err(anyhow::Error::msg)?;
            let service = self
                .service
                .as_ref()
                .filter(|s| s.writable && !s.stopping)
                .ok_or_else(|| anyhow::anyhow!("当前没有可写的本机服务"))?;
            let mut request = json!({
                "activity": draft.activity, "version": draft.version,
                "field": draft.field, "expected": draft.old, "value": value,
            });
            if let Some(revision) = &draft.round_revision {
                request["roundRevision"] = json!(revision);
            }
            let mut cmd = backend::desktop_job(&self.repo, "save-stronghold")?;
            cmd.arg("-ServiceId")
                .arg(service.id().to_string())
                .arg("-ManagePort")
                .arg(service.manage_port.to_string())
                .arg("-ServiceWork")
                .arg(path_text(&service.work))
                .arg("-PackageHash").arg(package)
                .arg("-RequestJson").arg(request.to_string());
            Ok(TaskCommand::mutation(cmd, backend::report_dir(&self.repo, "save-stronghold")?)
                .with_report(Report::OnSuccess(Self::receive_stronghold)))
        })();
        self.saves.library.stronghold.draft = None;
        self.start_task(result, cx);
    }

    fn receive_stronghold(&mut self, value: &Value) -> anyhow::Result<Vec<String>> {
        anyhow::ensure!(
            self.current_save_source() && self.service.as_ref().is_some_and(
                |s| !s.stopping && value["serviceId"].as_u64() == Some(u64::from(s.id()))
            ),
            "本机服务已切换，请刷新存档核对"
        );
        anyhow::ensure!(value["packageHash"].as_str() == Some(self.live_write_guard().map_err(anyhow::Error::msg)?),
            "版本回执不符，请刷新核对，不要重复提交");
        let saved = value["saved"].as_bool() == Some(true);
        let notice = value["notice"]
            .as_str()
            .unwrap_or("未收到确认，请刷新核对。")
            .to_owned();
        if let Some(current) = self
            .saves
            .library
            .overview
            .as_mut()
            .filter(|v| v.source == "live")
        {
            current.stronghold = value.get("stronghold").filter(|v| v["uid"] == "1").cloned();
        }
        self.saves.library.stronghold.notice = Some((saved, notice.clone()));
        if saved {
            self.workspace.ledger.confirm(Page::SaveLibrary, "更新卫戍记录", None);
            Ok(vec![notice])
        } else {
            anyhow::bail!("{notice}")
        }
    }
}
