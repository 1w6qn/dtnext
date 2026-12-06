use crate::{Desktop, Field, backend, history_key, path_text, reports::Report, tasks::TaskCommand};
use anyhow::{Context as _, Result, ensure};
use gpui::{App, Context};

#[derive(Clone, Copy)]
pub(crate) enum Tool {
    Solve,
    Plan,
    History,
    HistoryCheck,
    AssetAudit,
    PrepareResources,
    BuildTools,
    BuildSolver,
}

impl Desktop {
    pub(crate) fn prepare_tool(&mut self, tool: Tool, cx: &App) -> Result<TaskCommand> {
        match tool {
            Tool::Solve => self.solve_command(cx),
            Tool::Plan => self.plan_command(cx),
            Tool::History => self.history_list_command(),
            Tool::HistoryCheck => self.history_check_command(cx),
            Tool::AssetAudit => self.asset_audit_command(cx),
            Tool::PrepareResources => self.prepare_resources_command(cx),
            Tool::BuildTools => self.build_command("tools"),
            Tool::BuildSolver => self.build_command("solver"),
        }
    }

    fn build_command(&self, kind: &str) -> Result<TaskCommand> {
        ensure!(self.service.is_none(), "请先正常停服再构建");
        let mut cmd = backend::desktop_script(&self.repo, "gpui/maintenance.ps1")?;
        cmd.args(["-Kind", kind]);
        Ok(TaskCommand::build(
            cmd,
            backend::report_dir(&self.repo, "build")?,
        ))
    }

    fn solve_command(&self, cx: &App) -> Result<TaskCommand> {
        let release = self.release()?;
        let stage = self.value(Field::Stage, cx);
        let roster = backend::local(&self.value(Field::Roster, cx))?;
        let levels = backend::local(&self.value(Field::Levels, cx))?;
        let worker = backend::local(&self.value(Field::Worker, cx))?;
        let scratch = backend::local(&self.value(Field::Scratch, cx))?;
        let budget = self
            .value(Field::Budget, cx)
            .parse()
            .context("候选上限须为 1–24 的整数")?;
        let seed = self
            .value(Field::Seed, cx)
            .parse()
            .context("种子须为 32 位整数")?;
        let solve = backend::Solve {
            stage: &stage,
            roster: &roster,
            levels: &levels,
            worker: &worker,
            scratch: &scratch,
            goal: if self.perfect { "perfect" } else { "clear" },
            budget,
            seed,
        };
        let args = backend::solve_args(release, &solve)?;
        let mut cmd = backend::tool_command(
            &self.repo,
            "battle-solver",
            &["tmp", "temp"],
        )?;
        let dir = backend::report_dir(&self.repo, "battle-solver")?;
        cmd.args(args)
            .arg("--native-output")
            .arg(path_text(&dir.join("native")))
            .arg("--json");
        backend::scratch_environment(&mut cmd, &scratch);
        Ok(TaskCommand::json(cmd, dir, Report::Solver))
    }

    fn plan_command(&self, cx: &App) -> Result<TaskCommand> {
        let mut cmd = backend::tool_command(
            &self.repo,
            "base-plan",
            &["tmp", "temp"],
        )?;
        let save = backend::local(&self.value(Field::Save, cx))?;
        ensure!(save.is_file(), "请选择存档 JSON 文件");
        cmd.arg("--save")
            .arg(save)
            .arg("--package")
            .arg(&self.release()?.package);
        let plan = self.value(Field::Plan, cx);
        if !plan.is_empty() {
            cmd.arg("--config").arg(backend::local(&plan)?);
        }
        Ok(TaskCommand::json(
            cmd,
            backend::report_dir(&self.repo, "base-plan")?,
            Report::Planner,
        ))
    }

    fn prepare_resources_command(&self, cx: &App) -> Result<TaskCommand> {
        ensure!(self.service.is_none(), "请先正常停服，再准备本机资源。");
        ensure!(self.using_default_resource_root(cx), "此按钮只准备 DTNext 默认资源库。");
        ensure!(backend::tool_binary(&self.repo, "data-package")?.is_file(), "缺少资源准备工具，请先在「项目维护」构建服务与工具。");
        let mut command = backend::tool_command(
            &self.repo, "server", &["tmp", "gpui-build"],
        )?;
        let (game, version) = self.resource_installation(cx).context("请先识别游戏目录和客户端版本。")?;
        command.args(["--config", "config/dtnext.toml", "--prepare-resources",
            "--resource-game-dir", &game, "--installed-client-version", &version]);
        Ok(TaskCommand::json(
            command,
            backend::report_dir(&self.repo, "prepare-resources")?,
            Report::OnSuccess(Self::receive_resource_preparation),
        ))
    }

