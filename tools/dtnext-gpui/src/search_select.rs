//! One editable input with a bounded, keyboard-accessible list of real values.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use gpui::{
    Context, Div, InteractiveElement, KeyDownEvent, ParentElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    input::{Input, InputEvent},
};

use crate::{Desktop, Field, path_text, window::button};

const ROWS: usize = 8;

const FIELDS: &[Field] = &[
    Field::GamePort,
    Field::ManagePort,
    Field::Regulation,
    Field::PluginId,
    Field::ReleaseRoot,
    Field::AssetProfile,
    Field::HistorySearch,
    Field::PlayerUid,
    Field::ImportFile,
    Field::RoomKey,
    Field::Stage,
    Field::OfficialStage,
    Field::Roster,
    Field::Levels,
    Field::Worker,
    Field::Scratch,
    Field::Budget,
    Field::Replay,
];

#[derive(Clone)]
pub(crate) struct Candidate {
    value: String,
    label: String,
}
impl Candidate {
    pub(crate) fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }

    fn path(path: &Path, title: Option<&str>) -> Self {
        let text = path_text(path);
        let label = title.map_or_else(|| text.clone(), |title| format!("{title} · {text}"));
        Self::new(text, label)
    }
}

pub(crate) fn matches(query: &str, value: &str, label: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let value = value.to_lowercase();
    let label = label.to_lowercase();
    query.split_whitespace().all(|part| {
        let token = part.to_lowercase();
        value.contains(&token) || label.contains(&token)
    })
}

fn filtered(query: &str, candidates: Vec<Candidate>) -> (Vec<Candidate>, usize) {
    let query = query.trim().to_lowercase();
    let mut seen = BTreeSet::new();
    let mut candidates: Vec<_> = candidates
        .into_iter()
        .filter(|row| matches(&query, &row.value, &row.label) && seen.insert(row.value.clone()))
        .collect();
    if !query.is_empty() {
        candidates.sort_by_key(|row| {
            let value = row.value.to_lowercase();
            let label = row.label.to_lowercase();
            if value == query || label == query {
                0
            } else if value.starts_with(&query) || label.starts_with(&query) {
                1
            } else {
                2
            }
        });
    }
    let count = candidates.len();
    candidates.truncate(ROWS);
    (candidates, count)
}

#[derive(Default)]
pub(crate) struct State {
    open: Option<Field>,
    unfiltered: bool,
    recent: BTreeMap<Field, Vec<String>>,
}
impl State {
    pub(crate) fn close(&mut self) {
        self.open = None;
        self.unfiltered = false;
    }

    pub(crate) fn remember(&mut self, field: Field, value: String) {
        if !matches!(
            field,
            Field::Regulation
                | Field::ReleaseRoot
                | Field::AssetProfile
                | Field::ImportFile
                | Field::Roster
                | Field::Levels
                | Field::Worker
                | Field::Scratch
                | Field::Replay
        ) {
            return;
        }
        let rows = self.recent.entry(field).or_default();
        rows.retain(|row| !row.eq_ignore_ascii_case(&value));
        rows.insert(0, value);
        rows.truncate(ROWS);
    }
}

impl Desktop {
    pub(crate) fn observe_search_select(&self, cx: &mut Context<Self>) {
        for &field in FIELDS {
            cx.subscribe(
                self.field(field),
                move |ui, _, event: &InputEvent, cx| match event {
                    InputEvent::Focus => {
                        ui.search_select.open = Some(field);
                        ui.search_select.unfiltered = false;
                        cx.notify();
                    }
                    InputEvent::Change if ui.search_select.open == Some(field) => {
                        ui.search_select.unfiltered = false;
                        cx.notify();
                    }
                    _ => {}
                },
            )
            .detach();
        }
    }

    fn select_candidate(
        &mut self,
        field: Field,
        candidate: &Candidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_select.close();
        if field == Field::HistorySearch && self.history.select(&candidate.value).is_ok() {
            cx.notify();
            return;
        }
        self.search_select.remember(field, candidate.value.clone());
        self.field(field).clone().update(cx, |input, cx| {
            input.set_value(candidate.value.clone(), window, cx)
        });
        cx.notify();
    }

