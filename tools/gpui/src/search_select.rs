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

use crate::{Desktop, Field, game_ui::glyph, path_text, window::button};

const ROWS: usize = 8;

const FIELDS: &[Field] = &[
    Field::GamePort,
    Field::ManagePort,
    Field::Regulation,
    Field::ReleaseRoot,
    Field::AssetProfile,
    Field::HistorySearch,
    Field::PlayerUid,
    Field::ImportFile,
    Field::RoomKey,
    Field::Stage,
    Field::OfficialStage,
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

pub(crate) struct SearchQuery(Vec<String>);

impl SearchQuery {
    pub(crate) fn new(query: &str) -> Self {
        Self(query.split_whitespace().map(str::to_lowercase).collect())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn matches(&self, value: &str, label: &str) -> bool {
        self.is_empty() || self.matches_lowercase(&value.to_lowercase(), &label.to_lowercase())
    }

    fn matches_lowercase(&self, value: &str, label: &str) -> bool {
        self.0.iter().all(|token| value.contains(token) || label.contains(token))
    }
}

fn filtered(query: &str, candidates: Vec<Candidate>) -> (Vec<Candidate>, usize) {
    let terms = SearchQuery::new(query);
    let query = query.trim().to_lowercase();
    let mut seen = BTreeSet::new();
    let mut groups = [Vec::new(), Vec::new(), Vec::new()];
    for row in candidates {
        let rank = if terms.is_empty() {
            0
        } else {
            let value = row.value.to_lowercase();
            let label = row.label.to_lowercase();
            if !terms.matches_lowercase(&value, &label) {
                continue;
            }
            if value == query || label == query {
                0
            } else if value.starts_with(&query) || label.starts_with(&query) {
                1
            } else {
                2
            }
        };
        if seen.insert(row.value.clone()) && groups[rank].len() < ROWS {
            groups[rank].push(row);
        }
    }
    let rows = groups.into_iter().flatten().take(ROWS).collect();
    (rows, seen.len())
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
                    InputEvent::Focus if field != Field::HistorySearch => {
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
        if field == Field::HistorySearch {
            if !self.tasks.busy() {
                let query = self.value(Field::HistorySearch, cx);
                if let Err(error) = self.history.select_candidate(&candidate.value, Some(&query)) {
                    self.tasks.reject(self.page, format!("{error:#}"));
                }
            }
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
                    .min_w(px(120.))
                    .max_w_full()
                    .child(Input::new(self.field(field)).w_full().cleanable(true)),
            )
            .child(
                Button::new(("search-select-toggle", field as usize))
                    .ghost()
                    .rounded_full()
                    .px_3()
                    .bg(if open { palette.selected } else { palette.surface })
                    .child(div().text_sm().text_color(palette.accent).child(if open { "收起" } else { "候选" }))
                    .child(glyph(if open { "icons/close.svg" } else { "icons/chevron-down.svg" }, palette.accent, 16.))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        let show = ui.search_select.open != Some(field);
                        ui.search_select.unfiltered = show && field != Field::HistorySearch;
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
            .gap_2()
            .child(div().text_sm().text_color(if open { palette.accent } else { palette.muted }).child(title))
            .child(controls);
        if !open {
            return Some(row);
        }
        let value = self.value(field, cx);
        let query = if self.search_select.unfiltered { "" } else { value.as_str() };
        let (rows, count) = filtered(query, self.search_candidates(field, query));
        let note = if count == 0 {
            if query.is_empty() {
                "暂无候选，可直接输入。".into()
            } else {
                "没有匹配项，可继续输入或使用当前值。".into()
            }
        } else if count > ROWS {
            format!("共 {count} 项，显示前 {ROWS} 项 · 继续输入以缩小范围")
        } else {
            format!("{count} 项 · 点选，或用 Tab 和 Enter 选择")
        };
        row = row.child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .gap_1()
                .p_2()
                .rounded(px(20.))
                .bg(palette.surface)
                .children(rows.into_iter().enumerate().map(|(i, candidate)| {
                    let label = candidate.label.clone();
                    let current = field != Field::HistorySearch && candidate.value == value;
                    Button::new(("search-select-candidate", (field as usize) * ROWS + i))
                        .w_full()
                        .min_w_0()
                        .h(px(38.))
                        .rounded(px(14.))
                        .px_3()
                        .justify_start()
                        .ghost()
                        .tooltip(label.clone())
                        .when(current, |item| item.bg(palette.selected))
                        .child(div().size(px(18.)).flex_none().when(current, |mark| {
                            mark.child(glyph("icons/check.svg", palette.accent, 18.))
                        }))
                        .child(div().min_w_0().truncate().text_sm().text_color(palette.text).child(label))
                        .on_click(cx.listener(move |ui, _, window, cx| {
                            ui.select_candidate(field, &candidate, window, cx);
                        }))
                }))
                .child(div().px_3().py_1().text_xs().text_color(palette.muted).child(note)),
        );
        Some(
            div().w_full().child(
                row.id(("search-select", field as usize))
                    .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(move |ui, _, _, cx| {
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
