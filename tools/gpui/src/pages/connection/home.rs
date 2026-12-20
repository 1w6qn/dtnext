use gpui::{
    Context, Div, FontWeight, ParentElement, Styled, Transformation, Window, div, point,
    prelude::FluentBuilder, px, size,
};
use gpui_component::{Disableable, Sizable, button::{Button, ButtonVariants}};

use super::{Bridge, Client, Inspection, Next};
use crate::{
    Desktop, Field, Page, appearance::Palette,
    game_ui::glyph,
    pages::{remote_launch::LaunchTarget, saves::Section},
    window::button,
};

const ART_WIDTH: f32 = 564.;

fn launch_art(width: f32, p: Palette) -> Div {
    // GPUI 按布局尺寸缓存 SVG。保持纹理尺寸不变，拖动窗口时只缩放绘制结果。
    let scale = width / ART_WIDTH;
    let layer = |path: &'static str, color, w, h, right, bottom| {
        // 以图层中心缩放，补偿中心偏移以固定右下角。小数偏移也放在变换里，避免布局取整产生不同缓存键。
        let offset = point(px(w * (1. - scale) * 0.5 - right), px(h * (1. - scale) * 0.5 - bottom));
        gpui::svg().absolute().right_0().bottom_0().w(px(w)).h(px(h))
            .path(path).text_color(color)
            .with_transformation(Transformation::scale(size(scale, scale)).with_translation(offset))
    };
    let height = ART_WIDTH * 0.5;
    div().absolute().right_0().bottom_0().w(px(ART_WIDTH)).h(px(height))
        .child(layer("game-ui/bloom.svg", p.tertiary_container, 242., 242., width * 0.19, width * 0.045))
        .child(layer("game-ui/valley.svg", p.secondary_container, ART_WIDTH, height, 0., 0.))
        .child(layer("game-ui/horizon.svg", p.accent, ART_WIDTH, height, 0., 0.))
}

impl Desktop {
    fn launch_heading(&self, cx: &Context<Self>) -> Div {
        let p = self.appearance.palette();
        let local = self.connections.target == LaunchTarget::Local;
        let slot = self.profiles.active_slot().filter(|_| local && self.profile_error.is_none());
        let title = match slot {
            Some(slot) => slot.name.clone(),
            None if local && self.profile_error.is_none() => "新建存档".into(),
            None => self.connections.label().to_owned(),
        };
        let subtitle = if let Some(slot) = slot {
            let kind = slot.display_kind();
            let mut parts = Vec::new();
            if !slot.name.contains(kind) {
                parts.push(kind.to_owned());
            }
            if let Some(time) = slot.last_played_label() {
                parts.push(format!("上次使用 {time}"));
            }
            parts.join("  ·  ")
        } else if local {
            "本机存档".into()
        } else if self.connections.origin().is_some() {
            "第三方服 · 不使用本机存档".into()
        } else {
            "官方客户端 · 不使用本机存档".into()
        };

        div().flex().flex_col().items_start().min_w_0().gap_2()
            .child(div().flex().items_center().flex_wrap().gap_1()
                .child(self.launch_target_picker(cx))
                .when(slot.is_some(), |row| row
                    .child(self.profile_picker(
                        button("home-profile", if self.service.is_some() { "存档使用中" } else { "切换存档" }, false, true)
                            .small().ghost().h(px(34.)).bg(p.panel.opacity(0.64)).rounded_l(px(5.)).text_color(p.accent), cx))))
            .child(div().max_w_full().text_size(px(if self.workspace.content_width() < 720. { 29. } else { 38. }))
                .font_weight(FontWeight::BOLD).child(title))
            .when(!subtitle.is_empty(), |d| d.child(div().text_sm().text_color(p.muted).child(subtitle)))
            .when(slot.is_some(), |d| d
                .when_some(self.profile_cleanup.as_ref(), |row, notice|
                    row.child(div().text_xs().text_color(p.muted).child(notice.clone())))
                .when_some(self.home_profile_notice(), |row, notice|
                    row.child(div().text_sm().text_color(p.warning).child(notice))))
    }

