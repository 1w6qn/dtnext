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
}

impl StrongholdView {
    pub(super) fn reset_editor(&mut self) {
        self.draft = None;
        self.notice = None;
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Progress,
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
}

#[derive(Deserialize)]
struct Model {
    seasons: Vec<Season>,
    busy: Option<bool>,
    #[serde(rename = "roomActive")]
    room_active: Option<bool>,
    #[serde(default)]
    persistent: bool,
}

#[derive(Deserialize)]
struct Season {
    id: String,
    version: String,
    current: bool,
    solo: Option<SoloProgress>,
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
        let reason = if overview.source != "live" {
            Some("当前为只读快照。要修改，请启动启用了存档写入的本机服务。")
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
            output = output.child(div().text_sm().text_color(p.muted).child(reason));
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
                can_edit && draft.activity == season.id && draft.version == season.version,
                cx,
            ));
        }
        output = output.child(
            div().flex().flex_wrap().gap_2().children(
                [
                    (Section::Progress, "stronghold-progress", "进度"),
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
            .parse::<i32>()
            .ok()
            .filter(|n| *n >= 0)
            .map(i64::from);
        let preview = if draft.field.starts_with("strategy:") {
            format!("解锁「{}」？不会补发奖励或增加通关次数。", draft.name)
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
                .child(div().text_sm().child("输入 0 至 2,147,483,647 的整数。"));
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
            anyhow::ensure!(
                self.saves
                    .library
                    .overview
                    .as_ref()
                    .is_some_and(|v| v.source == "live"),
                "请先刷新本机服务存档"
            );
            let service = self
                .service
                .as_ref()
                .filter(|s| s.writable && !s.stopping)
                .ok_or_else(|| anyhow::anyhow!("当前没有可写的本机服务"))?;
            let mut cmd = backend::desktop_script(&self.repo, "gpui/save-stronghold.ps1")?;
            cmd.arg("-ServiceId")
                .arg(service.id().to_string())
                .arg("-ManagePort")
                .arg(service.manage_port.to_string())
                .arg("-ServiceWork")
                .arg(path_text(&service.work))
                .arg("-RequestJson")
                .arg(
                    json!({"activity": draft.activity, "version": draft.version,
                    "field": draft.field, "expected": draft.old, "value": value})
                    .to_string(),
                );
            Ok(TaskCommand::json(
                cmd,
                backend::report_dir(&self.repo, "save-stronghold")?,
                Report::OnSuccess(Self::receive_stronghold),
            ))
        })();
        self.saves.library.stronghold.draft = None;
        self.start_task(result, cx);
    }

    fn receive_stronghold(&mut self, value: &Value) -> anyhow::Result<Vec<String>> {
        anyhow::ensure!(
            self.service.as_ref().is_some_and(
                |s| !s.stopping && value["serviceId"].as_u64() == Some(u64::from(s.id()))
            ),
            "本机服务已切换，请刷新存档核对"
        );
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
            if let Some(view) = value.get("stronghold").filter(|v| !v.is_null()) {
                current.stronghold = Some(view.clone());
            }
        }
        self.saves.library.stronghold.notice = Some((saved, notice.clone()));
        if saved {
            Ok(vec![notice])
        } else {
            anyhow::bail!("{notice}")
        }
    }
}
