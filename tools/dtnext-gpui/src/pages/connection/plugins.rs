use std::time::Duration;

use anyhow::{Context as _, Result};
use gpui::{Context, Div, ParentElement, SharedString, Styled, div, prelude::FluentBuilder};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
};
use serde::Deserialize;
use serde_json::Value;

use crate::{Desktop, backend, reports::Report, tasks::TaskCommand, window::button};

#[derive(Default)]
pub(super) struct PluginPage {
    open: bool,
    selected: Option<usize>,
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
    fields: Vec<PluginField>,
    explanation: String,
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
        if let Some(index) = page.selected {
            let selected_id = page
                .view
                .as_ref()
                .and_then(|previous| previous.rows.get(index))
                .map(|row| row.id.as_str());
            page.selected = view
                .rows
                .iter()
                .position(|row| selected_id == Some(row.id.as_str()));
        }
        page.view = Some(view);
        Ok(lines)
    }

    pub(crate) fn render_plugin_settings(&self, cx: &mut Context<Self>) -> Div {
        let page = &self.launch.plugins;
        let path = self.game_directory(cx);
        let can_read = path.is_some() && !self.tasks.busy();
        let p = self.appearance.palette();
        let action = if page.open {
            "收起插件管理"
        } else {
            "管理内置插件"
        };
        let mut body = div().flex().flex_col().gap_2().child(
            div().flex().child(
                button(
                    "client-plugin-panel",
                    action,
                    false,
                    page.open || path.is_some(),
                )
                .on_click(cx.listener(|ui, _, _, cx| {
                    let opening = !ui.launch.plugins.open;
                    ui.launch.plugins.open = opening;
                    if opening {
                        ui.plugin_task(None, cx);
                    }
                    cx.notify();
                })),
            ),
        );
        if !page.open {
            return body;
        }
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
                        .child("这里显示下次启动时使用的配置，不代表游戏中正在运行。"),
                )
                .child(
                    button("refresh-client-plugins", "刷新", false, can_read)
                        .on_click(cx.listener(|ui, _, _, cx| ui.plugin_task(None, cx))),
                ),
        );
        let Some(view) = page.view.as_ref().filter(|v| {
            path.as_deref()
                .is_some_and(|path| path.eq_ignore_ascii_case(&v.path))
        }) else {
            return body.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("尚未读取当前游戏的插件配置。"),
            );
        };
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
        let mut tabs = div().flex().flex_wrap().gap_2();
        for (index, row) in view.rows.iter().enumerate() {
            let enabled = row
                .fields
                .iter()
                .find(|f| f.key == "enabled")
                .and_then(|field| field.value.as_bool());
            let selected = page.selected == Some(index);
            let mark = if enabled == Some(true) { "●" } else { "○" };
            tabs = tabs.child(
                plugin_button(
                    format!("client-plugin-{}", row.id),
                    format!("{mark} {}", row.label),
                    selected,
                    true,
                )
                .on_click(cx.listener(move |ui, _, _, cx| {
                    let page = &mut ui.launch.plugins;
                    page.selected = (page.selected != Some(index)).then_some(index);
                    cx.notify();
                })),
            );
        }
        body = body.child(tabs);
        if let Some(row) = page.selected.and_then(|index| view.rows.get(index)) {
            let fields = row.fields.iter().collect::<Vec<_>>();
            let mut inner = div()
                .flex()
                .flex_col()
                .gap_2()
                .bg(p.selected)
                .p_3()
                .rounded_md()
                .child(div().child(row.label.clone()));
            if matches!(
                row.id.as_str(),
                "enemy-hp"
                    | "enemy-inspector"
                    | "battle-camera"
                    | "battle-stats"
                    | "battle-buffs"
                    | "battle-timeline"
            ) {
                inner = inner.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("此模块还需要启用「战斗辅助」。"),
                );
            }
            if row.explanation.is_empty() {
                for field in fields {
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
