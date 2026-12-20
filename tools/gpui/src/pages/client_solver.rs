mod practice;
use std::{io::Write, path::{Path, PathBuf}, process::Stdio, time::{Duration, SystemTime}};

use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder, px};
use serde::Deserialize;

use crate::{Desktop, Field, Page, backend, window::{button, card, choice, menu_with_trigger}};

#[derive(Default)]
pub(crate) struct Ui {
    bound: Option<practice::Bound>,
    hard: bool,
    skip_story: bool,
    speed: Option<u8>,
    busy: bool,
    revision: u64,
    pid: Option<u32>,
    state: Option<State>,
    error: Option<String>,
}

#[derive(Clone, Copy)]
enum Action { Start, Verify, Status, Stop }

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    status: String,
    plan_id: Option<String>,
    source: Option<String>,
    team: Option<u8>,
    planned_actions: Option<usize>,
    planned_res_version: Option<String>,
    client_version: Option<String>,
    attempt_id: Option<String>,
    first_divergence: Option<serde_json::Value>,
    goal_met: Option<bool>,
    verified: Option<bool>,
    stage: Option<String>,
    tick: Option<u64>,
    life: Option<u64>,
    kills: Option<u64>,
    leaks: Option<u64>,
    operations: Option<Vec<serde_json::Value>>,
    reason: Option<String>,
    presentation: Option<String>,
    story_skips: Option<u64>,
    replay_tick: Option<u64>,
    can_verify: Option<bool>,
    search_speed: Option<u8>,
    requested_speed: Option<u8>,
    missed_ticks: Option<u64>,
    replay_speed: Option<u8>,
}
impl State {
    fn active(&self) -> bool { matches!(self.status.as_str(), "armed" | "running" | "rechecking") }
    fn caption(&self) -> &'static str {
        match self.status.as_str() {
            "idle" => "未启动",
            "armed" => "等待进入指定关卡的普通单人演习",
            "running" if self.presentation.is_some() => "等待游戏剧情",
            "running" => "求解中",
            "observed_finish" => "已观察到战斗结束 · 未独立复验",
            "rechecking" => "原生录像复验中",
            "replayed_match" => "原生复验通过 · 操作及结算一致",
            "recheck_blocked" => "原生复验未通过 · 不计作已验证",
            "unconfirmed" => "战斗已结束 · 有操作未确认",
            "budget_exhausted" => "达到运行预算 · 不代表无解",
            "cancelled" => "已请求停止后续操作",
            "blocked" => "客户端求解受阻",
            _ => "客户端状态未知",
        }
    }
}

#[derive(Clone)]
struct BridgeTool {
    path: PathBuf,
    size: u64,
    modified: SystemTime,
}

fn resolve_tool(repo: &Path, game_dir: &str) -> Result<BridgeTool> {
    let output = backend::desktop_job(repo, "bridge-resolve")?
        .args(["-GameDir", game_dir, "-Purpose", "solver"])
        .output()
        .context("无法核对客户端桥工具版本")?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("{}", message.chars().take(460).collect::<String>().trim());
    }
    ensure!(output.stdout.len() <= 16 * 1024, "桥工具路径结果超出上限");
    let resolved: serde_json::Value = dtnext_json::from_slice(&output.stdout)
        .context("桥工具路径结果无效")?;
    let binary = Path::new(resolved["path"].as_str().context("未找到配套的客户端桥工具")?);
    let binary = binary.canonicalize()?;
    ensure!(binary.starts_with(repo), "客户端桥工具不在此项目目录中");
    let metadata = binary.metadata()?;
    Ok(BridgeTool { path: binary, size: metadata.len(), modified: metadata.modified()? })
}

fn command(repo: &Path, binary: &BridgeTool, pid: u32, args: &[String], payload: Option<&[u8]>) -> Result<State> {
    let metadata = binary.path.metadata().context("已选客户端桥工具不存在，请重新操作")?;
    ensure!(metadata.len() == binary.size && metadata.modified()? == binary.modified,
        "客户端桥工具已变化，请重新操作以校验版本。");
    let mut command = backend::command(&binary.path, repo);
    command.args(["client-solver", "--expected-pid", &pid.to_string()]).args(args);
    let output = if let Some(input) = payload {
        ensure!(input.len()<=262144, "原方案超过演习上限");
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().context("无法启动本机演习核对工具")?;
        let sent = child.stdin.take().context("无法传送演习方案")
            .and_then(|mut pipe|pipe.write_all(input).context("演习输入未完整送达"));
        let output = child.wait_with_output()?;
        if output.status.success() {sent?;}
        output
    } else {
        command.output().context("无法启动本机客户端桥工具")?
    };
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        let short = message.chars().take(460).collect::<String>();
        anyhow::bail!("客户端未确认请求：{}", short.trim());
    }
    ensure!(output.stdout.len() <= 128 * 1024, "客户端结果超出读取上限");
    let state: State = dtnext_json::from_slice(&output.stdout).context("客户端求解状态格式无效")?;
    ensure!(state.operations.as_ref().is_none_or(|ops| ops.len() <= 128), "客户端操作条数超限");
    Ok(state)
}

