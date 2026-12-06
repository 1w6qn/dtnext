mod server;
mod settings;

pub(crate) use server::ServerPage;
pub(crate) use settings::SettingsTab;

use anyhow::{Context as _, Result, ensure};
use gpui::{App, Context, Div, ParentElement, Styled, Window, div, prelude::FluentBuilder};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Desktop, Field,
    pages::remote_launch::LaunchTarget,
    reports::preview,
    tasks::TaskCommand,
    window::{button, card},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Client {
    path: String,
    version: Option<String>,
    version_message: Option<String>,
    bridge_status: Bridge,
    running: bool,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Bridge {
    Clean,
    Registered,
    Unverified,
}

impl Bridge {
    fn label(&self) -> &'static str {
        match self {
            Self::Clean => "原版客户端",
            Self::Registered => "客户端桥已校验",
            Self::Unverified => "客户端桥校验未通过",
        }
    }
}

enum Inspection {
    Found(Client),
    Missing(String),
}

enum ClientJob {
    Inspect,
    Action(&'static str),
    Receipt(String),
}

#[derive(Clone, Copy)]
enum Guided {
    Detecting,
    Preparing,
}

#[derive(Default)]
pub(crate) struct LaunchPage {
    /// May be empty when discovery used the registered install or known folders.
    inspected_input: String,
    client: Option<Inspection>,
    job: Option<ClientJob>,
    status: String,
    retry: Option<&'static str>,
    guided: Option<Guided>,
}

impl LaunchPage {
    pub(crate) fn cancel_guided(&mut self) {
        self.guided = None;
    }

    pub(crate) fn inspecting(&mut self, input: String) {
        self.inspected_input = input;
        self.client = None;
        self.retry = None;
        self.job = Some(ClientJob::Inspect);
        self.status = "正在查找并校验游戏安装…".into();
    }

    pub(crate) fn starting(&mut self, action: &'static str) {
        self.job = Some(ClientJob::Action(action));
        self.retry = None;
        self.status = match action {
            "private" | "configure-private" => "正在检查客户端及本机服务…",
            "enable-plugin" | "disable-plugin" => "正在检查内置插件配置…",
            _ => "正在检查客户端…",
        }
        .into();
    }

    fn inspection(&self, input: &str) -> Option<&Inspection> {
        self.client
            .as_ref()
            .filter(|_| self.inspected_input == input)
    }

