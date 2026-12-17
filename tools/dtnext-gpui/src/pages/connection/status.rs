use std::time::{Duration, Instant};

use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder};
use gpui_component::{Sizable, button::ButtonVariants};
use crate::{
    Desktop, Page, backend,
    pages::remote_launch::LaunchTarget,
    service_status::{Discovery, External, Sample, State, Status},
    visual::badge,
    window::button,
};

impl Desktop {
    pub(crate) fn showing_local_status(&self) -> bool {
        self.page == Page::Server ||
            (self.page == Page::Launch && self.connections.target == LaunchTarget::Local)
    }

    pub(crate) fn follow_service_status(&mut self, pid: u32, cx: &mut Context<Self>) {
        let started = Instant::now();
        let generation = self.server_watch.generation;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |weak, cx| {
            loop {
                let Ok(Some(request)) = weak.update(cx, |ui, _| {
                    if ui.server_watch.generation != generation { return None; }
                    let service = ui.service.as_ref().filter(|s| s.id() == pid && !s.stopping)?;
                    Some(ui.showing_local_status().then(|| service.status_probe()))
                }) else { break; };
                if let Some(probe) = request {
                    let sample = executor.spawn(async move { probe.run() }).await;
                    let _ = weak.update(cx, |ui, cx| {
                        if ui.server_watch.generation == generation && ui.showing_local_status()
                            && ui.service.as_ref().is_some_and(|s| s.id() == pid && !s.stopping)
                            && ui.local_status.state != State::Failed
                        {
                            ui.local_status.state = if sample.state == State::Unreachable
                                && ui.local_status.state == State::Starting && started.elapsed().as_secs() < 8
                            { State::Starting } else { sample.state };
                            ui.local_status.sample = Some(sample);
                            if ui.page == Page::Launch && ui.local_status.state == State::Ready {
                                ui.ensure_save_overview(cx);
                            }
                            cx.notify();
                        }
                    });
                }
                executor.timer(Duration::from_secs(3)).await;
            }
        }).detach();
    }

    pub(crate) fn find_existing_server(&mut self, cx: &mut Context<Self>) {
        if self.service.is_some() || self.server_watch.discovery == Discovery::Searching { return; }
        let generation = self.server_watch.restart(Discovery::Searching);
        let cmd = backend::desktop_script(&self.repo, "gpui/server-discover.ps1");
        let selection = self.server_watch.selected.clone();
        cx.notify();
        let executor = cx.background_executor().clone();
        let scan = executor.spawn(async move {
            External::discover(cmd.map_err(|_| (Discovery::Unavailable, Vec::new()))?, selection)
        });
        cx.spawn(async move |weak, cx| {
            let discovered = scan.await;
            let Ok(Some(probe)) = weak.update(cx, |ui, cx| {
                if ui.server_watch.generation != generation || ui.service.is_some() { return None; }
                ui.external_server = None;
                ui.server_watch.choices.clear();
                cx.notify();
                match discovered {
                    Ok((server, probe, sample)) if probe.alive() => {
                        ui.local_status = Status::new(State::Stopped);
                        ui.service_status = "发现已有实例 · 只读查看".into();
                        ui.server_watch.discovery = Discovery::Idle;
                        ui.external_server = Some((server, sample));
                        Some(probe)
                    }
                    other => {
                        let (state, choices) = other.err().unwrap_or((Discovery::NotReady, Vec::new()));
                        ui.server_watch.discovery = state;
                        ui.server_watch.choices = choices;
                        ui.server_watch.selected = None;
                        None
                    }
                }
            }) else { return; };
            loop {
                executor.timer(Duration::from_secs(3)).await;
                let Ok(Some(refresh)) = weak.update(cx, |ui, cx| {
                    if !ui.keep_external_server(generation, probe.alive(), cx) { return None; }
                    Some(ui.showing_local_status())
                }) else { break; };
                if !refresh { continue; }
                let request = probe.duplicate();
                let sample = executor.spawn(async move { request.run() }).await;
                let active = weak.update(cx, |ui, cx| {
                    if !ui.keep_external_server(generation, probe.alive(), cx) { return false; }
                    if !ui.showing_local_status() { return true; }
                    if let Some((_, old)) = &mut ui.external_server {
                        *old = sample;
                        cx.notify();
                    }
                    true
                });
                if !matches!(active, Ok(true)) { break; }
            }
        }).detach();
    }

    fn keep_external_server(&mut self, generation: u64, alive: bool, cx: &mut Context<Self>) -> bool {
        if self.server_watch.generation != generation || self.service.is_some() { return false; }
        if alive { return self.external_server.is_some(); }
        self.external_server = None;
        self.server_watch.selected = None;
        if self.showing_local_status() { self.find_existing_server(cx); }
        cx.notify();
        false
    }

    fn visible_server_sample(&self) -> Option<&Sample> {
        if self.server_watch.discovery == Discovery::Searching { return None; }
        self.local_status.sample.as_ref().filter(|_| self.service.is_some())
            .or_else(|| self.external_server.as_ref().map(|(_, sample)| sample))
            .filter(|s| s.checked.elapsed().as_secs() < 10)
    }

    fn local_status_label(&self) -> (&'static str, gpui::Hsla) {
        let p = self.appearance.palette();
        if self.service.is_none() {
            if let Some(notice) = self.server_watch.discovery.notice() {
                return (notice, if self.server_watch.discovery == Discovery::Searching { p.muted } else { p.warning });
            }
        }
        let state = self.external_server.as_ref().map_or(self.local_status.state, |(_, sample)| sample.state);
        if matches!(state, State::Ready | State::Unreachable | State::VersionMismatch) && self.visible_server_sample().is_none() {
            return ("正在复查", p.warning);
        }
        let color = match state {
            State::Ready => p.good,
            State::Failed | State::VersionMismatch => p.danger,
            State::Stopped => p.muted,
            _ => p.warning,
        };
        (state.text(), color)
    }

    pub(super) fn render_home_server_status(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let local = self.connections.target == LaunchTarget::Local;
        let (label, color) = if local {
            if self.service.is_none() && self.external_server.is_none() && self.server_watch.discovery == Discovery::Idle {
                ("启动时开启", p.muted)
            } else if self.external_server.is_some() && self.service.is_none() {
                ("已有实例 · 只读", p.muted)
            } else {
                self.local_status_label()
            }
        } else if self.connections.origin().is_some() { ("启动时核对目标", p.muted) }
        else { ("由原客户端确认", p.muted) };
        div().flex().items_center().gap_1().min_w_0()
            .child(button("launch-server-details", format!("服务 · {label}"), false, true)
                .small().ghost().text_color(color)
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if local { ui.open_server_overview(cx); }
                    else { ui.navigate(Page::Settings, cx); }
                })))
    }

    pub(super) fn render_local_status_details(&self) -> Div {
        let p = self.appearance.palette();
        let (state, color) = self.local_status_label();
        let ports = self.service.as_ref().map(|s| (s.game_port, s.manage_port))
            .or_else(|| self.external_server.as_ref()
                .filter(|_| self.server_watch.discovery == Discovery::Idle)
                .map(|(s, _)| (s.game, s.manage)));
        let sample = self.visible_server_sample();
        let unknown = "—";
        div().flex().flex_wrap().gap_2()
            .child(badge(p, "状态", state, color))
            .when_some(ports, |d, (game, manage)| d
                .child(badge(p, "游戏地址", format!("127.0.0.1:{game}"), p.text))
                .child(badge(p, "管理地址", format!("127.0.0.1:{manage}"), p.muted))
                .child(badge(p, "当前资源版本", sample.and_then(|s| s.resource.as_deref()).unwrap_or(unknown), p.text))
                .child(badge(p, "当前客户端版本", sample.and_then(|s| s.pc.as_deref()).unwrap_or(unknown), p.text))
                .child(badge(p, "服务器版本", sample.and_then(|s| s.server.as_deref()).unwrap_or(unknown), p.text))
                .child(badge(p, "进程内存", sample.and_then(|s| s.memory_mib)
                    .map_or_else(|| unknown.to_owned(), |n| format!("{n} MiB")), p.text))
                .child(badge(p, "运行时长", sample.and_then(|s| s.uptime)
                    .map_or_else(|| unknown.to_owned(), |s| format!("{} 小时 {} 分", s / 3600, s / 60 % 60)), p.text))
            )
    }
}
