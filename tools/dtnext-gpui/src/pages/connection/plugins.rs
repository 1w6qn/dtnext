use std::time::Duration;

use anyhow::{Context as _, Result};
use gpui::{Context, Div, ParentElement, SharedString, Styled, div, prelude::FluentBuilder};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Desktop, backend,
    reports::Report,
    tasks::TaskCommand,
    window::{button, secondary_menu},
};

#[derive(Default)]
pub(super) struct PluginPage {
    selected: Option<String>,
    view: Option<PluginView>,
}

#[derive(Deserialize)]
struct PluginView {
    path: String,
    running: bool,
    revision: String,
    rows: Vec<PluginRow>,
    change: String,
}

#[derive(Deserialize)]
struct PluginRow {
    id: String,
    label: String,
    section: String,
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

    fn status(&self, battle_enabled: bool) -> &'static str {
        if !self.enabled() {
            "已停用"
        } else if self.section == "battle" && self.id != "battle" && !battle_enabled {
            "等待启用战斗辅助"
        } else {
            "已启用"
        }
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
        change: Option<(String, String, Value, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.tasks.busy() {
            return;
        }
        let result = (|| -> Result<TaskCommand> {
            let path = self.game_directory(cx).context("请先选择游戏安装")?;
            let mut cmd = backend::desktop_script(&self.repo, "gpui/client-plugins.ps1")?;
            cmd.args(["-GameDir", &path]);
            let report = Report::OnSuccess(Self::apply_plugin_view);
            let dir = backend::report_dir(&self.repo, "client-plugins")?;
            if let Some((id, key, value, revision)) = change {
                let backup =
                    backend::subdirs(&self.repo, &["run", "native-gpui", "plugin-backups"])?;
                cmd.args([
                    "-PluginId",
                    &id,
                    "-Key",
                    &key,
                    "-ValueJson",
                    &value.to_string(),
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
            page.selected = None;
        }
        page.view = Some(view);
        Ok(lines)
    }

    pub(crate) fn render_plugin_settings(&self, cx: &mut Context<Self>) -> Div {
        let page = &self.launch.plugins;
        let path = self.game_directory(cx);
        let p = self.appearance.palette();
        let mut body = div().flex().flex_col().gap_2();
        let Some(path) = path else {
            return body.child(
                div().flex().child(
                    button("plugin-game-settings", "选择游戏安装", true, true)
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_game_settings(cx))),
                ),
            );
        };
        let can_read = !self.tasks.busy();
        let view = page
            .view
            .as_ref()
            .filter(|v| path.eq_ignore_ascii_case(&v.path));
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("下次启动游戏时使用的插件配置"),
                )
                .child(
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
        );
        let Some(view) = view else { return body };
        let can_edit = can_read && !view.running;
        body = body
            .when(view.running, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("游戏正在运行。退出后点刷新，即可修改。"),
                )
            })
            .when(!view.change.is_empty(), |d| {
                d.child(div().text_sm().child(view.change.clone()))
            });
        let battle_enabled = view
            .rows
            .iter()
            .find(|row| row.id == "battle")
            .is_some_and(PluginRow::enabled);
        let mut menus = div().flex().flex_wrap().gap_2();
        for (section, menu_id, title) in [
            ("general", "plugin-general", "显示与辅助"),
            ("battle", "plugin-battle", "战斗"),
            ("diagnostics", "plugin-diagnostics", "连接与诊断"),
        ] {
            let choices: Vec<_> = view
                .rows
                .iter()
                .filter(|row| row.section == section)
                .map(|row| {
                    (
                        row.id.clone(),
                        format!("{} · {}", row.label, row.status(battle_enabled)),
                        true,
                    )
                })
                .collect();
            if !choices.is_empty() {
                menus = menus.child(secondary_menu(
                    menu_id,
                    format!("{title} ▾"),
                    choices,
                    page.selected.clone(),
                    cx,
                    |ui, id, _, _| ui.launch.plugins.selected = Some(id),
                ));
            }
        }
        body = body.child(menus);
        if let Some(row) = view
            .rows
            .iter()
            .find(|row| page.selected.as_ref() == Some(&row.id))
        {
            let mut inner = div()
                .flex()
                .flex_col()
                .gap_2()
                .bg(p.selected)
                .p_3()
                .rounded_md()
                .child(div().child(format!("{} · {}", row.label, row.status(battle_enabled))));
            if row.section == "battle" && row.id != "battle" && !battle_enabled {
                inner = inner.child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(p.muted)
                                .child("此模块随「战斗辅助」启用。"),
                        )
                        .child(
                            button("plugin-select-battle", "查看战斗辅助", false, true).on_click(
                                cx.listener(|ui, _, _, cx| {
                                    ui.launch.plugins.selected = Some("battle".into());
                                    cx.notify();
                                }),
                            ),
                        ),
                );
            }
            if row.explanation.is_empty() {
                for field in &row.fields {
                    inner = inner.child(self.render_plugin_field(view, row, field, can_edit, cx));
                }
            } else {
                inner = inner.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(row.explanation.clone()),
                );
            }
            body = body.child(inner);
        }
        body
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
        let mut ui = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(div().text_sm().child(label));
        let action =
            |name: &str, label: &str, desired: Value, active: bool, cx: &mut Context<Self>| {
                let id = row.id.clone();
                let key = field.key.clone();
                let revision = view.revision.clone();
                let path = view.path.clone();
                plugin_button(
                    format!("plugin-option-{id}-{key}-{name}"),
                    label.to_owned(),
                    active,
                    can_edit && !active,
                )
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if ui
                        .game_directory(cx)
                        .is_some_and(|dir| dir.eq_ignore_ascii_case(&path))
                    {
                        ui.plugin_task(
                            Some((id.clone(), key.clone(), desired.clone(), revision.clone())),
                            cx,
                        );
                    }
                }))
            };
        match &field.rule {
            Rule::Bool { default } => {
                let current = field.value.as_bool().unwrap_or(*default);
                ui = ui
                    .child(action("on", "启用", Value::Bool(true), current, cx))
                    .child(action("off", "停用", Value::Bool(false), !current, cx));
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
                    ui = ui
                        .child(action("minus", "−", prev.into(), prev == current, cx))
                        .child(div().text_sm().child(current.to_string()))
                        .child(action("plus", "+", next.into(), next == current, cx))
                        .child(action(
                            "default",
                            "默认值",
                            (*default).into(),
                            *default == current,
                            cx,
                        ));
                }
            }
            Rule::Enum { default, values } => {
                let current = field.value.as_str().unwrap_or(default);
                for value in values {
                    ui = ui.child(action(
                        value,
                        choice_label(value),
                        value.clone().into(),
                        value == current,
                        cx,
                    ));
                }
            }
        }
        ui
    }
}

fn plugin_button(id: String, title: String, primary: bool, enabled: bool) -> Button {
    let button = Button::new(SharedString::from(id))
        .label(title)
        .disabled(!enabled);
    if primary { button.primary() } else { button }
}
