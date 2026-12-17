//! Review exactly which optional modules will change before applying the
//! validated offline preset. No game, service or account operation is started.
use super::*;

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Mode {
    Pause,
    Restore,
}

impl Mode {
    pub(super) fn argument(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::Restore => "restore",
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Preset {
    mode: Mode,
    ids: Vec<String>,
}

#[derive(Deserialize)]
pub(super) struct Undo {
    pub(super) id: String,
    pub(super) key: String,
    pub(super) value: Value,
}

pub(super) fn controls(
    page: &PluginPage,
    view: &PluginView,
    writable: bool,
    mismatch: bool,
    p: Palette,
    cx: &mut Context<Desktop>,
) -> Option<Div> {
    let preset = view.recovery.as_ref()?;
    let mode = preset.mode;
    let pause = mode == Mode::Pause;
    let can_apply = writable && (pause || !mismatch);
    let names = preset
        .ids
        .iter()
        .map(|id| {
            view.rows
                .iter()
                .find(|row| {
                    row.id == *id && row.explanation.is_empty() && row.enabled() == pause
                })
                .map(|row| row.label.as_str())
        })
        .collect::<Option<Vec<_>>>()?;
    if names.is_empty() {
        return None;
    }

    let mut bar = div().flex().min_w_0().flex_wrap().gap_2().items_center();
    if !page.review_recovery {
        let title = if pause { "安全模式" } else { "恢复暂停项" };
        let hint = if pause {
            "游戏启动失败？可离线停用可选模块。"
        } else if mismatch {
            "版本不匹配，暂不恢复。"
        } else {
            "安全模式下仅恢复上次暂停的开关。"
        };
        bar = bar
            .child(
                button("plugins-safety-review", title, false, can_apply)
                    .small()
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.launch.plugins.review_recovery = true;
                        cx.notify();
                    })),
            )
            .child(div().text_xs().text_color(p.muted).child(hint));
        return Some(bar);
    }
    let ids = preset.ids.clone();
    let path = view.path.clone();
    let revision = view.revision.clone();
    let action = if pause { "停用" } else { "恢复" };
    let summary = format!(
        "将{action}：{}。保留战斗子项偏好、登录连接与诊断设置；不启动游戏。",
        names.join("、")
    );
    bar = bar
        .child(div().text_sm().text_color(p.warning).child(summary))
        .child(
            button(
                "plugins-safety-apply",
                format!("确认{action}"),
                false,
                can_apply,
            )
            .small()
            .on_click(cx.listener(move |ui, _, _, cx| {
                if !ui.launch.plugins.review_recovery
                    || !ui.game_directory(cx).is_some_and(|dir| dir.eq_ignore_ascii_case(&path))
                    || !ui.launch.plugins.view.as_ref().is_some_and(|v| {
                        v.revision == revision && v.recovery.as_ref().is_some_and(|preset| {
                            preset.mode == mode && preset.ids == ids
                        })
                    })
                {
                    return;
                }
                ui.launch.plugins.review_recovery = false;
                ui.plugin_task(
                    Some(PluginChange::Recovery(mode, ids.clone(), revision.clone())),
                    cx,
                );
            })),
        )
        .child(
            button("plugins-safety-cancel", "取消", false, true)
                .small()
                .on_click(cx.listener(|ui, _, _, cx| {
                    ui.launch.plugins.review_recovery = false;
                    cx.notify();
                })),
        );
    Some(bar)
}
