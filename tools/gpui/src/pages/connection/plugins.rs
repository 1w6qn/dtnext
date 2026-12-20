mod preview;
mod recovery;
mod workshop;

use std::time::Duration;

use anyhow::{Context as _, Result};
use gpui::{
    Context, Div, FontWeight, ParentElement, SharedString, Styled, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable, IconName, Selectable, Sizable,
    button::{Button, ButtonVariants},
};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Desktop,
    appearance::Palette,
    backend,
    reports::Report,
    tasks::TaskCommand,
    window::{bounded_results, button, page_tabs},
};

#[derive(Default)]
pub(super) struct PluginPage {
    selected: Option<String>,
    view: Option<PluginView>,
    workshop_error: Option<String>,
    review_recovery: bool,
}

#[derive(Deserialize)]
struct PluginView {
    #[serde(default)]
    schema_version: Option<u64>,
    path: String,
    running: bool,
    revision: String,
    rows: Vec<PluginRow>,
    change: String,
    recovery: Option<recovery::Preset>,
    undo: Option<recovery::Undo>,
}

enum PluginChange {
    Setting(String, String, Value, String),
    Recovery(recovery::Mode, Vec<String>, String),
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Section {
    General,
    Battle,
    Diagnostics,
}

const SECTIONS: [(Section, &str, &str); 3] = [
    (Section::General, "plugin-general", "显示与辅助"),
    (Section::Battle, "plugin-battle", "战斗"),
    (Section::Diagnostics, "plugin-diagnostics", "连接与诊断"),
];

#[derive(Deserialize)]
struct PluginRow {
    id: String,
    label: String,
    section: Section,
    fields: Vec<PluginField>,
    explanation: String,
}

impl PluginRow {
    fn enabled(&self) -> bool {
        self.fields
            .iter()
            .find(|field| field.key == "enabled")
            .and_then(|field| field.value.as_bool())
            == Some(true)
    }

    fn needs_battle(&self, battle_enabled: bool) -> bool {
        self.section == Section::Battle && self.id != "battle" && !battle_enabled
    }

    fn status(&self, battle_enabled: bool, p: Palette) -> Div {
        let (label, bg, text) = if !self.enabled() {
            ("已停用", p.panel, p.muted)
        } else if self.needs_battle(battle_enabled) {
            ("等待启用战斗辅助", p.tertiary_container, p.on_tertiary_container)
        } else {
            ("已启用", p.secondary_container, p.on_secondary_container)
        };
        div().rounded_full().px_2().py_1().text_xs().bg(bg).text_color(text).child(label)
    }
}

#[derive(Deserialize)]
struct PluginField {
    key: String,
    label: Option<String>,
    value: Value,
    rule: Rule,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Rule {
    Bool {
        default: bool,
    },
    Int {
        default: i64,
        min: i64,
        max: i64,
        step: i64,
    },
    Enum {
        default: String,
        values: Vec<String>,
    },
}

fn choice_label(choice: &str) -> &str {
    match choice {
        "error" => "仅错误",
        "warning" => "警告与错误",
        "info" => "全部日志",
        "yyyy-MM-dd" => "年-月-日",
        "MM-dd" => "月-日",
        "compact" => "紧凑",
        "normal" => "标准",
        "relaxed" => "宽松",
        "left" => "左",
        "right" => "右",
        "center" => "居中",
        "left-below" => "下方靠左",
        "right-below" => "下方靠右",
        "right-top" => "右上",
        "left-top" => "左上",
        "right-middle" => "右中",
        "left-middle" => "左中",
        other => other,
    }
}

impl Desktop {
    pub(crate) fn read_plugin_settings(&mut self, cx: &mut Context<Self>) {
        if self.game_directory(cx).is_some() {
            self.plugin_task(None, cx);
        }
    }

