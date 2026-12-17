use super::*;

/// Only this process-owned snapshot can become an executable candidate.
/// Opening arbitrary JSON through the replay browser does not create one.
#[derive(Clone)]
pub(crate) struct Practice {
    request: Request,
    repo: PathBuf,
    file: PathBuf,
    identity: Value,
    fingerprint: Value,
    pub stage: String,
    pub client: String,
    pub assets: String,
    pub roster: String,
    pub steps: usize,
    locked: usize,
}

impl Practice {
    pub(crate) fn seal(&self) -> Result<Vec<u8>> {
        let output = self
            .request
            .command(&self.repo, Some(&self.file))?
            .arg("--practice")
            .output()
            .context("本机复演工具不可用")?;
        if !output.status.success() {
            let message = String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(480)
                .collect::<String>();
            anyhow::bail!("封存失败：{message}");
        }
        ensure!(output.stdout.len() <= 1024 * 1024, "复演结果异常");
        let report: Value = dtnext_json::from_slice(&output.stdout)?;
        let v = &report["practice"];
        ensure!(
            report["identity"] == self.identity
                && report["fingerprint"] == self.fingerprint
                && report["client_verified"] == false
                && report["verified"] == true
                && v["format"] == "dtnext-practice-v1"
                && v["stageId"] == self.identity["stage"]
                && v["clientVersion"] == self.client
                && v["resVersion"] == self.assets
                && v["actions"]
                    .as_array()
                    .is_some_and(|a| a.len() == self.steps),
            "复演结果与所选方案、版本或操作序列不符"
        );
        let bytes = serde_json::to_vec(v)?;
        ensure!(bytes.len() <= 262144, "演习输入超过 256 KiB");
        Ok(bytes)
    }
    pub(crate) fn validate(&self, ui: &Desktop, cx: &Context<Desktop>) -> Result<()> {
        let run = ui.battle.current().context("离线方案已关闭")?;
        ensure!(
            run.fingerprint == self.fingerprint
                && run.identity == self.identity
                && ui
                    .value(Field::Stage, cx)
                    .eq_ignore_ascii_case(&self.request.stage),
            "关卡或方案已更改，请重新从部署图进入"
        );
        let release = ui.release()?;
        let (client, assets) = ui
            .installed_resource_versions(cx)
            .context("请先检测本机客户端、资源版本及连接状态")?;
        ensure!(
            release.id == self.request.release
                && client == self.client
                && assets == self.assets
                && release.client == self.client
                && release.assets == self.assets
                && self.identity["version"] == self.assets,
            "所选资源或游戏已更新，请按同一版本重新生成方案"
        );
        ensure!(
            ui.inspected_running_client(cx).is_some(),
            "请先连接已检测的本机客户端"
        );
        let (label, value) = ui.local_planning_roster().context("请先刷新所选本机存档")?;
        let snapshot = self.request.snapshot.as_deref().context("缺少原编队快照")?;
        ensure!(
            label == self.request.source && *snapshot == serde_json::to_vec(&value)?,
            "存档或阵容已更改，请重新生成方案"
        );
        Ok(())
    }
}

impl Desktop {
    pub(crate) fn go_to_practice(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Solve || self.tasks.busy() {
            return;
        }
        let candidate = (|| -> Result<Practice> {
            let run = self.battle.current().context("先生成部署图")?;
            ensure!(
                run.request.pool == Pool::Save
                    && !run.request.rogue
                    && run.raw["model_clear"] == true,
                "请用所选存档生成已通过模型的普通关卡方案，试算或诊断不能提交。"
            );
            let release = self.release()?;
            ensure!(
                release.id == run.request.release,
                "已切换资源，请先重新生成方案"
            );
            let p = &run.raw["plan"];
            let count = |v: &Value| v.as_array().map_or(0, Vec::len);
            let locked = count(&p["observation"]["committed"]) + count(&p["observation"]["skills"]);
            let steps = count(&p["actions"]) + count(&p["skills"]) + locked;
            ensure!((1..=128).contains(&steps), "演习仅支持 1–128 个已验证操作");
            let roster = run.raw["guide"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|op| op["name"].as_str())
                .collect::<Vec<_>>()
                .join("、");
            Ok(Practice {
                request: run.request.clone(),
                repo: self.repo.clone(),
                file: run.file.clone(),
                identity: run.identity.clone(),
                fingerprint: run.fingerprint.clone(),
                client: release.client.clone(),
                assets: release.assets.clone(),
                stage: run.request.stage.clone(),
                roster: if locked == 0 {
                    roster
                } else {
                    format!("{roster}（另有已锁定开局）")
                },
                steps,
                locked,
            })
        })();
        match candidate {
            Err(e) => self.reject_plan_edit(&format!("{e:#}"), cx),
            Ok(plan) => self.open_sealed_practice(plan, cx),
        }
    }
    pub(crate) fn jump_to_practice_step(
        &mut self,
        plan: &Practice,
        step: usize,
        cx: &mut Context<Self>,
    ) {
        if self
            .battle
            .current()
            .is_none_or(|r| r.fingerprint != plan.fingerprint)
        {
            return;
        }
        self.battle.tab = Tab::Offline;
        self.battle.step = step.saturating_sub(plan.locked + 1);
        self.show_current(cx);
        if step <= plan.locked {
            self.reject_plan_edit("首处分歧在锁定开局内，请解锁后从该段重做。", cx);
        }
    }
}