    fn launch_checks(&self, client: Option<&Client>, local: bool, next: Next, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let installed = client.and_then(|c| c.version.as_ref());
        let selected = match next {
            Next::PlayMatched(index) => self.releases.get(index),
            _ => self.releases.get(self.selected),
        };
        let compatible = selected.zip(client).is_some_and(|(r, c)| {
            c.version.as_ref() == Some(&r.client) && c.resource_version.as_ref() == Some(&r.assets)
        });
        let install = match client {
            Some(_) if installed.is_some() => "已就绪",
            Some(_) => "版本待核对",
            None if self.launch.startup_inspecting => "识别中",
            None => "选择目录",
        };
        let resource = if compatible { "已就绪" }
            else if self.launch.resource_pinned { "固定版本不符" }
            else if matches!(next, Next::Maintenance) { "缺准备工具" }
            else if installed.is_some() { "待准备" } else { "待检测" };
        let official = self.connections.target == LaunchTarget::Official;
        let bridge = match client {
            _ if official => "官服不需要",
            None => "待检测",
            Some(c) if c.bridge_version_mismatch => "版本不符",
            Some(c) if c.bridge_status == Bridge::Unverified => "待修复",
            Some(c) if c.bridge_status == Bridge::Clean => "未登记",
            Some(_) => "已登记",
        };
        let slot_notice = if self.profile_error.is_some() { Some("目录异常") }
            else if self.profiles.active_slot().is_none() { Some("未创建") }
            else if self.service.as_ref().is_some_and(|s| s.work != self.profiles.active().work_dir(&self.repo)) {
                Some("服务占用其他档")
            } else { None };
        let status = |id: &'static str, page: Page, title: &'static str, value: &'static str, ink, hint: &'static str| {
            Button::new(id).ghost().compact().w_full().min_w_0().h(px(72.)).justify_start().px_4()
                .border_0().rounded(px(18.)).bg(p.panel)
                .tooltip(format!("{title} · {value} · {hint}"))
                .child(glyph(page.icon(), p.accent, 24.))
                .child(div().flex().flex_col().items_start().min_w_0().gap_1()
                    .child(div().text_xs().text_color(p.muted).child(title))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(ink).truncate().child(value)))
        };
        let color = |ok| if ok { p.good } else { p.warning };
        let (server, ink) = self.home_server_status();
        let count = if !local { 3 } else if slot_notice.is_some() { 5 } else { 4 };
        let columns = match (count, self.workspace.columns(172., count)) {
            (4, 3) => 2,
            (5, 4) => 3,
            (_, n) => n,
        };
        div().grid().grid_cols(columns).min_w_0().gap_2()
            .child(status("home-game", Page::Client, "游戏安装", install, color(installed.is_some()), "选择安装位置或重查版本")
                .on_click(cx.listener(|ui, _, _, cx| ui.open_game_settings(cx))))
            .when(local, |row| row.child(
                status("home-resources", Page::Releases, "游戏资源", resource, color(compatible), "只准备资源，不启动游戏")
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if ui.tasks.busy() { return; }
                        if ui.resource_installation(cx).is_some() && ui.automatic_resources(cx)
                            && !compatible && !matches!(next, Next::Maintenance) {
                            ui.run(crate::commands::Tool::PrepareResources, cx);
                        } else {
                            ui.resource_tab = crate::pages::releases::ResourceTab::Versions;
                            ui.navigate(Page::Releases, cx);
                        }
                    }))))
            .child(status("home-bridge", Page::Install, "客户端桥", bridge, color(official || client.is_some_and(|c|
                c.bridge_status == Bridge::Registered && !c.bridge_version_mismatch)), "核对版本、查看修复或还原影响")
                .on_click(cx.listener(|ui, _, _, cx| ui.open_game_settings(cx))))
            .when_some(slot_notice.filter(|_| local), |row, slot| row.child(
                status("home-slot", Page::SaveLibrary, "本机存档", slot, p.warning, "检查当前存档")
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_save_section(Section::Status, cx)))))
            .child(status("launch-server-details", Page::Server, "服务连接", server, ink, "查看服务设置")
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if local { ui.open_server_overview(cx); }
                    else { ui.navigate(Page::Connections, cx); }
                })))
    }

    pub(crate) fn render_launch(&self, _: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let busy = self.tasks.busy();
        let local = self.connections.target == LaunchTarget::Local;
        let (next, label, detail) = self.launch_decision(cx);
        let active = self.launch.startup_inspecting || self.launch.job.is_some() || self.launch.guided.is_some()
            || (busy && self.tasks.origin == Some(Page::Launch) && matches!(next, Next::Remote));
        let waiting = matches!(next, Next::StopService) && self.service.as_ref().is_some_and(|s| s.stopping);
        let resume = matches!(next, Next::Play) && self.can_resume_last_game();
        let action = if active {
            "处理中…"
        } else if resume {
            "继续游戏"
        } else if matches!(next, Next::PickResources) && self.automatic_resources(cx) {
            "开始游戏"
        } else {
            label
        };
        let client = match self.launch.inspection(&self.value(Field::GameDir, cx)) {
            Some(Inspection::Found(client)) => Some(client),
            _ => None,
        };
        let cached = local && self.launch.offline_available
            && matches!(next, Next::Play | Next::PlayMatched(_));
        let offer_official = matches!(next, Next::Maintenance | Next::PickResources | Next::StopService)
            || (matches!(next, Next::PickGame) && self.connections.target != LaunchTarget::Official
                && client.is_some_and(|c| c.bridge_status == Bridge::Clean));
        let blocked = matches!(next, Next::PickGame | Next::Maintenance | Next::PickResources
            | Next::SaveLibrary | Next::CreateSave | Next::StopService | Next::ExistingServer)
            || matches!(next, Next::Detect) && client.is_some();
        let feedback = if self.launch.startup_inspecting {
            div().text_sm().child("正在查找并校验游戏安装…")
        } else if active {
            let phase = if busy || self.launch.status.is_empty() { &self.tasks.status } else { &self.launch.status };
            if let Some((done, total)) = crate::visual::file_counts(phase) {
                crate::visual::progress(p, "资源文件", done, total)
            } else {
                div().text_sm().child(phase.clone())
            }
        } else if busy {
            div().text_sm().text_color(p.muted).child("当前任务完成后可继续。")
        } else {
            div().text_sm().text_color(if blocked { p.warning } else { p.muted })
                .child(if resume { "已核对卫戍单人暂离记录。进入游戏后在卫戍协议确认续局。".into() }
                    else { detail.clone() })
        };

        let actionable = !busy && !active && !waiting;
        let bridge_install = local
            && client.is_some_and(|c| !c.running && c.bridge_status == Bridge::Clean);
        let bridge_update = local
            && client.is_some_and(|c| !c.running && c.can_update_bridge());
        let buttons = div().flex().flex_wrap().items_center().gap_2()
            .child(
                Button::new("launch-primary").primary().disabled(!actionable)
                    .h(px(if self.workspace.height < 520. { 42. } else { 56. })).min_w(px(174.)).rounded_full().border_0()
                    .when(actionable && matches!(next, Next::Play | Next::PlayMatched(_) | Next::Remote), |b|
                        b.child(glyph("game-ui/play.svg", p.on_primary, 24.)))
                    .child(div().text_lg().font_weight(FontWeight::BOLD)
                        .when(actionable, |d| d.text_color(p.on_primary)).child(action))
                    .on_click(cx.listener(|ui, _, _, cx| ui.launch_next(cx))),
            )
            .when(bridge_install, |row| row.child(
                button("launch-install-bridge", "安装客户端桥", false, actionable)
                    .on_click(cx.listener(|ui, _, _, cx| ui.bridge_action("install", cx))),
            ))
            .when(bridge_update, |row| row.child(
                button("launch-update-bridge", "更新客户端桥", false, actionable)
                    .on_click(cx.listener(|ui, _, _, cx| ui.bridge_action("update", cx))),
            ))
            .when(matches!(next, Next::Maintenance), |row| row.child(
                button("launch-redetect", "重新检测", false, !busy)
                    .on_click(cx.listener(|ui, _, _, cx| ui.inspect_client(cx))),
            ))
            .when(cached, |row| row.child(
                button("use-cached-game-resources", "使用已有资源启动", false, !busy)
                    .on_click(cx.listener(|ui, _, _, cx| ui.launch_with_local_release(cx))),
            ))
            .when(offer_official, |row| row.child(
                button("launch-use-official", "改玩官服", false, !busy)
                    .on_click(cx.listener(|ui, _, _, cx| ui.select_launch_target(LaunchTarget::Official, cx))),
            ));

        let width = self.workspace.content_width();
        let compact = width < 720. || self.workspace.height < 560.;
        let art_width = (width * 0.52).min(ART_WIDTH);
        let hero = div().relative().min_w_0().overflow_hidden().bg(p.selected).rounded(px(32.))
            .when(!compact, |d| d.child(launch_art(art_width, p)))
            .child(div().relative().flex().flex_col().min_w_0()
                .when(compact, |d| d.gap_3().p_4())
                .when(!compact, |d| d.gap_4().p_8().min_h(px(286.)).justify_center().mr(px(art_width * 0.92)))
                .child(self.launch_heading(cx))
                .child(buttons)
                .child(div().flex().flex_col().min_w_0().gap_1()
                    .child(feedback)
                    .when(!active && !self.launch.status.is_empty() && self.launch.status != detail, |d| {
                        d.child(div().text_sm().text_color(if self.launch.retry.is_some() { p.danger } else { p.text })
                            .child(self.launch.status.clone()))
                    })
                    .when_some(self.connections.status.as_ref(), |d, status| {
                        d.child(div().text_sm().child(status.clone()))
                    }))
                .when_some(self.running_client_status(cx), |d, status| {
                    d.child(div().flex().flex_wrap().items_center().gap_2()
                        .child(div().text_sm().text_color(p.muted).child(status))
                        .child(button("launch-game-preview", "打开游戏画面", false, true)
                            .on_click(cx.listener(|ui, _, _, cx| ui.open_live_preview(cx)))))
                })
                .when_some(self.launch_preview_error(), |d, error| {
                    d.child(div().text_sm().text_color(p.danger).child(error))
                })
                .child(div().flex().flex_wrap().items_center().gap_4()
                    .when(local && self.profile_error.is_none() && self.profiles.active_slot().is_some(), |row| row.child(
                        button("launch-save-overview", "存档详情", false, true).small().ghost().px_0().text_color(p.accent)
                            .tooltip(self.profiles.active().summary())
                            .on_click(cx.listener(|ui, _, _, cx| ui.open_save_section(Section::Status, cx)))))
                    .child(
                        button("launch-checks", if self.launch.checks_open { "收起启动检查" } else { "查看启动检查" }, false, true)
                            .small().ghost().px_0().text_color(p.accent)
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.launch.checks_open = !ui.launch.checks_open;
                                cx.notify();
                            })),
                    )));
        let play = div().flex().flex_col().min_w_0().gap_3()
            .child(hero)
            .when(self.launch.checks_open, |d| d.child(self.launch_checks(client, local, next, cx)));
        div().flex().flex_col().min_w_0().gap_5()
            .child(play)
            .child(self.shortcuts(cx))
            .when(!compact && self.workspace.height >= 770., |row| row.children(self.featured_history(cx)))
    }
}