    fn asset_audit_command(&self, cx: &App) -> Result<TaskCommand> {
        let release = self.release()?;
        let release_root = release
            .package
            .ancestors()
            .nth(4)
            .context("资源发布目录层级不完整")?;
        let profile = self.value(Field::AssetProfile, cx);
        let profile = if profile.is_empty() {
            None
        } else {
            let path = backend::local(&profile)?;
            ensure!(path.is_file(), "请选择已有的分发 TOML");
            Some(path)
        };
        let mut cmd =
            backend::tool_command(&self.repo, "server", &["tmp", "temp"])?;
        let dir = backend::report_dir(&self.repo, "asset-audit")?;
        let config = dir.join("audit.toml");
        std::fs::write(
            &config,
            format!(
                "[resource_update]\nroot = {}\nrequired = true\non_start = false\n\n[asset_distribution]\nmode = \"current\"\nplatform = \"windows\"\nregion = \"cn\"\n",
                serde_json::to_string(&path_text(release_root))?
            ),
        )?;
        cmd.arg("--config").arg(path_text(&config)).args([
            "--resource-release",
            &release.id,
            "--check-asset-distribution",
            "--asset-conflicts",
        ]);
        if let Some(profile) = profile {
            cmd.arg("--asset-profile").arg(path_text(&profile));
        }
        Ok(TaskCommand::json(cmd, dir, Report::Preview))
    }

    pub(crate) fn copy_old_profile(&mut self, kind: &str, release: &str, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.service.is_some() {
            return;
        }
        if !self.profiles.active().legacy() || self.profile_error.is_some() {
            return;
        }
        self.task_details = true;
        let result = (|| -> Result<_> {
            let mut cmd = backend::desktop_script(&self.repo, "gpui/profile-copy.ps1")?;
            cmd.args(["-SourceKind", kind, "-ReleaseId", release]);
            if self.profiles.active().template.maxed() {
                cmd.arg("-Maxed");
            }
            Ok(TaskCommand::mutation(
                cmd,
                backend::report_dir(&self.repo, "profile-copy")?,
            ))
        })();
        self.start_task(result, cx);
    }

    pub(crate) fn client_action(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let private = matches!(action, "private" | "configure-private");
        let input = self.value(Field::GameDir, cx);
        let game = self.launch.checked_directory(&input).unwrap_or(input);
        self.launch.starting(action);
        let result = (|| -> Result<_> {
            let path = (!game.is_empty())
                .then(|| backend::local(&game))
                .transpose()?;
            if private && self.service.is_none() {
                self.local_service(cx);
                if self.service.is_none() {
                    anyhow::bail!("{}", self.service_status);
                }
            }
            let mut cmd = backend::desktop_script(&self.repo, "gpui/client-action.ps1")?;
            cmd.args(["-Action", action]);
            if let Some(path) = path {
                cmd.arg("-GameDir").arg(path_text(&path));
            }
            if private {
                let s = self
                    .service
                    .as_ref()
                    .filter(|s| !s.stopping)
                    .context("服务尚未就绪")?;
                let r = self.release()?;
                cmd.args([
                    "-ServiceId",
                    &s.id().to_string(),
                    "-Port",
                    &s.game_port.to_string(),
                    "-ClientVersion",
                    &r.client,
                    "-ResourceVersion",
                    &r.assets,
                    "-ServiceWork",
                ])
                .arg(path_text(&s.work));
            }
            if matches!(action, "enable-plugin" | "disable-plugin") {
                let plugin = self.value(Field::PluginId, cx);
                ensure!(history_key(&plugin), "请输入允许切换的内置插件 ID");
                cmd.args(["-Plugin", &plugin]);
            }
            Ok(TaskCommand::mutation(
                cmd,
                backend::report_dir(&self.repo, "client")?,
            ).with_report(Report::OnSuccess(Self::receive_client_action)))
        })();
        self.start_client_job(result, cx);
    }
}