impl Desktop {
    pub(crate) fn refresh_client_solver_if_connected(&mut self, cx: &mut Context<Self>) {
        if self.client_solver.bound.is_some() {
            self.refresh_bound(cx);
            return;
        }
        if self.inspected_running_client(cx).is_some() {
            self.client_solver_action(Action::Status, cx);
        }
    }

    fn client_solver_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.client_solver.busy { return; }
        let Some((pid, game_dir)) = self.inspected_running_client(cx) else {
            self.client_solver.error = Some("请先启动游戏并连接本机私服。".into());
            cx.notify();
            return;
        };
        let mut args = vec![match action {
            Action::Start => "start", Action::Verify => "verify", Action::Status => "status", Action::Stop => "stop",
        }.to_owned()];
        if matches!(action, Action::Start) {
            let stage = self.value(Field::Stage, cx);
            let stage = stage.trim();
            if stage.is_empty() || stage.len() > 128 || stage.chars().any(char::is_control) {
                self.client_solver.error = Some("请选择要演习的关卡。".into());
                cx.notify();
                return;
            }
            args.extend(["--stage".into(), stage.into(), "--difficulty".into(),
                if self.client_solver.hard { "2".into() } else { "1".into() }]);
            args.extend(["--speed".into(), self.client_solver.speed.unwrap_or(4).to_string()]);
            if self.client_solver.skip_story { args.push("--skip-story".into()); }
        }
        if self.client_solver.pid != Some(pid) { self.client_solver.state = None; }
        self.client_solver.pid = Some(pid);
        self.client_solver.busy = true;
        self.client_solver.error = None;
        self.client_solver.revision = self.client_solver.revision.wrapping_add(1);
        let revision = self.client_solver.revision;
        let repo = self.repo.clone();
        let executor = cx.background_executor().clone();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let mut tool: Option<BridgeTool> = None;
            loop {
                let (repo, game_dir, input, cached) = (repo.clone(), game_dir.clone(), args.clone(), tool.clone());
                let result: Result<(State, BridgeTool)> = executor.spawn(async move {
                    let tool = match cached { Some(tool) => tool, None => resolve_tool(&repo, &game_dir)? };
                    Ok((command(&repo, &tool, pid, &input, None)?, tool))
                }).await;
                if let Ok((_, resolved)) = &result { tool = Some(resolved.clone()); }
                let Ok(keep) = weak.update(cx, |ui, cx| {
                    if ui.client_solver.revision != revision { return false; }
                    ui.client_solver.busy = false;
                    if ui.inspected_running_client(cx).is_none_or(|(id, _)| id != pid) {
                        ui.client_solver.state = None;
                        ui.client_solver.error = Some("游戏客户端已切换，请重新连接。".into());
                        cx.notify();
                        return false;
                    }
                    let active = match result {
                        Ok((state, _)) => {
                            let active = state.active();
                            ui.client_solver.state = Some(state);
                            ui.client_solver.error = None;
                            active
                        }
                        Err(error) => {
                            ui.client_solver.error = Some(format!("{error:#}"));
                            false
                        }
                    };
                    cx.notify();
                    active
                }) else { break; };
                if !keep { break; }
                executor.timer(Duration::from_secs(2)).await;
                let Ok(true) = weak.update(cx, |ui, cx| {
                    ui.client_solver.revision == revision && ui.page == Page::Solve
                        && ui.battle.tab == super::battle_plan::Tab::Practice
                        && ui.inspected_running_client(cx).is_some_and(|(id, _)| id == pid)
                }) else { break; };
                args = vec!["status".into()];
            }
        }).detach();
    }

    pub(crate) fn render_client_solver(&self, cx: &mut Context<Self>) -> Div {
        let ui = &self.client_solver;
        if let Some(binding) = &ui.bound {
            return self.render_bound(binding, cx);
        }
        let pid = self.inspected_running_client(cx).map(|(pid, _)| pid);
        let connected = pid.is_some();
        let state = ui.state.as_ref().filter(|_| ui.pid == pid);
        let active = state.is_some_and(State::active);
        let detail = if ui.busy {
            "正在等待客户端确认…".to_owned()
        } else if !connected {
            "请先启动游戏并连接本机私服。".into()
        } else if let Some(s) = state {
            let mut parts = vec![s.caption().to_owned()];
            if let Some(stage) = &s.stage { parts.push(stage.clone()); }
            if let Some(tick) = if s.status == "rechecking" || s.status == "replayed_match" {
                s.replay_tick
            } else {
                s.tick
            } { parts.push(format!("第 {tick} 帧")); }
            let speed = if matches!(s.status.as_str(), "rechecking" | "replayed_match" | "recheck_blocked") {
                s.replay_speed
            } else { s.search_speed };
            if let Some(speed) = speed {
                parts.push(format!("已启用 {speed}×"));
            } else if let Some(speed) = s.requested_speed {
                parts.push(format!("目标 {speed}×"));
            }
            if let Some(skipped) = s.missed_ticks.filter(|&n| n > 0) {
                parts.push(format!("{skipped} 个求解 tick 未采样"));
            }
            if let Some(ops) = &s.operations { parts.push(format!("{} 个已记录操作", ops.len())); }
            if let Some(life) = s.life { parts.push(format!("剩余生命 {life}")); }
            if let Some(kills) = s.kills { parts.push(format!("击杀 {kills}")); }
            if let Some(leaks) = s.leaks { parts.push(format!("漏怪 {leaks}")); }
            if let Some(skips) = s.story_skips.filter(|n| *n > 0) {
                parts.push(format!("原生跳过请求 {skips} 次"));
            }
            parts.join(" · ")
        } else {
            "已识别游戏客户端 · 尚未发起任务".into()
        };
        let selected_speed = ui.speed.unwrap_or(4);
        let colors = self.appearance.palette();
        let mut out = card(cx, "客户端演习 · 测试版",
            "开始等待后，请在游戏中手动进入对应演习。复验沿用本局倍速。")
            .child(div().flex().flex_wrap().gap_2().items_center()
                .rounded(px(18.)).px_4().py_3().bg(colors.secondary_container)
                .child(div().text_sm().text_color(colors.on_secondary_container).child(detail))
                .when(!connected, |bar| bar.child(
                    button("client-solve-launch", "前往启动游戏", false, !ui.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Launch, cx)))))
                .when(connected, |bar| bar.child(
                    button("client-solve-check", "刷新进度", false, !ui.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.client_solver_action(Action::Status, cx)))))
                .when(connected && (active || ui.error.is_some()), |bar| bar.child(
                    button("client-solve-stop", "停止", false, !ui.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.client_solver_action(Action::Stop, cx))))));
        if !active {
            let stage = self.row("关卡", Field::Stage, None, cx);
            let speeds = menu_with_trigger(
                button("client-speed", format!("倍速 {selected_speed}×"), false, !ui.busy),
                [2, 4, 8, 16, 32].into_iter().map(|speed| (speed, format!("{speed}×"), !ui.busy)).collect(),
                Some(selected_speed),
                cx,
                |this, speed, _, _| this.client_solver.speed = Some(speed),
            );
            out = out.child(stage)
                .child(div().flex().flex_wrap().gap_2().items_center()
                    .child(speeds)
                    .child(choice(button("client-solve-difficulty",
                        if ui.hard { "突袭" } else { "普通" }, false, !ui.busy), ui.hard, cx)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.client_solver.hard = !this.client_solver.hard;
                            cx.notify();
                        })))
                    .child(choice(button("client-solve-skip",
                        if ui.skip_story { "已开启跳过剧情" } else { "跳过可跳剧情" }, false, !ui.busy), ui.skip_story, cx)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.client_solver.skip_story = !this.client_solver.skip_story;
                            cx.notify();
                        }))))
                .when(selected_speed > 4, |page| page.child(div().text_sm().text_color(colors.warning)
                    .child("高倍速可能错过操作时机，遇到问题请降低倍速。")))
                .child(div().text_sm().text_color(colors.muted)
                    .child("请启用「战斗」插件，停用 MAA、战斗时间线、训练及随机序列编辑。"))
                .child(button("client-solve-start", "开始等待演习", true, connected && !ui.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.client_solver_action(Action::Start, cx))));
        }
        if state.is_some_and(|s| s.can_verify == Some(true)) {
            out = out.child(div().flex().flex_wrap().gap_2()
                .child(button("client-solve-verify", format!("{}× 复验", state.and_then(|s| s.requested_speed).unwrap_or(2)), false, connected && !ui.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.client_solver_action(Action::Verify, cx))))
                .child("保留演习结算画面。复验会原地重开这场演习。"));
        }
        if let Some(error) = ui.error.as_ref().or_else(|| state.and_then(|s| s.reason.as_ref())) {
            let message = if error.contains("requires synced local private server") {
                "请先让游戏登录本机私服并同步存档。".to_owned()
            } else if error.contains("disable competing battle plugins") {
                "检测到其他战斗插件仍在启用。停用 MAA、战斗时间线、训练及随机序列编辑后，从头进入演习。".to_owned()
            } else if error.contains("battle plugin must be enabled") {
                "请先启用游戏内的「战斗」插件，再重试。".to_owned()
            } else if error.contains("running client process does not match") {
                "客户端已切换；请返回开始游戏页重新检测。".to_owned()
            } else {
                error.clone()
            };
            out = out.child(message);
        }
        out
    }
}
