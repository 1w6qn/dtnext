use std::{
    fs,
    io::Write,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{
    Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder,
};
use gpui_component::Disableable;

use super::Inspection;
use crate::{
    Desktop, Field, Page,
    window::{button, card},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    #[default]
    Connections,
    Install,
    Appearance,
    Maintenance,
}

const GAME_DIRECTORY: &str = "game-directory.json";

pub(crate) fn preferred_game_directory(repo: &Path) -> String {
    let override_path = crate::launch_value("GAMEDIR");
    if !override_path.is_empty() {
        return override_path;
    }
    repo.join("run/native-gpui").join(GAME_DIRECTORY)
        .canonicalize()
        .ok()
        .filter(|path| path.is_file() && path.starts_with(repo))
        .and_then(|path| crate::backend::read_json(&path, 16 * 1024).ok())
        .and_then(|value| value["path"].as_str().map(str::to_owned))
        .filter(|path| path.len() <= 4096 && !path.trim().is_empty())
        .unwrap_or_default()
}

pub(super) fn save_game_directory(repo: &Path, selection: Option<&str>) -> anyhow::Result<()> {
    let path = selection.map(crate::backend::local).transpose()?;
    if let Some(path) = &path {
        anyhow::ensure!(path.is_dir(), "必须选择游戏目录");
    }
    let base = crate::backend::subdirs(repo, &["run", "native-gpui"])?;
    let target = base.join(GAME_DIRECTORY);
    if let Ok(metadata) = target.symlink_metadata() {
        anyhow::ensure!(metadata.file_type().is_file(), "游戏目录配置不是普通文件");
    }
    let key = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let temporary = base.join(format!("game-directory-{}-{key}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temporary)?;
    let data = serde_json::to_vec(&serde_json::json!({"path":path.as_deref().map(crate::path_text)}))?;
    let result = file.write_all(&data).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temporary, &target));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    Ok(result?)
}

impl Desktop {
    pub(crate) fn open_game_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_tab = SettingsTab::Install;
        self.navigate(Page::Settings, cx);
    }

    pub(crate) fn render_game_source(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        div().flex().flex_col().gap_1()
            .child(div().text_sm().child(self.game_directory_status(cx)))
            .when_some(self.game_directory(cx), |row, path| {
                row.child(div().text_sm().text_color(p.muted).child(path))
            })
            .child(div().flex().child(
                button("game-install-settings", "游戏安装设置", false, true)
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_game_settings(cx))),
            ))
    }

    pub(crate) fn open_maintenance_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_tab = SettingsTab::Maintenance;
        self.navigate(Page::Settings, cx);
    }

    pub(crate) fn render_settings(&self, cx: &mut Context<Self>) -> Div {
        let tab = self.settings_tab;
        let panel = match tab {
            SettingsTab::Connections => self.render_connections(cx),
            SettingsTab::Install => card(cx, "游戏安装", "启动游戏、剧情阅读、活动和图片共用此安装目录。")
                .child(self.render_game_directory(cx))
                .child(
                    div().flex().child(
                        button("launch-client-options", "客户端与插件", false, true)
                            .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Client, cx))),
                    ),
                ),
            SettingsTab::Appearance => self.appearance_picker(cx),
            SettingsTab::Maintenance => card(cx, "维护", "").child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        ("maint-server", "服务端", Page::Server),
                        ("maint-resources", "本机资源", Page::Releases),
                        ("maint-saves", "存档与备份", Page::Backups),
                        ("maint-client", "客户端与插件", Page::Client),
                        ("maint-versions", "构建版本", Page::Versions),
                        ("maint-build", "项目维护", Page::Maintenance),
                    ]
                    .map(|(id, title, page)| {
                        button(id, title, false, true)
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.navigate(page, cx);
                            }))
                    }),
                ),
            ),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h(gpui::px(0.))
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().text_xl().child("设置"))
                    .child(
                        button("settings-back-launch", "返回开始游戏", false, true)
                            .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Launch, cx))),
                    ),
            )
            .child(
                div().flex().flex_none().gap_2().children(
                    [
                        (SettingsTab::Connections, "settings-connections", "服务器"),
                        (SettingsTab::Install, "settings-install", "游戏安装"),
                        (SettingsTab::Appearance, "settings-appearance", "外观"),
                        (SettingsTab::Maintenance, "settings-maintenance", "维护"),
                    ]
                    .map(|(item, id, label)| {
                        button(id, label, tab == item, true).on_click(cx.listener(
                            move |ui, _, _, cx| {
                                ui.settings_tab = item;
                                cx.notify();
                            },
                        ))
                    }),
                ),
            )
            .child(
                div()
                    .id(("settings-panel", tab as usize))
                    .flex_1()
                    .min_h(gpui::px(0.))
                    .overflow_y_scroll()
                    .child(panel),
            )
    }

    pub(super) fn render_service_controls(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let idle = !busy && self.service.is_none();
        card(cx, "启动设置", "改动在下次启动本机服务时生效。")
            .child(div().flex().gap_3()
                .child(div().flex_1().min_w(gpui::px(0.)).child(self.row("游戏端口", Field::GamePort, None, cx)))
                .child(div().flex_1().min_w(gpui::px(0.)).child(self.row("管理端口", Field::ManagePort, None, cx))))
            .child(self.row(
                "卫戍规程",
                Field::Regulation,
                Some(("pick-regulation", false)),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button(
                            "toggle-save-write",
                            if self.allow_save_writes {
                                "存档管理 · 可写"
                            } else {
                                "存档管理 · 只读"
                            },
                            false,
                            idle,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.tasks.busy() && this.service.is_none() {
                                this.allow_save_writes = !this.allow_save_writes;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        button(
                            "save-mode",
                            format!("存档 · {}", self.profiles.active().name),
                            false,
                            true,
                        )
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_save_overview(cx))),
                    ),
            )
            .child(div().text_color(self.appearance.palette().muted).child("切换资源不会切换存档。历史活动仍使用独立存档。"))
            .child(div().flex().child(
                button("toggle-old-saves", if self.server_page.old_saves_open { "收起旧存档" } else { "迁移旧存档…" }, false, self.service.is_none())
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.server_page.old_saves_open = !ui.server_page.old_saves_open;
                        cx.notify();
                    })),
            ))
            .when(self.server_page.old_saves_open, |panel| panel.child(self.render_old_saves(idle, cx)))
    }

    fn render_old_saves(&self, idle: bool, cx: &mut Context<Self>) -> Div {
        let mut view = div().flex().flex_col().gap_2();
        if self.service.is_some() {
            return view;
        }
        if !self.profiles.active().legacy() {
            return view.child("旧档只能迁入原来的公共槽，请先选择相应槽位。");
        }
        let saves = match crate::service::old_saves(&self.repo, self.profiles.active().template.maxed()) {
            Ok(saves) if saves.is_empty() => return view.child("没有需要迁移的旧存档。"),
            Ok(saves) => saves,
            Err(error) => return view.child(format!("无法读取旧存档列表：{error}")),
        };
        view = view
            .child("迁移旧存档")
            .child("先退出游戏并停服。只复制所选的一个存档，保留原档，不覆盖，不合并。");
        for (i, save) in saves.into_iter().enumerate() {
            let version = self
                .releases
                .iter()
                .find(|r| r.id == save.release)
                .map(|r| format!("PC {} · 资源 {}", r.client, r.assets))
                .unwrap_or_else(|| format!("资源 {}", &save.release[..12]));
            let source = if save.kind == "gpui" {
                "GPUI"
            } else {
                "旧桌面控制台"
            };
            let path = crate::path_text(&save.folder);
            let (kind, release) = (save.kind, save.release);
            view = view.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        gpui_component::button::Button::new(("copy-old-save", i))
                            .label(format!("迁移：{source} · {version}"))
                            .disabled(!idle)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.copy_old_profile(kind, &release, cx)
                            })),
                    )
                    .child(
                        div()
                            .text_color(self.appearance.palette().muted)
                            .child(path),
                    ),
            );
        }
        view
    }

    pub(crate) fn render_game_directory(&self, cx: &mut Context<Self>) -> Div {
        let input = self.value(Field::GameDir, cx);
        let idle = !self.tasks.busy();
        let auto = input.is_empty();
        let title = self.game_directory_status(cx);
        let path = self.game_directory(cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_sm().child(title))
            .when_some(self.launch.directory_feedback.as_ref(), |view, message| {
                view.child(div().text_sm().text_color(self.appearance.palette().warning).child(message.clone()))
            })
            .when_some(path, |d, path| {
                d.child(div().text_sm().text_color(self.appearance.palette().muted).child(path))
            })
            .child(
                div().flex().flex_wrap().gap_2()
                    .child(button("game-detect-auto", if auto { "重新自动检测" } else { "恢复自动检测" }, false, idle).on_click(
                        cx.listener(|ui, _, window, cx| {
                            ui.set_game_directory(String::new(), window, cx);
                        }),
                    ))
                    .child(button("game-directory-browse", "选择目录…", false, idle).on_click(
                        cx.listener(|ui, _, window, cx| ui.choose(Field::GameDir, true, window, cx)),
                    )),
            )
            .when(input.is_empty() && matches!(self.launch.inspection(&input), Some(Inspection::Missing(_))), |d| {
                d.children(self.launch.candidates.iter().cloned().enumerate().map(|(index, path)| {
                    div().flex().items_center().gap_2()
                        .child(div().flex_1().min_w(gpui::px(0.)).text_sm().child(path.clone()))
                        .child(
                            gpui_component::button::Button::new(("game-candidate", index))
                                .label("使用此目录")
                                .disabled(!idle)
                                .on_click(cx.listener(move |ui, _, window, cx| {
                                    ui.set_game_directory(path.clone(), window, cx);
                                }))
                        )
                }))
            })
    }

    pub(crate) fn render_client(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let has_release = self.releases.get(self.selected).is_some();
        let ready = !busy && self.game_directory(cx).is_some();
        card(
            cx,
            "客户端配置",
            "先正常退出游戏。这里可以切换下次启动的连接配置，或启停已安装桥的内置插件。",
        )
        .child(self.render_game_source(cx))
        .when_some(
            match self.launch.inspection(&self.value(Field::GameDir, cx)) {
                Some(Inspection::Found(client)) => Some(client.bridge_status.label()),
                _ => None,
            },
            |view, bridge| view.child(div().text_sm().child(bridge)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button(
                        "client-config-private",
                        "配置本机私服",
                        false,
                        ready && has_release,
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.client_action("configure-private", cx)),
                    ),
                )
                .child(
                    button("client-config-official", "恢复官服配置", false, ready).on_click(
                        cx.listener(|this, _, _, cx| this.client_action("configure-official", cx)),
                    ),
                ),
        )
        .child(self.row("内置插件 ID", Field::PluginId, None, cx))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button("client-enable-plugin", "启用内置插件", false, ready).on_click(
                        cx.listener(|this, _, _, cx| this.client_action("enable-plugin", cx)),
                    ),
                )
                .child(
                    button("client-disable-plugin", "停用内置插件", false, ready).on_click(
                        cx.listener(|this, _, _, cx| this.client_action("disable-plugin", cx)),
                    ),
                ),
        )
        .when(!self.launch.status.is_empty(), |d| {
            d.child(self.launch.status.clone())
        })
    }
}
