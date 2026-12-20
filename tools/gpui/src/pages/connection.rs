mod home;
mod plugins;
mod server;
mod status;
mod settings;

pub(crate) use server::{ServerPage, ServerTab};
pub(crate) use settings::preferred_game_directory;

use anyhow::{Context as _, Result, ensure};
use gpui::{App, Context, Window};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Desktop, Field, backend, pages::remote_launch::LaunchTarget,
    reports::{Report, preview}, tasks::TaskCommand,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Client {
    path: String,
    source: String,
    version: Option<String>,
    version_message: Option<String>,
    resource_version: Option<String>,
    resource_version_message: Option<String>,
    #[serde(default)]
    resource_tools_missing: bool,
    bridge_status: Bridge,
    #[serde(default)]
    bridge_artifact: Option<BridgeArtifact>,
    #[serde(default)]
    bridge_compatibility: String,
    #[serde(default)]
    bridge_version_mismatch: bool,
    running: bool,
    pid: Option<u32>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Bridge {
    Clean,
    Registered,
    Unverified,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct BridgeArtifact {
    #[serde(default)]
    bridge_ready: bool,
    #[serde(default)]
    proxy_ready: bool,
    #[serde(default)]
    update_available: bool,
}

fn matching_resource(
    releases: &[crate::catalog::resources::Release],
    preferred: usize,
    client: &str,
    assets: &str,
) -> Option<usize> {
    let matches = |release: &crate::catalog::resources::Release| {
        release.client == client && release.assets == assets
    };
    if releases.get(preferred).is_some_and(matches) {
        Some(preferred)
    } else {
        releases.iter().position(matches)
    }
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

impl Client {
    pub(crate) fn can_update_bridge(&self) -> bool {
        self.bridge_status == Bridge::Registered
            && self
                .bridge_artifact
                .as_ref()
                .is_some_and(|artifact| artifact.update_available)
    }

    pub(crate) fn bridge_artifact_ready(&self) -> bool {
        self.bridge_artifact
            .as_ref()
            .is_some_and(|artifact| artifact.bridge_ready && artifact.proxy_ready)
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
    checks_open: bool,
    plugins: plugins::PluginPage,
    /// May be empty when discovery used the registered install or known folders.
    inspected_input: String,
    client: Option<Inspection>,
    candidates: Vec<(String, String)>,
    bridge_guide: Option<&'static str>,
    job: Option<ClientJob>,
    pub(crate) startup_inspecting: bool,
    startup_match_pending: bool,
    status: String,
    retry: Option<&'static str>,
    guided: Option<Guided>,
    resource_prepared: bool,
    offline_available: bool,
    pub(crate) resource_pinned: bool,
    save_directory: bool,
    pub(crate) directory_feedback: Option<String>,
}

impl LaunchPage {
    pub(crate) fn resource_prepared(&mut self) {
        self.resource_prepared = true;
    }

    pub(crate) fn cancel_guided(&mut self) {
        self.guided = None;
    }

    pub(crate) fn inspecting(&mut self, input: String) {
        self.bridge_guide = None;
        self.startup_inspecting = false;
        self.startup_match_pending = false;
        self.inspected_input = input;
        self.client = None;
        self.candidates.clear();
        self.retry = None;
        self.job = Some(ClientJob::Inspect);
        self.status = "正在查找并校验游戏安装…".into();
    }

    pub(crate) fn starting(&mut self, action: &'static str) {
        self.job = Some(ClientJob::Action(action));
        self.retry = None;
        self.status = match action {
            "private" | "configure-private" => "正在检查客户端及本机服务…",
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
    Maintenance,
    SaveLibrary,
    CreateSave,
    PickResources,
    ClientStatus,
    ExistingServer,
    PlayMatched(usize),
    StopService,
    Play,
}

impl Desktop {
    pub(crate) fn bridge_action(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let result = (|| -> Result<TaskCommand> {
            let game = self.require_game_directory(cx)?;
            let runner = matches!(
                self.launch.inspection(&self.value(Field::GameDir, cx)),
                Some(Inspection::Found(client)) if client.running
            );
            ensure!(!runner, "请先正常退出游戏。");
            let mut cmd = backend::desktop_job(&self.repo, "client-bridge")?;
            cmd.args(["-Action", action, "-GameDir"])
                .arg(crate::path_text(&game));
            Ok(TaskCommand::mutation(
                cmd,
                backend::report_dir(&self.repo, "client-bridge")?,
            )
            .with_report(Report::OnSuccess(Self::receive_bridge_change)))
        })();
        self.start_task(result, cx);
    }

    fn receive_bridge_change(&mut self, value: &Value) -> Result<Vec<String>> {
        let action = value["action"].as_str().context("回执缺少操作")?;
        let changed = value["changed"].as_bool().unwrap_or(false);
        let game_dir = value["gameDir"].as_str().context("回执缺少客户端目录")?;
        let hash = value["bridgeSha256"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .context("回执缺少有效的桥摘要")?;
        if let Some(Inspection::Found(client)) = &mut self.launch.client {
            let same = std::path::Path::new(&client.path)
                .canonicalize()
                .ok()
                == std::path::Path::new(game_dir).canonicalize().ok();
            if same {
                client.bridge_status = Bridge::Registered;
                if let Some(artifact) = &mut client.bridge_artifact {
                    artifact.bridge_ready = true;
                    artifact.proxy_ready = true;
                    artifact.update_available = false;
                }
            }
        }
        let message = match (action, changed) {
            ("install", true) => "已安装客户端桥。",
            ("install", false) => "客户端桥已是最新。",
            ("update", true) => "已更新客户端桥。",
            ("update", false) => "已安装的客户端桥已是最新。",
            _ => "客户端桥操作完成。",
        }
        .to_owned();
        self.launch.status = message.clone();
        let mut lines = vec![message, format!("桥 DLL SHA-256 {hash}")];
        if let Some(backup) = value["backup"].as_str() {
            lines.push(format!("旧桥备份 {backup}"));
        }
        Ok(lines)
    }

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
                self.select_matching_resource(cx);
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
            self.launch.save_directory = false;
            cx.notify();
        }
    }

    pub(crate) fn receive_client_inspection(&mut self, value: &Value) -> Result<Vec<String>> {
        let message = self.apply_client_inspection(value)?;
        self.launch.job = Some(ClientJob::Receipt(message));
        self.launch.status.clear();
        Ok(preview(value, 120))
    }

    pub(crate) fn finish_startup_inspection(&mut self, result: Result<Value>, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.launch.startup_inspecting) {
            return;
        }
        self.launch.inspected_input = self.value(Field::GameDir, cx);
        if let Err(error) = result.and_then(|value| self.apply_client_inspection(&value)) {
            self.launch.client = Some(Inspection::Missing(format!("{error:#}")));
        }
        self.launch.startup_match_pending = true;
        self.match_startup_resource(cx);
        self.observe_running_client(cx);
        self.ensure_artwork(cx);
        self.ensure_save_overview(cx);
        cx.notify();
    }

    pub(crate) fn match_startup_resource(&mut self, cx: &mut Context<Self>) {
        if !self.tasks.busy() && std::mem::take(&mut self.launch.startup_match_pending) {
            self.select_matching_resource(cx);
        }
    }

    fn apply_client_inspection(&mut self, value: &Value) -> Result<String> {
        self.launch.candidates = value["candidates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                let path = row["path"].as_str()?;
                let version = row["version"].as_str().unwrap_or("版本待读取");
                Some((path.to_owned(), version.to_owned()))
            })
            .take(64)
            .collect();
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
        let installed = match &inspection {
            Inspection::Found(client) => Some(client.path.as_str()),
            Inspection::Missing(_) => None,
        };
        self.stories.keep_installation(installed);
        if std::mem::take(&mut self.launch.save_directory) {
            if let Some(path) = installed {
                self.launch.directory_feedback = settings::save_game_directory(&self.repo, Some(path))
                    .err()
                    .map(|error| format!("本次已切换，但无法保存游戏目录：{error:#}"));
            }
        }
        self.launch.client = Some(inspection);
        Ok(message)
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
                        client.pid = u32::try_from(pid).ok();
                    }
                    format!("{target}进程已启动，正在等待客户端反馈。")
                } else {
                    format!("已请求启动{target}客户端。")
                }
            }
            "configure-private" => "客户端已配置为连接本机私服。".into(),
            "configure-official" => "客户端已配置为连接官服。".into(),
            _ => anyhow::bail!("未知的客户端操作 {action}"),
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

    pub(crate) fn inspected_running_client(&self, cx: &App) -> Option<(u32, String)> {
        match self.launch.inspection(&self.value(Field::GameDir, cx)) {
            Some(Inspection::Found(client)) if client.running => Some((client.pid?, client.path.clone())),
            _ => None,
        }
    }

    pub(crate) fn clear_ended_client(&mut self, pid: u32) {
        if let Some(Inspection::Found(client)) = &mut self.launch.client {
            if client.pid == Some(pid) {
                client.pid = None;
                client.running = false;
            }
        }
    }

    /// The detector's verified installation, not the optional manual selection input.
    pub(crate) fn game_directory(&self, cx: &App) -> Option<String> {
        self.launch.checked_directory(&self.value(Field::GameDir, cx))
    }

    pub(crate) fn game_directory_status(&self, cx: &App) -> String {
        match self.launch.inspection(&self.value(Field::GameDir, cx)) {
            Some(Inspection::Found(client)) => format!(
                "PC {} · {}",
                client.version.as_deref().unwrap_or("版本未知"),
                client.source,
            ),
            Some(Inspection::Missing(reason)) => reason.clone(),
            None if self.launch.startup_inspecting || matches!(self.launch.job, Some(ClientJob::Inspect)) => "正在查找游戏…".into(),
            None => "尚未检测游戏。请到「设置 → 游戏安装」检测或选择。".into(),
        }
    }

    pub(crate) fn installed_resource_versions(&self, cx: &App) -> Option<(&str, &str)> {
        match self.launch.inspection(&self.value(Field::GameDir, cx))? {
            Inspection::Found(client) if client.bridge_status != Bridge::Unverified => {
                Some((client.version.as_deref()?, client.resource_version.as_deref()?))
            }
            _ => None,
        }
    }

    pub(crate) fn matching_installed_resource(&self, preferred: usize, cx: &App) -> Option<usize> {
        let (client, assets) = self.installed_resource_versions(cx)?;
        matching_resource(&self.releases, preferred, client, assets)
    }

    pub(crate) fn select_matching_resource(&mut self, cx: &mut Context<Self>) {
        if !self.launch.resource_pinned && self.external_server.is_none()
            && self.installed_resource_versions(cx).is_some()
        {
            let index = self.matching_installed_resource(self.selected, cx);
            self.select_release(index.unwrap_or(self.releases.len()), cx);
        }
    }

    pub(crate) fn require_game_directory(&self, cx: &App) -> Result<std::path::PathBuf> {
        let path = self.game_directory(cx).with_context(|| self.game_directory_status(cx))?;
        let path = crate::backend::local(&path)
            .context("游戏目录已失效，请在「设置 → 游戏安装」重新检测。")?;
        ensure!(path.is_dir(), "游戏目录已失效，请在「设置 → 游戏安装」重新检测。");
        Ok(path)
    }

    pub(crate) fn set_game_directory(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tasks.busy() {
            return;
        }
        let auto = path.is_empty();
        self.launch.directory_feedback = None;
        self.launch.save_directory = !auto;
        if auto {
            self.launch.directory_feedback = settings::save_game_directory(&self.repo, None)
                .err()
                .map(|error| format!("本次已恢复自动检测，但无法保存选择：{error:#}"));
        }
        self.stories.keep_installation(None);
        self.field(Field::GameDir)
            .update(cx, |input, cx| input.set_value(path, window, cx));
        self.inspect_client(cx);
    }

    fn launch_decision(&self, cx: &App) -> (Next, &'static str, String) {
        if self.connections.target == LaunchTarget::Local && self.profile_error.is_none()
            && self.profiles.active_slot().is_none() && self.external_server.is_none() {
            return (Next::CreateSave, "新建首个存档", "请选择新手模板或满配模板。".into());
        }
        let input = self.value(Field::GameDir, cx);
        let client = match self.launch.inspection(&input) {
            Some(Inspection::Found(client)) => client,
            Some(Inspection::Missing(message)) => {
                return (Next::PickGame, "选择游戏目录", message.clone());
            }
            None if self.connections.target == LaunchTarget::Local && self.launch.client.is_none() => {
                return (
                    Next::Detect,
                    "开始游戏",
                    "将查找国服 PC 客户端，核对资源后启动本机私服。".into(),
                );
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
                Next::ClientStatus,
                "返回游戏",
                "已识别正在运行的客户端。切服或再次启动前需要先正常退出游戏。".into(),
            );
        }
        if client.bridge_version_mismatch && self.connections.target != LaunchTarget::Official {
            return (Next::PickGame, "核对客户端桥", "客户端桥标注的版本与当前游戏不符，已暂停私服启动。".into());
        }
        if client.bridge_status == Bridge::Unverified {
            return (
                Next::PickGame,
                "重新选择游戏目录",
                "客户端文件与安装记录不符。请选择正确的安装，或修复后重新检测。".into(),
            );
        }
        if self.connections.origin().is_some() {
            return if client.bridge_status == Bridge::Registered {
                (
                    Next::Remote,
                    "检查并启动",
                    "启动前将检查第三方服的连接和版本。".into(),
                )
            } else {
                (
                    Next::PickGame,
                    "查看客户端桥",
                    "第三方服需要新版且已登记的客户端桥。".into(),
                )
            };
        }
        let mut auto_match = None;
        if self.connections.target == LaunchTarget::Local {
            if self.external_server.is_some() {
                return (Next::ExistingServer, "查看已有服务器", "本机服务已在运行。可查看所属存档与版本，或接回匹配的托管实例。".into());
            }
            if self.service.as_ref().is_some_and(|s| s.stopping) {
                return (Next::StopService, "正在停服…", self.service_status.clone());
            }
            if let Some(error) = &self.profile_error {
                return (Next::SaveLibrary, "查看存档库", format!("无法读取本机存档库：{error}"));
            }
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
            if client.resource_tools_missing && self.service.is_none() {
                return (
                    Next::Maintenance,
                    if self.repo.join("Cargo.toml").is_file() { "补齐本机工具" } else { "检查安装" },
                    client.resource_version_message.clone().unwrap_or_else(|| {
                        "缺少服务端或配套资源打包器。".into()
                    }),
                );
            }
            let release = self.releases.get(self.selected);
            let selected_compatible = release.is_some_and(|r| {
                &r.client == version
                    && (self.launch.resource_pinned || client.resource_version.as_ref() == Some(&r.assets))
            });
            if !selected_compatible {
                if self.service.is_some() {
                    return (
                        Next::StopService,
                        "保存进度并停服",
                        "当前资源与游戏版本不匹配，停服后才能更换资源。".into(),
                    );
                }
                if self.launch.resource_pinned {
                    if release.is_none() {
                        return (Next::PickResources, "检查固定资源",
                            "固定的发布不可用。请恢复原发布，或在「本机资源」另选版本。".into());
                    }
                    return (
                        Next::PickResources,
                        "更改已固定的资源",
                        format!("固定资源与已安装的 PC {version} 不匹配。请选择「跟随游戏目录」或固定同客户端版本的资源。"),
                    );
                }
                let Some(assets) = &client.resource_version else {
                    return (
                        Next::Detect,
                        "重新检测游戏安装",
                        client.resource_version_message.clone().unwrap_or_else(|| {
                            "无法读取已安装的游戏资源版本。".into()
                        }),
                    );
                };
                if let Some(i) = matching_resource(&self.releases, self.selected, version, assets) {
                    auto_match = Some(i);
                } else {
                    return (
                        Next::PickResources,
                        "查找匹配的本机资源",
                        format!(
                            "本机缺少与 PC {version} 匹配的私服资源（{assets}）。准备资源不会更改游戏或存档。"
                        ),
                    );
                }
            }
            if client.bridge_status == Bridge::Clean {
                return (
                    Next::PickGame,
                    "查看客户端桥",
                    "本机私服需要已登记的客户端桥。当前检测到原版安装，可切换目标进入官服。".into(),
                );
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
            "开始游戏"
        };
        let detail = if self.connections.target == LaunchTarget::Official {
            "将使用官服登录与服务地址。"
        } else if self.launch.resource_pinned && self.releases.get(self.selected).is_some_and(|release| {
            client.resource_version.as_ref() != Some(&release.assets)
        }) {
            "将使用你手动固定的资源，而非游戏当前安装的资源。"
        } else if self.service.is_some() {
            "启动前将校验本窗口的服务进程、游戏端口与资源版本。"
        } else {
            "启动时自动开启本机服务并核对游戏版本。"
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

    pub(crate) fn resource_installation(&self, cx: &App) -> Option<(String, String)> {
        match self.launch.inspection(&self.value(Field::GameDir, cx))? {
            Inspection::Found(client) if client.bridge_status != Bridge::Unverified =>
                Some((client.path.clone(), client.version.clone()?)),
            _ => None,
        }
    }

    fn automatic_resources(&self, cx: &App) -> bool {
        self.connections.target == LaunchTarget::Local
            && self.service.is_none()
            && self.external_server.is_none()
            && !self.launch.resource_pinned
            && (self.using_default_resource_root(cx)
                || self.resources.scanned_root.as_ref().is_some_and(|root| {
                    self.resources.registry.root.as_ref() == Some(root)
                        && crate::path_text(root) == self.value(Field::ReleaseRoot, cx)
                }))
    }

    fn launch_with_local_release(&mut self, cx: &mut Context<Self>) {
        match self.launch_decision(cx).0 {
            Next::Play => self.client_action("private", cx),
            Next::PlayMatched(i) => {
                self.select_release(i, cx);
                self.client_action("private", cx);
            }
            _ => {}
        }
    }

    fn launch_pending(&mut self, stage: Guided, cx: &mut Context<Self>) {
        self.launch.guided = Some(stage);
        match stage {
            Guided::Detecting => self.inspect_client(cx),
            Guided::Preparing => {
                self.launch.offline_available = false;
                self.launch.resource_prepared = false;
                self.launch.status = "正在核对游戏目录中的资源和数据表。".into();
                self.run(crate::commands::Tool::PrepareResources, cx);
                if self.tasks.busy() {
                    self.tasks.status = self.launch.status.clone();
                }
            }
        }
        if !self.tasks.busy() {
            self.launch.cancel_guided();
            if matches!(stage, Guided::Preparing) {
                self.launch.offline_available = matches!(self.launch_decision(cx).0, Next::Play | Next::PlayMatched(_));
                self.launch.status = self.tasks.status.clone();
            }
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
        let next = self.launch_decision(cx).0;
        match stage {
            Guided::Detecting if self.automatic_resources(cx)
                && matches!(next, Next::PickResources) =>
            {
                self.launch_pending(Guided::Preparing, cx);
            }
            Guided::Detecting => self.launch_with_local_release(cx),
            Guided::Preparing if self.launch.resource_prepared => self.launch_with_local_release(cx),
            Guided::Preparing => {
                self.launch.offline_available = matches!(next, Next::Play | Next::PlayMatched(_));
                self.launch.status = format!("本机资源未更新：{}", self.tasks.status);
                cx.notify();
            }
        }
    }

    fn launch_next(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.launch.startup_inspecting {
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
            Next::ClientStatus => {
                let brought_back = self.inspected_running_client(cx)
                    .context("仅检测到启动请求，尚未确认游戏进程")
                    .and_then(|(pid, dir)| super::client_preview_win::Target::attach(
                        pid, &std::path::Path::new(&dir).join("Arknights.exe")))
                    .and_then(|target| target.activate());
                self.launch.status = match brought_back {
                    Ok(()) => String::new(),
                    Err(err) => format!("{err:#}；可从任务栏返回游戏。"),
                };
                cx.notify();
            }
            Next::ExistingServer => self.open_server_overview(cx),
            Next::Remote => self.run_remote_client(cx),
            Next::PickGame => self.open_game_settings(cx),
            Next::Maintenance if self.repo.join("Cargo.toml").is_file() => {
                self.run(crate::commands::Tool::BuildTools, cx);
            }
            Next::Maintenance => {
                self.launch.status = "桌面版工具不完整。请完整解压同版本桌面包，再重新检测。".into();
                cx.notify();
            }
            Next::SaveLibrary => self.open_save_overview(cx),
            Next::CreateSave => self.open_first_save_editor(cx),
            Next::PickResources if self.automatic_resources(cx) => {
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

}