    fn plugin_task(
        &mut self,
        change: Option<PluginChange>,
        cx: &mut Context<Self>,
    ) {
        if self.tasks.busy() {
            return;
        }
        let result = (|| -> Result<TaskCommand> {
            let path = self.game_directory(cx).context("请先选择游戏安装")?;
            let mut cmd = backend::desktop_job(&self.repo, "client-plugins")?;
            cmd.args(["-GameDir", &path]);
            let report = Report::OnSuccess(Self::apply_plugin_view);
            let dir = backend::report_dir(&self.repo, "client-plugins")?;
            if let Some(change) = change {
                let backup =
                    backend::subdirs(&self.repo, &["run", "native-gpui", "plugin-backups"])?;
                let (value, revision) = match change {
                    PluginChange::Setting(id, key, value, revision) => {
                        cmd.args(["-PluginId", &id, "-Key", &key]);
                        (value.to_string(), revision)
                    }
                    PluginChange::Recovery(mode, ids, revision) => {
                        cmd.args(["-Recovery", mode.argument()]);
                        (serde_json::to_string(&ids)?, revision)
                    }
                };
                cmd.args([
                    "-ValueJson",
                    &value,
                    "-Revision",
                    &revision,
                    "-BackupDir",
                    &crate::path_text(&backup),
                ]);
                Ok(TaskCommand::mutation(cmd, dir).with_report(report))
            } else {
                Ok(TaskCommand::json(cmd, dir, report).with_read_timeout(Duration::from_secs(25)))
            }
        })();
        self.start_task(result, cx);
    }

    fn apply_plugin_view(&mut self, data: &Value) -> Result<Vec<String>> {
        let view: PluginView = serde_json::from_value(data.clone())?;
        let lines = if view.change.is_empty() {
            vec![format!("已读取 {} 个内置插件及模块。", view.rows.len())]
        } else {
            vec![view.change.clone()]
        };
        let page = &mut self.launch.plugins;
        if !view
            .rows
            .iter()
            .any(|row| page.selected.as_ref() == Some(&row.id))
        {
            page.selected = view.rows.first().map(|row| row.id.clone());
        }
        page.review_recovery = false;
        page.view = Some(view);
        Ok(lines)
    }

