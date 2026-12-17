//! Separate sealed practice from live discovery. All control requests for a
//! sealed run are bound to one PID, digest and unique attempt, including Stop.
use super::*;
use crate::{
    pages::battle_plan::{Practice, Tab},
    window::secondary_menu,
};
use sha2::{Digest, Sha256};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Check,
    Arm,
    Status,
    Verify,
    Stop,
}
impl Job {
    fn key(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Arm => "arm",
            Self::Status => "status",
            Self::Verify => "verify",
            Self::Stop => "stop",
        }
    }
}

pub(super) struct Bound {
    plan: Practice,
    team: u8,
    token: Option<Ticket>,
}
#[derive(Clone)]
struct Ticket {
    pid: u32,
    team: u8,
    bytes: Arc<Vec<u8>>,
    id: String,
    attempt: String,
}
impl Ticket {
    fn prepare(plan: &Practice, pid: u32, team: u8) -> Result<Self> {
        let bytes = plan.seal()?;
        let id = format!("{:x}", Sha256::digest(&bytes));
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos();
        let attempt = format!(
            "{:x}",
            Sha256::digest(format!("{}:{pid}:{team}:{id}:{stamp}", std::process::id()))
        );
        Ok(Self {
            pid,
            team,
            bytes: Arc::new(bytes),
            id,
            attempt,
        })
    }
    fn request(&self, repo: &Path, tool: &BridgeTool, job: Job) -> Result<State> {
        let mut args = vec![
            "plan".to_owned(),
            job.key().to_owned(),
            "--plan-id".to_owned(),
            self.id.clone(),
            "--attempt-id".to_owned(),
            self.attempt.clone(),
            "--team".to_owned(),
            self.team.to_string(),
        ];
        if job == Job::Arm {
            args.extend([
                "--speed".into(),
                "2".into(),
                "--ticks".into(),
                "18000".into(),
            ]);
        }
        let payload = matches!(job, Job::Check | Job::Arm).then_some(self.bytes.as_slice());
        let result = command(repo, tool, self.pid, &args, payload)?;
        ensure!(
            result.plan_id.as_ref() == Some(&self.id),
            "演习结果来自另一份方案，已拒绝"
        );
        if job != Job::Check
            && !(job == Job::Arm
                && matches!(result.status.as_str(), "formation_pending" | "blocked"))
        {
            ensure!(
                result.attempt_id.as_ref() == Some(&self.attempt),
                "演习进程或尝试已变化，请重新核对"
            );
        }
        Ok(result)
    }
}

impl Desktop {
    pub(crate) fn open_sealed_practice(&mut self, plan: Practice, cx: &mut Context<Self>) {
        let s = &mut self.client_solver;
        if s.busy || s.state.as_ref().is_some_and(State::active) {
            self.reject_plan_edit("已有客户端演习或核对任务，先查看其状态。", cx);
            return;
        }
        s.revision = s.revision.wrapping_add(1);
        s.bound = Some(Bound {
            plan,
            team: 1,
            token: None,
        });
        s.error = None;
        s.state = None;
        self.battle.tab = Tab::Practice;
        self.workspace.report = None;
        cx.notify();
    }

    pub(super) fn refresh_bound(&mut self, cx: &mut Context<Self>) {
        if self.client_solver.state.as_ref().is_some_and(State::active) {
            self.plan_request(Job::Status, cx);
        }
    }

