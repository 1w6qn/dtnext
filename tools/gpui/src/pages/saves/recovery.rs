//! Desktop recovery always targets a new slot first. Only a separately opened
//! and successfully read test copy unlocks a later rescue-backed replacement.
use super::*;
use crate::pages::remote_launch::LaunchTarget;
use crate::window::secondary_menu;
use serde_json::json;

#[derive(Default)]
pub(super) struct Recovery {
    slot: String,
    entries: Vec<Entry>,
    selected: usize,
    pending: Option<Value>,
    pending_revision: u64,
    trial: Option<String>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    id: String,
    kind: String,
    created_at: i64,
    checksum: String,
    package_hash: Option<String>,
    snapshot_seq: Option<u64>,
    size: u64,
}

impl Entry {
    fn valid(&self) -> bool {
        (self.kind == "cold" || self.kind == "live")
            && self
                .id
                .strip_prefix(&format!("{}-", self.kind))
                .is_some_and(|id| hex_token(id, 32))
            && hex_token(&self.checksum, 64)
            && self.size <= 8 * 1024 * 1024
            && self
                .package_hash
                .as_deref()
                .is_none_or(|p| hex_token(p, 64))
    }
    fn title(&self) -> String {
        let kind = if self.kind == "live" {
            "在线"
        } else {
            "停服"
        };
        let time = DateTime::from_timestamp(self.created_at, 0)
            .map(|t| {
                t.with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|| "未知时间".to_owned());
        format!(
            "{time} · {kind} · {} KiB · #{}",
            self.size.div_ceil(1024),
            &self.checksum[..6]
        )
    }
}

impl Desktop {
    pub(super) fn recovery_package(&self) -> Option<&str> {
        self.release()
            .ok()?
            .package
            .file_name()?
            .to_str()
            .filter(|v| hex_token(v, 64))
    }

    fn recover(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.page != Page::Backups {
            return;
        }
        let command = (|| -> Result<_> {
            ensure!(
                self.connections.target == LaunchTarget::Local && self.profile_error.is_none(),
                "请先选回本机私服，并核对当前存档"
            );
            ensure!(self.service.is_none(), "请先在服务页正常停服");
            let slot = self.profiles.active();
            let work = slot.work_dir(&self.repo);
            ensure!(
                work.is_dir() && work.canonicalize()? == work,
                "本机档位未创建或目录无效"
            );
            slot.ensure_not_hosted(&self.repo)?;
            let mut plan = json!({"action":action,"slot":slot.id,"maxed":slot.template.maxed()});
            if action == "stage" {
                ensure!(
                    self.saves.recovery.slot == slot.id,
                    "存档已改变，请重新读取备份"
                );
                let row = self
                    .saves
                    .recovery
                    .entries
                    .get(self.saves.recovery.selected)
                    .context("请先选择备份")?;
                let package = self.recovery_package().context("请先选择匹配的资源")?;
                ensure!(
                    row.valid() && row.package_hash.as_deref() == Some(package),
                    "请先核对原包指纹"
                );
                let new_id = self.profiles.fresh_slot_id(&self.repo)?;
                ensure!(
                    !self
                        .repo
                        .join("run/native-gpui/service/shared")
                        .join(&new_id)
                        .try_exists()?,
                    "候选副本目录已存在，已阻止覆盖"
                );
                plan["package"] = json!(package);
                plan["copy"] = json!(new_id);
                plan["backup"] = json!(row.id);
                plan["checksum"] = json!(row.checksum);
            }
            let mut cmd = backend::tool_command(&self.repo, "server", &["tmp", "gpui-build"])?;
            cmd.current_dir(&work)
                .arg("--desktop-snapshot")
                .arg(serde_json::to_string(&plan)?);
            let dir = backend::report_dir(&self.repo, "desktop-recovery")?;
            let report = Report::OnSuccess(Self::recovery_receipt);
            self.saves.recovery.pending_revision = self.profiles.revision();
            self.saves.recovery.pending = Some(plan);
            self.saves.receipt = None;
            Ok(if action == "list" {
                TaskCommand::json(cmd, dir, report)
            } else {
                TaskCommand::mutation(cmd, dir).with_report(report)
            })
        })();
        self.start_task(command, cx);
    }