    fn search_candidates(&self, field: Field, query: &str) -> Vec<Candidate> {
        let mut list: Vec<_> = self
            .search_select
            .recent
            .get(&field)
            .into_iter()
            .flatten()
            .filter(|path| Path::new(path).exists())
            .map(|path| Candidate::path(Path::new(path), Some("本次会话最近选择")))
            .collect();
        match field {
            Field::HistorySearch => list.extend(self.history.search_choices(query)),
            Field::Stage => list.extend(self.saves.stage_choices(query)),
            Field::OfficialStage => list.extend(self.official.replay_choices(query)),
            Field::PlayerUid | Field::RoomKey => {
                let owner = self
                    .service
                    .as_ref()
                    .filter(|s| !s.stopping)
                    .map(|s| s.id());
                list.extend(
                    self.saves
                        .player_choices(owner)
                        .map(|uid| Candidate::new(uid, format!("玩家 UID {uid}"))),
                );
            }
            Field::ReleaseRoot => {
                list.extend(
                    self.resources
                        .registry
                        .known_roots()
                        .chain(self.resources.scanned_root.as_deref())
                        .filter(|path| path.is_dir())
                        .take(64)
                        .map(|path| Candidate::path(path, Some("已知资源库"))),
                );
                let path = self.repo.join("data/resources");
                if path.is_dir() {
                    list.push(Candidate::path(&path, Some("项目资源库")));
                }
            }
            Field::PluginId => {
                // This is the set exposed by the desktop plugin operation, not all repository plugins.
                for (id, name) in [
                    ("frame-rate", "帧率"),
                    ("postprocess", "画面后处理"),
                    ("unity-log", "Unity 日志"),
                    ("battle", "战斗工具"),
                    ("maa", "MAA"),
                    ("stronghold-helper", "卫戍协议助手"),
                    ("friend-login-time", "好友登录时间"),
                ] {
                    if self
                        .repo
                        .join("tools/il2cpp-bridge/lua/builtin")
                        .join(id)
                        .join("main.lua")
                        .is_file()
                    {
                        list.push(Candidate::new(id, format!("{name} · {id}")));
                    }
                }
            }
            Field::Budget => {
                list.extend((1..=24).map(|n| Candidate::new(n.to_string(), format!("{n} 个候选"))))
            }
            Field::GamePort | Field::ManagePort => {
                let game = field == Field::GamePort;
                let default = if game { "18443" } else { "18444" };
                if let Some(service) = self.service.as_ref().filter(|s| !s.stopping) {
                    let port = if game {
                        service.game_port
                    } else {
                        service.manage_port
                    };
                    list.push(Candidate::new(
                        port.to_string(),
                        format!("当前本机服务 · {port}"),
                    ));
                }
                list.push(Candidate::new(default, format!("默认端口 · {default}")));
            }
            Field::Roster => {
                if let Some(path) = self.official_roster.as_deref().filter(|p| p.is_file()) {
                    list.push(Candidate::path(path, Some("本次导入的官服干员")));
                }
            }
            Field::Replay => {
                if let Some(path) = self.official_replay.as_deref().filter(|p| p.is_file()) {
                    list.push(Candidate::path(path, Some("本次导入的官服录像")));
                }
            }
            Field::ImportFile => {
                let path = self.repo.join("run/native-gpui/official/syncData.json");
                if path.is_file() {
                    list.push(Candidate::path(&path, Some("最近的官服快照")));
                }
            }
            _ => {}
        }
        list
    }

    /// A field stays editable even when its current input is not in the list.
    pub(crate) fn render_search_select(
        &self,
        title: &'static str,
        field: Field,
        browse: Option<(&'static str, bool)>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !FIELDS.contains(&field) {
            return None;
        }
        let open = self.search_select.open == Some(field);
        let palette = self.appearance.palette();
        let controls = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(156.))
                    .child(Input::new(self.field(field)).w_full().cleanable(true)),
            )
            .child(
                Button::new(("search-select-toggle", field as usize))
                    .label(if open { "收起候选" } else { "候选 ▾" })
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        let show = ui.search_select.open != Some(field);
                        ui.search_select.unfiltered = show;
                        ui.search_select.open = if !show { None } else { Some(field) };
                        cx.notify();
                    })),
            )
            .when_some(browse, |row, (id, dirs)| {
                row.child(button(id, "浏览…", false, true).on_click(
                    cx.listener(move |ui, _, window, cx| ui.choose(field, dirs, window, cx)),
                ))
            });
        let mut row = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_sm().text_color(palette.muted).child(title))
            .child(controls);
        if !open {
            return Some(row);
        }
        let query = if self.search_select.unfiltered {
            String::new()
        } else {
            self.value(field, cx)
        };
        let (rows, count) = filtered(&query, self.search_candidates(field, &query));
        let note = if count == 0 {
            if query.is_empty() {
                "暂无可选项；可直接输入。".into()
            } else {
                "没有匹配项；可继续输入或使用当前值。".into()
            }
        } else if count > ROWS {
            format!("显示前 {ROWS} 项 · 继续输入以缩小范围")
        } else {
            "点选，或用 Tab 和 Enter 选择".into()
        };
        row = row.child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .gap_1()
                .p_2()
                .rounded_md()
                .bg(palette.surface)
                .children(rows.into_iter().enumerate().map(|(i, candidate)| {
                    let label = candidate.label.clone();
                    Button::new(("search-select-candidate", (field as usize) * ROWS + i))
                        .w_full()
                        .justify_start()
                        .ghost()
                        .child(div().w_full().truncate().child(label))
                        .on_click(cx.listener(move |ui, _, window, cx| {
                            ui.select_candidate(field, &candidate, window, cx);
                        }))
                }))
                .child(div().text_xs().text_color(palette.muted).child(note)),
        );
        Some(
            div().w_full().child(
                row.id(("search-select", field as usize))
                    .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                        if ui.search_select.open == Some(field) {
                            ui.search_select.close();
                            cx.notify();
                        }
                    }))
                    .on_key_down(cx.listener(move |ui, event: &KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape" && ui.search_select.open == Some(field) {
                            ui.search_select.close();
                            cx.stop_propagation();
                            cx.notify();
                        }
                    })),
            ),
        )
    }
}