    fn plan_request(&mut self, job: Job, cx: &mut Context<Self>) {
        if self.client_solver.busy {
            return;
        }
        let Some(binding) = &self.client_solver.bound else {
            return;
        };
        let prepared = (|| -> Result<_> {
            let (pid, game_dir) = self
                .inspected_running_client(cx)
                .context("先连接已检测的本机客户端。")?;
            if matches!(job, Job::Check | Job::Arm) {
                binding.plan.validate(self, cx)?;
            }
            if job == Job::Arm {
                ensure!(
                    self.client_solver
                        .state
                        .as_ref()
                        .is_some_and(|s| s.status == "formation_ready"),
                    "请先通过原生编队核对。"
                );
            }
            let token = if job == Job::Check {
                None
            } else {
                let token = binding.token.clone().context("请重新核对阵容")?;
                ensure!(
                    token.pid == pid && token.team == binding.team,
                    "客户端进程或编队已变更，请重新核对。"
                );
                Some(token)
            };
            Ok((pid, game_dir, token, binding.plan.clone(), binding.team))
        })();
        let (pid, game_dir, mut token, plan, team) = match prepared {
            Ok(data) => data,
            Err(e) => {
                self.client_solver.error = Some(format!("{e:#}"));
                cx.notify();
                return;
            }
        };
        let s = &mut self.client_solver;
        if job == Job::Check {
            s.state = None;
            if let Some(binding) = s.bound.as_mut() {
                binding.token = None;
            }
        }
        s.pid = Some(pid);
        s.busy = true;
        s.error = None;
        s.revision = s.revision.wrapping_add(1);
        let revision = s.revision;
        let repo = self.repo.clone();
        let executor = cx.background_executor().clone();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let mut operation = job;
            let mut tool: Option<BridgeTool> = None;
            loop {
                let (repo, game_dir, plan, previous, cached) = (
                    repo.clone(),
                    game_dir.clone(),
                    plan.clone(),
                    token.clone(),
                    tool.clone(),
                );
                let result: Result<_> = executor
                    .spawn(async move {
                        let bridge = match cached {
                            Some(bridge) => bridge,
                            None => resolve_tool(&repo, &game_dir)?,
                        };
                        let ticket = match previous {
                            Some(ticket) => ticket,
                            None => Ticket::prepare(&plan, pid, team)?,
                        };
                        let state = ticket.request(&repo, &bridge, operation)?;
                        Ok((bridge, ticket, state))
                    })
                    .await;
                let Ok(keep) = weak.update(cx, |ui, cx| {
                    if ui.client_solver.revision != revision || ui.client_solver.bound.is_none() {
                        return false;
                    }
                    ui.client_solver.busy = false;
                    let current = ui
                        .inspected_running_client(cx)
                        .is_some_and(|(id, _)| id == pid);
                    let state = &mut ui.client_solver;
                    if !current {
                        state.state = None;
                        state.error = Some("当前游戏进程已变更，本次核对不再有效。".into());
                        cx.notify();
                        return false;
                    }
                    let keep = match result {
                        Ok((bridge, ticket, observed)) => {
                            let active = observed.active();
                            tool = Some(bridge);
                            token = Some(ticket.clone());
                            if let Some(binding) = &mut state.bound {
                                binding.token = Some(ticket);
                            }
                            state.state = Some(observed);
                            state.error = None;
                            active
                        }
                        Err(error) => {
                            state.error = Some(format!("{error:#}"));
                            if operation == Job::Arm {
                                if let Some(existing) = &mut state.state {
                                    existing.status = "arm_unknown".into();
                                }
                            }
                            false
                        }
                    };
                    cx.notify();
                    keep
                }) else {
                    break;
                };
                if !keep {
                    break;
                }
                executor.timer(Duration::from_secs(1)).await;
                if !matches!(
                    weak.update(cx, |ui, cx| {
                        ui.page == Page::Solve
                            && ui.battle.tab == Tab::Practice
                            && ui.client_solver.revision == revision
                            && ui
                                .inspected_running_client(cx)
                                .is_some_and(|(id, _)| id == pid)
                    }),
                    Ok(true)
                ) {
                    break;
                }
                operation = Job::Status;
            }
        })
        .detach();
    }

    pub(super) fn render_bound(&self, binding: &Bound, cx: &Context<Self>) -> Div {
        let s = &self.client_solver;
        let current = s.state.as_ref();
        let running = current.is_some_and(|state| state.active() || state.status == "arm_unknown");
        let ready = current.is_some_and(|state| state.status == "formation_ready");
        let confirmed = current.is_some_and(|state| {
            state.status == "replayed_match"
                && state.verified == Some(true)
                && state.goal_met == Some(true)
                && state.first_divergence.is_none()
        });
        let caption = if s.busy {
            "正在核对演习回执…"
        } else if confirmed {
            "原生复验匹配 · 已核对操作和结算"
        } else if let Some(state) = current {
            match state.status.as_str() {
                "formation_ready" => "本机编队核对通过，尚未开战",
                "formation_pending" => "等待原生编队就绪",
                "arm_unknown" => "未收到布置回执，请先刷新，勿重复布置",
                "replayed_match" => "收到复演结果，但缺少完整成功凭据",
                _ => state.caption(),
            }
        } else {
            "尚未核对 · 模型结果不代表实机通关"
        };
        let plan = &binding.plan;
        let mut view=card(cx,format!("{} · 原方案演习 · {} 步",plan.stage,plan.steps),
            format!("PC {} · {} · {}",plan.client,plan.assets,plan.roster))
            .child("在本机私服进入对应关卡的演习编队页，选好下方队伍，启用战斗插件并停用 MAA 等操作插件。只核对，不替你换人。")
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(secondary_menu("practice-team",format!("队伍 {}",binding.team),
                    (1..=4u8).map(|team|(team,format!("队伍 {team}"),!running&&!s.busy)).collect(),
                    Some(binding.team),cx,|ui,team,_,cx|{
                        if let Some(binding)=ui.client_solver.bound.as_mut() {
                            binding.team=team;binding.token=None;
                        }
                        ui.client_solver.state=None;ui.client_solver.error=None;cx.notify();
                    }))
                .child(button("practice-preflight","复演并核对阵容",true,!running&&!s.busy)
                    .on_click(cx.listener(|ui,_,_,cx|ui.plan_request(Job::Check,cx))))
                .child(button("practice-arm","按原方案等待演习",false,ready&&!s.busy)
                    .on_click(cx.listener(|ui,_,_,cx|ui.plan_request(Job::Arm,cx)))))
            .child("布置后手动进入演习。只执行这份计划，2× 速度，单步容许 6 帧；版本取自安装检测，客户端会二次核对关卡与阵容。")
            .child(caption);
        if let Some(state) = current {
            if let Some(detail) = &state.first_divergence {
                let step = detail["actionIndex"].as_u64();
                let label = step.map_or_else(|| "入场或结算".to_string(), |n| format!("第 {n} 步"));
                let at = detail["tick"]
                    .as_u64()
                    .map_or_else(String::new, |n| format!(" · 第 {n} 帧"));
                let reason = detail["reason"]
                    .as_str()
                    .unwrap_or("请核对当前编队和资源版本")
                    .chars()
                    .take(360)
                    .collect::<String>();
                view = view.child(format!("首处分歧：{label}{at} · {reason}"));
                if let Some(index) = step.filter(|n| (1..=plan.steps as u64).contains(n)) {
                    let plan = plan.clone();
                    view = view.child(
                        button("practice-locate", "回到这一步", false, !running && !s.busy)
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.jump_to_practice_step(&plan, index as usize, cx)
                            })),
                    );
                }
            } else if let Some(reason) = &state.reason {
                view = view.child(reason.clone());
            }
            if state.attempt_id.is_some() || state.status == "arm_unknown" {
                view = view.child(format!(
                    "已记录 {} / {} 步 · 漏敌 {}",
                    state.operations.as_ref().map_or(0, Vec::len),
                    plan.steps,
                    state
                        .leaks
                        .map_or_else(|| "待回执".into(), |n| n.to_string())
                ));
            }
        }
        if let Some(error) = &s.error {
            view = view.child(error.clone());
        }
        view.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button(
                        "practice-refresh",
                        "刷新",
                        false,
                        !s.busy && binding.token.is_some() && !ready,
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.plan_request(Job::Status, cx))),
                )
                .child(
                    button("practice-stop", "停止演习操作", false, !s.busy && running)
                        .on_click(cx.listener(|ui, _, _, cx| ui.plan_request(Job::Stop, cx))),
                )
                .child(
                    button(
                        "practice-verify",
                        "结算页原生复验",
                        false,
                        !s.busy && current.is_some_and(|v| v.can_verify == Some(true)),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.plan_request(Job::Verify, cx))),
                )
                .child(
                    button(
                        "practice-exit",
                        "退出原方案模式",
                        false,
                        !s.busy && !running,
                    )
                    .on_click(cx.listener(|ui, _, _, cx| {
                        let s = &mut ui.client_solver;
                        s.revision = s.revision.wrapping_add(1);
                        s.state = None;
                        s.bound = None;
                        s.error = None;
                        cx.notify();
                    })),
                ),
        )
    }
}