    pub(crate) fn render_plugin_settings(&self, cx: &mut Context<Self>) -> Div {
        let page = &self.launch.plugins;
        let path = self.game_directory(cx);
        let p = self.appearance.palette();
        let workshop = button("plugin-offline-workshop", "技能工坊 · 离线", false, true).on_click(
            cx.listener(|ui, _, _, cx| {
                let error = match workshop::prepare(&ui.repo) {
                    Ok(index) => {
                        cx.open_with_system(&index);
                        None
                    }
                    Err(e) => Some(format!("技能工坊未打开，可检查本地目录写入权限：{e:#}")),
                };
                ui.launch.plugins.workshop_error = error;
                cx.notify();
            }),
        );
        let mut body = div().min_w_0().flex().flex_col().gap_3();
        if let Some(error) = &page.workshop_error {
            body = body.child(div().text_sm().text_color(p.warning).child(error.clone()));
        }
        let Some(path) = path else {
            return body
                .child(
                    div().text_sm().text_color(p.muted).child(
                        "选择游戏安装后即可查看插件配置。技能工坊可直接离线试放，不连接游戏。",
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            button("plugin-game-settings", "选择游戏安装", true, true)
                                .on_click(cx.listener(|ui, _, _, cx| ui.open_game_settings(cx))),
                        )
                        .child(workshop),
                );
        };
        let can_read = !self.tasks.busy();
        let view = page
            .view
            .as_ref()
            .filter(|v| path.eq_ignore_ascii_case(&v.path));
        let running = view.is_some_and(|view| view.running);
        let hint = if running {
            "游戏正在运行，仅可查看。退出游戏后刷新即可修改。"
        } else if view.is_some() {
            "更改自动保存，下次启动游戏时生效。"
        } else {
            "读取所选游戏安装的插件配置。"
        };
        body = body.child(
            div()
                .flex()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(if running { p.warning } else { p.muted })
                        .child(hint),
                )
                .child(
                    div().flex().flex_wrap().gap_2().child(workshop).child(
                        button(
                            "refresh-client-plugins",
                            if view.is_some() {
                                "刷新"
                            } else {
                                "读取配置"
                            },
                            false,
                            can_read,
                        )
                        .on_click(cx.listener(|ui, _, _, cx| ui.read_plugin_settings(cx))),
                    ),
                ),
        );
        let Some(view) = view else { return body };
        body = body.when(!view.change.is_empty(), |d| {
            d.child(
                div()
                    .text_sm()
                    .text_color(p.good)
                    .child(view.change.clone()),
            )
        });
        let input = self.value(crate::Field::GameDir, cx);
        let mut mismatch = false;
        if let Some(super::Inspection::Found(client)) = self.launch.inspection(&input) {
            mismatch = client.bridge_version_mismatch;
            if !client.bridge_compatibility.is_empty() {
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(if mismatch { p.warning } else { p.muted })
                        .child(client.bridge_compatibility.clone()),
                );
            }
        }
        if let Some(safety) = recovery::controls(page, view, can_read && !running, mismatch, p, cx) {
            body = body.child(safety);
        }
        let Some(row) = view
            .rows
            .iter()
            .find(|row| page.selected.as_ref() == Some(&row.id))
        else {
            return body.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("当前安装没有可显示的内置插件。"),
            );
        };
        let battle_enabled = view
            .rows
            .iter()
            .find(|row| row.id == "battle")
            .is_some_and(PluginRow::enabled);
        let section = row.section;
        let tabs = SECTIONS.into_iter().filter_map(|(section, id, title)| {
            let count = view
                .rows
                .iter()
                .filter(|row| row.section == section)
                .count();
            (count > 0).then(|| (section, id, format!("{title}（{count}）")))
        });
        let nav = page_tabs(tabs, section, true, cx, move |ui, next, cx| {
            if next != section {
                let page = &mut ui.launch.plugins;
                page.selected = page
                    .view
                    .as_ref()
                    .and_then(|v| v.rows.iter().find(|r| r.section == next))
                    .map(|r| r.id.clone());
                cx.notify();
            }
        });
        let mut list = div().flex().flex_col().gap_1().rounded(px(20.)).overflow_hidden();
        for item in view.rows.iter().filter(|item| item.section == section) {
            let selected = item.id == row.id;
            let id = item.id.clone();
            list = list.child(
                Button::new(SharedString::from(format!("plugin-select-{id}")))
                    .ghost()
                    .selected(selected)
                    .w_full()
                    .h_auto()
                    .justify_start()
                    .px_3()
                    .py_2()
                    .rounded(px(6.))
                    .bg(if selected { p.selected } else { p.surface })
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(div().text_sm().text_color(p.text)
                                .when(selected, |title| title.font_weight(FontWeight::SEMIBOLD))
                                .child(item.label.clone()))
                            .child(item.status(battle_enabled, p)),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.launch.plugins.selected = Some(id.clone());
                        cx.notify();
                    })),
            );
        }
        let mut detail = div()
            .min_w_0()
            .flex_grow()
            .flex_basis(px(365.))
            .flex()
            .flex_col()
            .gap_2()
            .bg(p.surface)
            .p_4()
            .rounded(px(20.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(row.label.clone()),
                    )
                    .child(row.status(battle_enabled, p)),
            );
        detail = detail.child(preview::disclosure(view, row, p));
        if row.needs_battle(battle_enabled) {
            detail = detail.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.muted)
                            .child("此模块随「战斗辅助」启用。"),
                    )
                    .child(
                        button("plugin-select-battle-parent", "查看战斗辅助", false, true)
                            .small()
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.launch.plugins.selected = Some("battle".into());
                                cx.notify();
                            })),
                    ),
            );
        }
        if row.explanation.is_empty() {
            let fields = row
                .fields
                .iter()
                .filter(|field| field.key == "enabled")
                .chain(row.fields.iter().filter(|field| field.key != "enabled"));
            for field in fields {
                detail = detail.child(self.render_plugin_field(
                    view,
                    row,
                    field,
                    can_read && !running && !mismatch,
                    cx,
                ));
                if field.key == "enabled" {
                    if let Some(sample) = preview::sample(view, row, p) {
                        detail = detail.child(sample);
                    }
                }
            }
        } else {
            detail = detail.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(row.explanation.clone()),
            );
        }
        body.child(nav).child(
            div()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .min_w_0()
                        .flex_basis(px(190.))
                        .flex_grow()
                        .child(bounded_results(("plugin-modules", section as usize), list)),
                )
                .child(detail),
        )
    }

    fn render_plugin_field(
        &self,
        view: &PluginView,
        row: &PluginRow,
        field: &PluginField,
        can_edit: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let label = field
            .label
            .as_deref()
            .unwrap_or("下次启动时启用")
            .to_owned();
        let p = self.appearance.palette();
        let mut controls = div().min_w_0().flex().items_center().flex_wrap().gap_1();
        let action =
            |name: &str, label: &str, desired: Value, enabled: bool, cx: &mut Context<Self>| {
                let id = row.id.clone();
                let key = field.key.clone();
                let revision = view.revision.clone();
                let path = view.path.clone();
                Button::new(SharedString::from(format!(
                    "plugin-option-{id}-{key}-{name}"
                )))
                .label(label.to_owned())
                .small()
                .rounded_full()
                .disabled(!can_edit || !enabled)
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if ui
                        .game_directory(cx)
                        .is_some_and(|dir| dir.eq_ignore_ascii_case(&path))
                    {
                        ui.plugin_task(
                            Some(PluginChange::Setting(
                                id.clone(),
                                key.clone(),
                                desired.clone(),
                                revision.clone(),
                            )),
                            cx,
                        );
                    }
                }))
            };
        let choice =
            |name: &str, label: &str, desired: Value, selected: bool, cx: &mut Context<Self>| {
                crate::window::choice(action(name, label, desired, !selected, cx), selected, cx)
                    .selected(selected)
                    .when(selected, |b| b.icon(IconName::Check))
            };
        match &field.rule {
            Rule::Bool { default } => {
                let current = field.value.as_bool().unwrap_or(*default);
                let (on, off) = if field.key == "enabled" {
                    ("启用", "停用")
                } else {
                    ("是", "否")
                };
                controls = controls
                    .child(choice("on", on, Value::Bool(true), current, cx))
                    .child(choice("off", off, Value::Bool(false), !current, cx));
            }
            Rule::Int {
                default,
                min,
                max,
                step,
            } => {
                let current = field.value.as_i64().unwrap_or(*default);
                if *step > 0 {
                    let prev = current.saturating_sub(*step).max(*min);
                    let next = current.saturating_add(*step).min(*max);
                    controls = controls
                        .child(action("minus", "−", prev.into(), prev != current, cx))
                        .child(
                            div()
                                .min_w(px(32.))
                                .text_center()
                                .text_sm()
                                .child(current.to_string()),
                        )
                        .child(action("plus", "+", next.into(), next != current, cx))
                        .child(action(
                            "default",
                            &format!("默认 {default}"),
                            (*default).into(),
                            *default != current,
                            cx,
                        ));
                }
            }
            Rule::Enum { default, values } => {
                let current = field.value.as_str().unwrap_or(default);
                for value in values {
                    controls = controls.child(choice(
                        value,
                        choice_label(value),
                        value.clone().into(),
                        value == current,
                        cx,
                    ));
                }
            }
        }
        if let Some(undo) = &view.undo {
            if undo.id == row.id && undo.key == field.key && undo.value != field.value {
                controls = controls.child(action("undo", "撤销本次", undo.value.clone(), true, cx));
            }
        }
        div()
            .min_w_0()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_2()
            .p_3()
            .rounded(px(12.))
            .bg(p.panel)
            .child(div().text_sm().child(label))
            .child(controls)
    }
}