    pub(crate) fn checked_directory(&self, input: &str) -> Option<String> {
        match self.inspection(input)? {
            Inspection::Found(client) => Some(client.path.clone()),
            Inspection::Missing(_) => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Next {
    Remote,
    Detect,
    PickGame,
    PickResources,
    PlayMatched(usize),
    StopService,
    Play,
}

impl Desktop {
    pub(crate) fn clear_launch_target_status(&mut self) {
        self.launch.status.clear();
        self.launch.retry = None;
        self.launch.cancel_guided();
    }

    pub(crate) fn start_client_job(
        &mut self,
        command: Result<TaskCommand>,
        cx: &mut Context<Self>,
    ) {
        self.start_task(command, cx);
        if self.tasks.busy() {
            self.tasks.status = self.launch.status.clone();
        }
        self.update_launch_task(cx);
    }

    pub(crate) fn update_launch_task(&mut self, cx: &mut Context<Self>) {
        if self.launch.job.is_none() {
            return;
        }
        if self.tasks.busy() {
            if let Some(phase) = self
                .tasks
                .lines
                .iter()
                .rev()
                .find_map(|s| s.strip_prefix("DTNEXT-PHASE "))
            {
                if self.launch.status != phase {
                    self.launch.status = phase.into();
                    self.tasks.status = phase.into();
                }
            }
        } else if let Some(job) = self.launch.job.take() {
            if let ClientJob::Receipt(message) = job {
                self.tasks.status = message;
                return;
            }
            let error = self
                .tasks
                .lines
                .iter()
                .rev()
                .find_map(|s| s.strip_prefix("DTNEXT-ERROR "))
                .unwrap_or(&self.tasks.status)
                .to_owned();
            match job {
                ClientJob::Inspect => self.launch.client = Some(Inspection::Missing(error.clone())),
                ClientJob::Action(action) => self.launch.retry = Some(action),
                _ => {}
            }
            self.tasks.status = error.clone();
            self.launch.status = error;
            cx.notify();
        }
    }

    pub(crate) fn receive_client_inspection(&mut self, value: &Value) -> Result<Vec<String>> {
        let inspection = if value["found"].as_bool().context("检测结果缺少安装状态")? {
            Inspection::Found(serde_json::from_value(value.clone())?)
        } else {
            Inspection::Missing(
                value["message"]
                    .as_str()
                    .unwrap_or("请选择游戏安装目录。")
                    .into(),
            )
        };
        let message = match &inspection {
            Inspection::Found(client) => format!(
                "已识别国服 PC 客户端 · {}。",
                client.version.as_deref().unwrap_or("版本未知")
            ),
            Inspection::Missing(reason) => reason.clone(),
        };
        self.launch.client = Some(inspection);
        self.launch.job = Some(ClientJob::Receipt(message));
        self.launch.status.clear();
        Ok(preview(value, 120))
    }

    pub(crate) fn receive_client_action(&mut self, value: &Value) -> Result<Vec<String>> {
        let Some(ClientJob::Action(action)) = self.launch.job else {
            anyhow::bail!("客户端回执没有对应的操作");
        };
        let message = match action {
            "private" | "official" => {
                let pid = value["gamePid"].as_u64().filter(|p| *p > 0);
                ensure!(
                    value["action"].as_str() == Some(action)
                        && (pid.is_some() || value["gameLaunchRequested"] == true),
                    "启动命令未返回可识别的回执"
                );
                let target = if action == "official" {
                    "官服"
                } else {
                    "本机私服"
                };
                if let Some(pid) = pid {
                    if let Some(Inspection::Found(client)) = &mut self.launch.client {
                        client.running = true;
                    }
                    format!("{target}客户端进程已启动 · PID {pid}。")
                } else {
                    format!("已请求启动{target}客户端。")
                }
            }
            "configure-private" => "客户端已配置为连接本机私服。".into(),
            "configure-official" => "客户端已配置为连接官服。".into(),
            "enable-plugin" => "内置插件已启用。".into(),
            _ => "内置插件已停用。".into(),
        };
        if matches!(action, "private" | "configure-private") {
            if let Some(service) = self.service.as_ref().filter(|service| !service.stopping) {
                self.service_status = format!(
                    "已验证连接与版本 · 游戏端口 {} · 管理端口 {}",
                    service.game_port, service.manage_port
                );
            }
        }
        self.launch.status = message.clone();
        self.launch.job = Some(ClientJob::Receipt(message));
        self.launch.retry = None;
        Ok(preview(value, 120))
    }

    fn launch_decision(&self, cx: &App) -> (Next, &'static str, String) {
        let input = self.value(Field::GameDir, cx);
        let client = match self.launch.inspection(&input) {
            Some(Inspection::Found(client)) => client,
            Some(Inspection::Missing(message)) => {
                return (Next::PickGame, "选择游戏目录", message.clone());
            }
            None => {
                return (
                    Next::Detect,
                    "检测游戏安装",
                    "检测已安装的国服 PC 客户端。".into(),
                );
            }
        };
        if client.running {
            return (
                Next::Detect,
                "退出游戏后重新检测",
                "检测时游戏正在运行。切换目标或再次启动前，请先正常退出游戏。".into(),
            );
        }
        if client.bridge_status == Bridge::Unverified {
            return (
                Next::PickGame,
                "重新选择游戏目录",
                "客户端文件与安装记录不符。请选择正确的安装，或修复后重新检测。".into(),
            );
        }
        if let Some(origin) = self.connections.origin() {
            return if client.bridge_status == Bridge::Registered {
                (
                    Next::Remote,
                    "检查并启动",
                    format!("第三方 HTTPS · {origin}"),
                )
            } else {
                (
                    Next::PickGame,
                    "选择已安装桥的客户端",
                    "第三方服需要新版且已登记的客户端桥。".into(),
                )
            };
        }
        let mut auto_match = None;
        if self.connections.target == LaunchTarget::Local {
            let Some(version) = &client.version else {
                return (
                    Next::PickGame,
                    "重新选择游戏目录",
                    client
                        .version_message
                        .clone()
                        .unwrap_or_else(|| "无法识别客户端版本。".into()),
                );
            };
            let release = self.releases.get(self.selected);
            if !release.is_some_and(|r| &r.client == version) {
                if self.service.is_some() {
                    return (
                        Next::StopService,
                        "正常停服以更换发布",
                        "需要选择匹配的本机发布。停服会保存当前进度。".into(),
                    );
                }
                if let Some(i) = self.releases.iter().position(|r| &r.client == version) {
                    auto_match = Some(i);
                } else {
                    return (
                        Next::PickResources,
                        "查找匹配的本机资源",
                        format!(
                            "你的游戏是 PC {version}，本机没有相容的私服资源。可以准备资源，或直接玩官服。准备资源不会更改游戏或存档。"
                        ),
                    );
                }
            }
            if client.bridge_status == Bridge::Clean {
                return (
                    Next::PickGame,
                    "选择已安装桥的客户端",
                    "本机私服需要已登记的客户端桥。当前检测到原版安装，可切换目标进入官服。".into(),
                );
            }
            if self.service.as_ref().is_some_and(|s| s.stopping) {
                return (Next::StopService, "正在停服…", self.service_status.clone());
            }
        }
        let action = if self.connections.target == LaunchTarget::Official {
            "official"
        } else {
            "private"
        };
        let label = if self.launch.retry == Some(action) {
            "重试启动"
        } else if self.connections.target == LaunchTarget::Official {
            "启动官服客户端"
        } else {
            "启动本机私服"
        };
        let detail = if self.connections.target == LaunchTarget::Official {
            "将使用官服登录与服务地址。"
        } else if self.service.is_some() {
            "启动前将校验本窗口的服务进程、游戏端口与资源版本。"
        } else {
            "启动时会先开启本机服务，校验版本后进入游戏。"
        };
        if let Some(i) = auto_match {
            (
                Next::PlayMatched(i),
                label,
                format!(
                    "自动使用与客户端匹配的资源 {}。{detail}",
                    self.releases[i].assets
                ),
            )
        } else {
            (Next::Play, label, detail.into())
        }
    }

    fn launch_pending(&mut self, stage: Guided, cx: &mut Context<Self>) {
        self.launch.guided = Some(stage);
        match stage {
            Guided::Detecting => self.inspect_client(cx),
            Guided::Preparing => {
                self.launch.status = "正在准备与游戏匹配的本机资源…".into();
                self.run(crate::commands::Tool::PrepareResources, cx);
                if self.tasks.busy() {
                    self.tasks.status = self.launch.status.clone();
                }
            }
        }
        if !self.tasks.busy() {
            self.launch.cancel_guided();
        }
        cx.notify();
    }

    pub(crate) fn continue_guided_launch(&mut self, cx: &mut Context<Self>) {
        let Some(stage) = self.launch.guided.take() else {
            return;
        };
        if self.page != crate::Page::Launch
            || self.connections.target != LaunchTarget::Local
            || self.tasks.busy()
        {
            return;
        }
        match self.launch_decision(cx).0 {
            Next::Play => self.client_action("private", cx),
            Next::PlayMatched(i) => {
                self.select_release(i, cx);
                self.client_action("private", cx);
            }
            Next::PickResources
                if matches!(stage, Guided::Detecting) && self.using_default_resource_root(cx) =>
            {
                self.launch_pending(Guided::Preparing, cx)
            }
            _ => {}
        }
    }

    fn launch_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        match self.launch_decision(cx).0 {
            Next::Detect
                if self.connections.target == LaunchTarget::Local
                    && self.launch.client.is_none() =>
            {
                self.launch_pending(Guided::Detecting, cx)
            }
            Next::Detect => self.inspect_client(cx),
            Next::Remote => self.run_remote_client(cx),
            Next::PickGame => self.choose(Field::GameDir, true, window, cx),
            Next::PickResources if self.using_default_resource_root(cx) => {
                self.launch_pending(Guided::Preparing, cx);
            }
            Next::PickResources => self.navigate(crate::Page::Releases, cx),
            Next::PlayMatched(i) => {
                self.select_release(i, cx);
                self.client_action("private", cx);
            }
            Next::StopService if self.service.as_ref().is_some_and(|s| !s.stopping) => {
                self.local_service(cx)
            }
            Next::StopService => {}
            Next::Play => self.client_action(
                if self.connections.target == LaunchTarget::Official {
                    "official"
                } else {
                    "private"
                },
                cx,
            ),
        }
    }

    pub(crate) fn render_launch(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let (next, label, detail) = self.launch_decision(cx);
        let active = self.launch.job.is_some() || self.launch.guided.is_some();
        let release = self.releases.get(match next {
            Next::PlayMatched(i) => i,
            _ => self.selected,
        });
        let directory = self.value(Field::GameDir, cx);
        let client = match self.launch.inspection(&directory) {
            Some(Inspection::Found(client)) => Some(client),
            _ => None,
        };
        let target = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(self.appearance.palette().muted)
                    .child("启动目标"),
            )
            .child(div().text_sm().child(self.connections.label().to_owned()))
            .child(
                button("change-launch-target", "更改", false, !busy).on_click(cx.listener(
                    |ui, _, _, cx| {
                        ui.settings_tab = SettingsTab::Connections;
                        ui.navigate(crate::Page::Settings, cx);
                    },
                )),
            );
        let p = self.appearance.palette();
        let summary = div()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_md()
            .p_3()
            .bg(self.appearance.palette().surface)
            .child(format!(
                "游戏客户端　{}",
                client
                    .map(|c| format!(
                        "PC {} · {}",
                        c.version.as_deref().unwrap_or("版本未知"),
                        c.bridge_status.label()
                    ))
                    .unwrap_or_else(|| "待识别".into())
            ))
            .when_some(client, |d, c| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(self.appearance.palette().muted)
                        .child(c.path.clone()),
                )
            })
            .when(self.connections.target == LaunchTarget::Local, |d| {
                let version = release
                    .map(|r| format!("PC {} · 资源 {} · {}", r.client, r.assets, &r.id[..8]))
                    .unwrap_or_else(|| "未发现发布".into());
                let profile = if self.maxed {
                    "满配测试存档"
                } else {
                    "普通存档"
                };
                let access = if self.allow_save_writes {
                    "可写"
                } else {
                    "只读"
                };
                let color = if release.is_some() { p.text } else { p.warning };
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(crate::visual::badge(p, "本机资源", version, color))
                        .child(crate::visual::badge(
                            p,
                            "本机存档",
                            format!("{profile} · 管理{access}"),
                            p.text,
                        )),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child(format!("本机服务　{}", self.service_status)),
                )
            });
        let waiting =
            matches!(next, Next::StopService) && self.service.as_ref().is_some_and(|s| s.stopping);
        let (heading, color) = if active {
            ("处理中", self.appearance.palette().muted)
        } else if self.launch.retry.is_some() {
            ("上次操作失败", self.appearance.palette().danger)
        } else {
            match next {
                Next::Remote => ("第三方服配置已选中", self.appearance.palette().good),
                Next::Play if self.connections.target == LaunchTarget::Official => {
                    ("官服客户端已就绪", self.appearance.palette().good)
                }
                Next::Play | Next::PlayMatched(_) => {
                    ("客户端与本机资源版本匹配", self.appearance.palette().good)
                }
                Next::PickResources if release.is_some() => {
                    ("没有匹配的资源发布", self.appearance.palette().warning)
                }
                Next::PickResources => ("缺少本机资源发布", self.appearance.palette().warning),
                Next::PickGame if client.is_some() => {
                    ("客户端校验需要处理", self.appearance.palette().warning)
                }
                Next::PickGame => ("未找到可用的游戏安装", self.appearance.palette().warning),
                Next::StopService => ("等待本机服务停服", self.appearance.palette().warning),
                Next::Detect if client.is_some() => {
                    ("游戏进程正在运行", self.appearance.palette().good)
                }
                Next::Detect => ("等待检测游戏安装", self.appearance.palette().muted),
            }
        };
        let can_prepare =
            matches!(next, Next::PickResources) && self.using_default_resource_root(cx);
        let hero = card(cx, "开始游戏", "本机私服使用独立存档，官服沿用官方登录。")
            .child(target)
            .child(div().text_lg().text_color(color).child(if active {
                self.launch.status.clone()
            } else {
                heading.into()
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        button(
                            "launch-primary",
                            if active {
                                "处理中…"
                            } else if can_prepare {
                                "一键准备并启动私服"
                            } else if self.connections.target == LaunchTarget::Local
                                && matches!(next, Next::Detect)
                                && client.is_none()
                            {
                                "一键配置并启动私服"
                            } else {
                                label
                            },
                            true,
                            !busy && !waiting,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.launch_next(window, cx))),
                    )
                    .when(!matches!(next, Next::Detect) || active, |d| {
                        d.child(
                            button("launch-refresh", "重新检测", false, !busy)
                                .on_click(cx.listener(|this, _, _, cx| this.inspect_client(cx))),
                        )
                    }),
            )
            .when(matches!(next, Next::PickResources), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            button("launch-use-official", "改玩官服", false, !busy).on_click(
                                cx.listener(|ui, _, _, cx| {
                                    ui.select_launch_target(LaunchTarget::Official, cx);
                                }),
                            ),
                        )
                        .child(
                            button("launch-see-resources", "已有资源库？", false, !busy).on_click(
                                cx.listener(|ui, _, _, cx| ui.navigate(crate::Page::Releases, cx)),
                            ),
                        ),
                )
            })
            .when(
                !active && !self.launch.status.is_empty() && self.launch.status != detail,
                |d| d.child(self.launch.status.clone()),
            )
            .when(
                active && self.connections.target == LaunchTarget::Local,
                |d| {
                    let step = match self.launch.guided {
                        Some(Guided::Detecting) => 1,
                        Some(Guided::Preparing) => 2,
                        None => {
                            if matches!(self.launch.job, Some(ClientJob::Action(_))) {
                                3
                            } else {
                                1
                            }
                        }
                    };
                    let phase = self
                        .tasks
                        .lines
                        .iter()
                        .rev()
                        .find_map(|s| s.strip_prefix("DTNEXT-PHASE "))
                        .unwrap_or(&self.launch.status);
                    d.when(
                        self.launch.guided.is_some()
                            || matches!(self.launch.job, Some(ClientJob::Action("private"))),
                        |d| d.child(crate::visual::launch_steps(p, step)),
                    )
                    .child(phase.to_owned())
                    .when_some(
                        crate::visual::file_counts(phase).filter(|_| step == 2),
                        |d, (done, total)| {
                            d.child(crate::visual::progress(p, "已准备的资源文件", done, total))
                        },
                    )
                },
            )
            .when(!active, |d| d.child(detail))
            .when_some(self.connections.status.as_ref(), |d, status| {
                d.child(status.clone())
            })
            .child(summary);
        hero
    }
}
