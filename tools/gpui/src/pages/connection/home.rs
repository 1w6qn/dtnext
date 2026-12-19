use gpui::{Context, Div, FontWeight, ParentElement, Styled, Window, div, prelude::FluentBuilder, px};
use gpui_component::{Sizable, button::{Button, ButtonVariants}};

use super::{Bridge, Client, Inspection, Next};
use crate::{
    Desktop, Field, Page,
    game_ui::glyph,
    pages::{remote_launch::LaunchTarget, saves::Section},
    window::button,
};

impl Desktop {
    fn launch_save_row(&self, cx: &Context<Self>) -> Div {
        let p = self.appearance.palette();
        let Some(slot) = self.profiles.active_slot() else {
            return div().child(button("home-first-save", "新建首个存档", true,
                self.profile_error.is_none() && !self.tasks.busy() && self.service.is_none())
                .on_click(cx.listener(|ui, _, _, cx| ui.open_first_save_editor(cx))));
        };
        let caption = slot.summary();
        let lock = self.service.is_some();
        div().flex().flex_col().gap_1().min_w_0()
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(glyph(Page::SaveLibrary.icon(), p.accent, 18.))
                .child(div().text_xs().text_color(p.muted).child(if lock { "使用中" } else { "存档" }))
                .child(self.profile_picker("home-profile", cx))
                .child(div().text_xs().text_color(p.muted).child(caption))
                .child(button("launch-save-overview", "查看", false, true).small().ghost()
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_save_section(Section::Status, cx)))))
            .when_some(self.profile_cleanup.as_ref(), |row, notice|
                row.child(div().text_xs().text_color(p.muted).child(notice.clone())))
            .when_some(self.home_profile_notice(), |row, notice|
                row.child(div().text_sm().text_color(p.warning).child(notice)))
    }

    fn route_map(&self, client: Option<&Client>, local: bool, next: Next, cx: &mut Context<Self>) -> Div {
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
        let slot = if self.profile_error.is_some() { "目录异常" }
            else if self.profiles.active_slot().is_none() { "未创建" }
            else if self.service.as_ref().is_some_and(|s| s.work != self.profiles.active().work_dir(&self.repo)) {
                "服务占用其他档"
            } else { "已选" };
        let chip = |id: &'static str, title: &'static str, value: &'static str, ok: bool, hint: &'static str| {
            let ink = if ok { p.good } else { p.warning };
            Button::new(id).ghost().compact().h(px(32.)).px_2().tooltip(hint)
                .child(div().text_xs().text_color(p.muted).child(title))
                .child(div().text_sm().text_color(ink).child(value))
        };
        div().flex().flex_wrap().items_center().gap_1().min_w_0()
            .child(chip("home-game", "游戏", install, installed.is_some(), "选择安装位置或重查版本")
                .on_click(cx.listener(|ui, _, _, cx| ui.open_game_settings(cx))))
            .when(local, |row| row.child(
                chip("home-resources", "资源", resource, compatible, "只准备资源，不启动游戏")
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
            .child(chip("home-bridge", "桥", bridge, official || client.is_some_and(|c|
                c.bridge_status == Bridge::Registered && !c.bridge_version_mismatch), "核对版本、查看修复或还原影响")
                .on_click(cx.listener(|ui, _, _, cx| ui.open_game_settings(cx))))
            .when(local, |row| row.child(
                chip("home-slot", "存档", slot, slot == "已选", "检查当前存档")
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_save_section(Section::Status, cx)))))
            .child(self.render_home_server_status(cx))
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
            "续上次"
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
            div().text_sm().text_color(if blocked { p.warning } else { p.text })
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
                button("launch-primary", action, true, actionable)
                    .min_h(px(42.)).min_w(px(164.)).rounded_md()
                    .when(actionable, |button| button.font_weight(FontWeight::BOLD).text_color(p.on_primary))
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

        let compact = self.workspace.content_width() < 790. || self.workspace.height < 690.;
        let title = if self.connections.origin().is_some() { "第三方服" } else { "官方客户端" };
        let hero = div().relative().min_w_0().overflow_hidden().bg(p.selected)
            .when(!compact, |d| d.child(gpui::svg().absolute().right_0().bottom_0()
                .w(px(355.)).h(px(148.)).path("game-ui/orbit.svg").text_color(p.accent.opacity(0.74))))
            .child(div().relative().flex().flex_col().items_start().gap_2().px_4().py_3()
                .when(!compact, |d| d.mr(px(350.)))
                .child(div().flex().flex_wrap().items_center().gap_3()
                    .child(div().min_w_0().max_w_full().text_2xl().font_weight(FontWeight::BOLD)
                        .child(self.connections.label().to_owned()))
                    .child(self.launch_target_picker(cx)))
                .when(local && self.profile_error.is_none(), |d| d.child(self.launch_save_row(cx)))
                .when(!local, |d| d.child(div().text_sm().text_color(p.muted)
                    .child(format!("{title} · 不使用本机存档")))));
        let play = div().flex().flex_col().min_w_0().rounded_lg().overflow_hidden().bg(p.panel)
            .border_1().border_color(p.border.opacity(0.3))
            .child(hero)
            .child(div().flex().flex_col().min_w_0().gap_2().px_4().py_3()
                .child(self.route_map(client, local, next, cx))
                .child(div().flex().flex_wrap().items_center().gap_2().min_w_0()
                    .child(div().flex().flex_col().gap_1().flex_basis(px(250.)).flex_grow().min_w_0()
                        .child(feedback)
                        .when(!active && !self.launch.status.is_empty() && self.launch.status != detail, |d| {
                            d.child(div().text_sm().text_color(if self.launch.retry.is_some() { p.danger } else { p.text })
                                .child(self.launch.status.clone()))
                        })
                        .when_some(self.connections.status.as_ref(), |d, status| {
                            d.child(div().text_sm().child(status.clone()))
                        }))
                    .child(buttons))
            .when_some(self.running_client_status(cx), |d, status| {
                d.child(div().flex().flex_wrap().items_center().gap_2()
                    .child(div().text_sm().text_color(p.muted).child(status))
                    .child(button("launch-game-preview", "打开游戏画面", false, true)
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_live_preview(cx)))))
            })
            .when_some(self.launch_preview_error(), |d, error| {
                d.child(div().text_sm().text_color(p.danger).child(error))
            }) );
        div().flex().flex_col().min_w_0().gap_4()
            .child(play)
            .child(div().flex().items_center().flex_wrap().gap_2()
                .child(button("quick-save", "我的存档", false, true).ghost()
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_save_overview(cx))))
                .child(button("quick-history", "活动", false, true).ghost()
                    .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::History, cx))))
                .child(button("quick-base", "今晚换班", false, true).ghost()
                    .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Planner, cx))))
                .child(button("quick-records", "找回放", false, true).ghost()
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_save_section(Section::Replays, cx)))))
            .when(!compact && self.workspace.height >= 770., |row| row.children(self.featured_history(cx)))
    }
}
