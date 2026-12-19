use crate::{Desktop, Field, backend, path_text, reports::Report, tasks::TaskCommand};
use anyhow::{Context as _, Result, ensure};
use gpui::{App, Context};

#[derive(Clone, Copy)]
pub(crate) enum Tool {
    Plan,
    ProvePlan,
    History,
    HistoryCheck,
    AssetAudit,
    PrepareResources,
    BuildTools,
    BuildClientBridge,
}

impl Desktop {
    pub(crate) fn prepare_tool(&mut self, tool: Tool, cx: &App) -> Result<TaskCommand> {
        match tool {
            Tool::Plan | Tool::ProvePlan => self.plan_command(matches!(tool, Tool::ProvePlan)),
            Tool::History => self.history_list_command(),
            Tool::HistoryCheck => self.history_check_command(cx),
            Tool::AssetAudit => self.asset_audit_command(cx),
            Tool::PrepareResources => self.prepare_resources_command(cx),
            Tool::BuildTools => self.build_command("tools"),
            Tool::BuildClientBridge => self.build_command("client-bridge"),
        }
    }

    fn build_command(&self, kind: &str) -> Result<TaskCommand> {
        ensure!(self.service.is_none(), "请先正常停服再构建");
        let mut cmd = backend::desktop_job(&self.repo, "maintenance")?;
        cmd.args(["-Kind", kind]);
        Ok(TaskCommand::build(
            cmd,
            backend::report_dir(&self.repo, "build")?,
        ))
    }

    fn prepare_resources_command(&self, cx: &App) -> Result<TaskCommand> {
        ensure!(self.service.is_none(), "请先正常停服，再准备本机资源。");
        let default_root = self.using_default_resource_root(cx);
        ensure!(backend::tool_binary(&self.repo, "data-package")?.is_file(), "缺少资源准备工具，请先在「项目维护」构建服务与工具。");
        let mut command = backend::tool_command(
            &self.repo, if default_root { "server" } else { "data-package" }, &["tmp", "gpui-build"],
        )?;
        let (game, version) = self.resource_installation(cx).context("请先识别游戏目录和客户端版本。")?;
        let (_, assets) = self.installed_resource_versions(cx).context("请重新检测游戏资源版本。")?;
        if default_root {
            command.args(["--config", "config/dtnext.toml", "--prepare-resources", "--resource-game-dir", &game]);
        } else {
            let root = backend::local(&self.value(Field::ReleaseRoot, cx))?;
            ensure!(self.resources.scanned_root.as_ref() == Some(&root)
                && self.resources.registry.root.as_ref() == Some(&root), "请先扫描并保存资源库目录。");
            command.args(["prepare", "--config", "config/resources.toml", "--game-dir", &game, "--library-root"])
                .arg(path_text(&root));
        }
        command.args(["--installed-client-version", &version, "--expect-res-version", assets]);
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
            let mut cmd = backend::desktop_job(&self.repo, "profile-copy")?;
            cmd.args(["-SourceKind", kind, "-ReleaseId", release]);
            if self.profiles.active().template.maxed() {
                cmd.arg("-Maxed");
            }
            Ok(TaskCommand::mutation(
                cmd,
                backend::report_dir(&self.repo, "profile-copy")?,
            ).with_report(Report::OnSuccess(Self::apply_copied_save)))
        })();
        self.start_task(result, cx);
    }

    pub(crate) fn client_action(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let private = matches!(action, "private" | "configure-private");
        if private && self.profiles.active_slot().is_none() {
            self.open_first_save_editor(cx);
            return;
        }
        let game = self.require_game_directory(cx);
        self.launch.starting(action);
        let result = (|| -> Result<_> {
            let path = game?;
            if private && !self.launch.resource_pinned {
                self.select_matching_resource(cx);
                let (client, assets) = self.installed_resource_versions(cx)
                    .context("请先重新检测游戏安装，以核对已安装的资源版本。")?;
                let release = self.release()?;
                ensure!(release.client == client && release.assets == assets,
                    "所选发布与已安装的 PC {client} / {assets} 不匹配。请选择匹配版本或跟随游戏目录。");
            }
            if private && self.service.is_none() {
                self.local_service(cx);
                if self.service.is_none() {
                    anyhow::bail!("{}", self.service_status);
                }
            }
            let mut cmd = backend::desktop_job(&self.repo, "client-action")?;
            cmd.args(["-Action", action]);
            cmd.arg("-GameDir").arg(path_text(&path));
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
                .arg(path_text(&s.work))
                .arg("-ServiceLog")
                .arg(path_text(&s.log));
                if s.initial_materialization_pending() {
                    cmd.arg("-InitialMaterialization");
                }
                if !self.launch.resource_pinned {
                    cmd.arg("-RequireInstalledResourceMatch");
                }
            }
            Ok(TaskCommand::mutation(
                cmd,
                backend::report_dir(&self.repo, "client")?,
            ).with_report(Report::OnSuccess(Self::receive_client_action)))
        })();
        self.start_client_job(result, cx);
    }
}