    fn recovery_receipt(&mut self, reply: &Value) -> Result<Vec<String>> {
        let pending = self
            .saves
            .recovery
            .pending
            .take()
            .context("无对应备份任务")?;
        let current = self.profiles.active();
        ensure!(
            self.service.is_none()
                && self.connections.target == LaunchTarget::Local
                && reply["schema"] == 1
                && reply["slot"] == current.id
                && reply["slot"] == pending["slot"]
                && reply["action"] == pending["action"],
            "回执与当前存档不符，未修改存档清单"
        );
        let name = current.name.clone();
        let id = current.id.clone();
        let message = if pending["action"] == "stage" {
            let receipt = &reply["trial"];
            ensure!(
                receipt["schema"] == 1
                    && receipt["source"] == id
                    && receipt["partitions"].as_u64().is_some_and(|n| n > 0)
                    && ["copy", "package", "backup", "checksum"]
                        .iter()
                        .all(|key| receipt[*key] == pending[*key])
                    && receipt["package"].as_str() == self.recovery_package(),
                "测试副本回执不匹配，未登记"
            );
            let copy = pending["copy"].as_str().context("缺少预期副本编号")?.to_owned();
            ensure!(
                self.saves.recovery.pending_revision == self.profiles.revision()
                    && copy.strip_prefix("slot-").is_some_and(|key| hex_token(key, 16))
                    && receipt["copy"] == copy,
                "存档清单有变更，请检查独立测试副本"
            );
            let work = self.repo.join("run/native-gpui/service/shared").join(&copy);
            let marker = work.join("recovered.json");
            ensure!(
                work.canonicalize()? == work
                    && marker.canonicalize()? == marker
                    && backend::read_json(&marker, 4096)? == *receipt,
                "副本来源标识未通过核对"
            );
            self.profiles
                .update(&self.repo, |p| p.add_trial(&copy, receipt))?;
            self.saves.recovery.trial = Some(copy.clone());
            self.workspace.ledger.confirm(Page::Backups,"恢复测试副本",Some(work));
            format!(
                "已写入并重开验证测试副本 #{}, 原档「{name}」未变。请切换并查看概览。",
                &copy[copy.len() - 6..]
            )
        } else {
            let rows: Vec<Entry> = serde_json::from_value(reply["entries"].clone())?;
            ensure!(
                rows.len() <= 72 && rows.iter().all(Entry::valid),
                "备份清单无效"
            );
            let created = reply["created"]["id"].as_str();
            let index = rows.iter().position(|r| Some(&*r.id) == created);
            if pending["action"] == "create" {
                ensure!(index.is_some(), "备份未出现在列表，请刷新核对");
                let created = created.context("缺少本次备份编号")?;
                ensure!(created.starts_with("cold-"), "回执不是停服备份");
                self.workspace.ledger.confirm(Page::Backups, "停服备份",
                    Some(current.work_dir(&self.repo).join("recovery").join(created)));
            }
            self.saves.recovery = Recovery {
                slot: id,
                selected: index.unwrap_or(0),
                entries: rows,
                ..Default::default()
            };
            if created.is_some() {
                format!("已备份「{name}」最后提交的玩家快照，未重放未提交日志。")
            } else {
                format!("「{name}」共 {} 份备份", self.saves.recovery.entries.len())
            }
        };
        self.saves.receipt = Some(message.clone());
        Ok(vec![message])
    }

    pub(super) fn render_recovery(&self, cx: &mut Context<Self>) -> Div {
        if let Some(error) = &self.profile_error {
            return card(cx, "无法打开存档库", error.clone());
        }
        let Some(slot) = self.profiles.active_slot() else {
            return card(cx, "未选择存档", "请先在「我的存档」新建或选择存档。")
                .child(div().flex().child(button("recovery-open-saves", "我的存档", true, !self.tasks.busy())
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_save_overview(cx)))));
        };
        let selected = self.saves.recovery.slot == slot.id;
        let entries = &self.saves.recovery.entries;
        let read = selected
            .then(|| entries.get(self.saves.recovery.selected))
            .flatten();
        let local = self.connections.target == LaunchTarget::Local;
        let available = !self.tasks.busy() && self.service.is_none() && local;
        let mut panel = card(
            cx,
            "本机存档快照",
            "仅备份本机玩家 1 已提交的进度。恢复会创建新副本，保留原档。",
        )
        .when(!local, |panel| {
            panel.child(div().flex().flex_wrap().items_center().gap_2()
                .child("请先切回本机私服。")
                .when(!self.management_only, |row| row.child(
                    button("recovery-launch", "前往启动页", false, !self.tasks.busy())
                        .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Launch, cx))))))
        })
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button("backup-committed", "创建备份", read.is_none(), available)
                        .on_click(cx.listener(|ui, _, _, cx| ui.recover("create", cx))),
                )
                .child(
                    button("backup-committed-list", "查看可恢复备份", false, available)
                        .on_click(cx.listener(|ui, _, _, cx| ui.recover("list", cx))),
                ),
        );
        if let Some(entry) = read {
            let package = entry.package_hash.as_deref();
            let matches = package.is_some() && self.recovery_package() == package;
            let hint = match package {
                None => "快照缺少原包指纹，无法恢复。".to_owned(),
                Some(hash) if !matches => format!("待切回内容包 {hash}"),
                Some(hash) => format!(
                    "内容包已匹配 · {}{}",
                    &hash[..12],
                    entry
                        .snapshot_seq
                        .map(|seq| format!(" · 已提交序号 {seq}"))
                        .unwrap_or_default()
                ),
            };
            let picker = secondary_menu(
                "recovery-snapshot",
                entry.title(),
                entries
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (i, v.title(), available))
                    .collect(),
                Some(self.saves.recovery.selected),
                cx,
                |ui, i, _, cx| {
                    ui.saves.recovery.selected = i;
                    ui.saves.recovery.trial = None;
                    cx.notify();
                },
            );
            panel = panel
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(picker)
                        .child(
                            button(
                                "stage-backup-copy",
                                "恢复到新副本",
                                matches && self.saves.recovery.trial.is_none(),
                                available && matches,
                            )
                            .on_click(cx.listener(|ui, _, _, cx| ui.recover("stage", cx))),
                        )
                        .when(!matches && package.is_some(), |d| {
                            d.child(
                                button("recovery-release", "去资源库", false, available).on_click(
                                    cx.listener(|ui, _, _, cx| ui.navigate(Page::Releases, cx)),
                                ),
                            )
                        }),
                )
                .child(div().text_sm().child(hint));
            if let Some(copy) = self.saves.recovery.trial.as_ref() {
                let target = copy.clone();
                panel = panel.child(
                    button(
                        "recovery-preview-trial",
                        "查看副本与切换影响",
                        true,
                        available,
                    )
                    .on_click(
                        cx.listener(move |ui, _, _, cx| ui.preview_slot_switch(target.clone(), cx)),
                    ),
                );
            }
        }
        panel
    }
}
