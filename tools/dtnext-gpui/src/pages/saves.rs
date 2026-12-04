use std::{
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context as _, Result, ensure};
use gpui::{App, Context, Div, Entity, ParentElement, Styled, Window, div, rgb};
use gpui_component::input::InputState;
use serde_json::Value;

use crate::{
    Desktop, Field, MUTED, ReportKind, backend, button, card, history_key, input, path_text,
    preview, service::LocalService,
};

pub(crate) struct SavesPage {
    pub(crate) backup_id: Entity<InputState>,
    pub(crate) import_file: Entity<InputState>,
    pending: Option<Pending>,
}

enum Action {
    List,
    PreviewBackup(BackupAction),
    ConfirmBackup,
    PreviewImport,
    ConfirmImport,
}

enum Pending {
    Backup(BackupPlan),
    Import(ImportPlan),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BackupAction {
    Create,
    Restore,
    Delete,
}
struct BackupPlan {
    action: BackupAction,
    owner: u32,
    uid: String,
    id: String,
    guard: Option<String>,
    approved: bool,
}
impl BackupAction {
    fn label(self) -> &'static str {
        match self {
            Self::Create => "创建备份",
            Self::Restore => "恢复备份（先备份当前档）",
            Self::Delete => "仅删除备份，不删除存档",
        }
    }
    fn kind(self) -> &'static str {
        match self {
            Self::Create => "backup-create",
            Self::Restore => "backup-restore",
            Self::Delete => "backup-delete",
        }
    }
}

struct ImportPlan {
    owner: u32,
    uid: String,
    file: PathBuf,
    hash: Option<String>,
    existed: bool,
}

struct SaveJob {
    command: Command,
    directory: PathBuf,
    report: ReportKind,
}

impl SaveJob {
    fn new(
        repo: &Path,
        service: &LocalService,
        uid: &str,
        kind: &str,
        report: ReportKind,
    ) -> Result<Self> {
        ensure!(uid.len() <= 64 && history_key(uid), "请输入有效的目标 UID");
        ensure!(
            kind == "backups" || service.writable,
            "该服务为只读，请停服后显式启用存档管理"
        );
        let mut cmd = backend::command(Path::new("pwsh.exe"), repo);
        cmd.args(["-NoLogo", "-NoProfile", "-File"])
            .arg(path_text(&repo.join("scripts/gpui-desktop-read.ps1")))
            .args([
                "-Kind",
                kind,
                "-Key",
                uid,
                "-ServiceId",
                &service.id().to_string(),
                "-ManagePort",
                &service.manage_port.to_string(),
                "-ServiceWork",
            ])
            .arg(path_text(&service.work));
        let scratch = backend::subdirs(repo, &["tmp", "gpui-build"])?;
        backend::scratch_environment(&mut cmd, &scratch);
        Ok(Self {
            command: cmd,
            directory: backend::report_dir(repo, "backups")?,
            report,
        })
    }
}

impl BackupPlan {
    fn job(&self, repo: &Path, service: &LocalService, confirm: bool) -> Result<SaveJob> {
        let (kind, report) = if confirm {
            (self.action.kind(), ReportKind::Mutation)
        } else if self.action == BackupAction::Restore {
            ("backup-preview", ReportKind::SavePreview)
        } else {
            ("backups", ReportKind::SavePreview)
        };
        let mut job = SaveJob::new(repo, service, &self.uid, kind, report)?;
        if !self.id.is_empty() {
            job.command.args(["-BackupId", &self.id]);
        }
        if let Some(guard) = &self.guard {
            ensure!(hex_token(guard, 64), "恢复预览无效");
            job.command.args(["-Guard", guard]);
        }
        Ok(job)
    }

    fn finish_preview(&mut self, r: &Value) -> Result<()> {
        match self.action {
            BackupAction::Create => {
                let entries = r["entries"].as_array().context("备份清单不完整")?;
                ensure!(
                    (entries.len() as u64) < r["limit"].as_u64().unwrap_or(0),
                    "备份位已满"
                );
                let id = r["nextId"]
                    .as_str()
                    .filter(|id| hex_token(id, 32))
                    .context("未生成备份 ID")?;
                self.id = id.to_owned();
            }
            BackupAction::Restore => {
                ensure!(
                    r["canRestore"] == true && r["uid"] == self.uid && r["backup"]["id"] == self.id,
                    "当前档与备份相同、备份位不足或目标不匹配"
                );
                self.guard = Some(
                    r["guard"]
                        .as_str()
                        .filter(|x| hex_token(x, 64))
                        .context("缺少恢复校验")?
                        .to_owned(),
                );
            }
            BackupAction::Delete => {
                ensure!(
                    r["entries"]
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(|b| b["id"] == self.id)),
                    "备份不存在"
                );
            }
        }
        self.approved = true;
        Ok(())
    }
}

impl ImportPlan {
    fn job(&self, repo: &Path, service: &LocalService, confirm: bool) -> Result<SaveJob> {
        let (kind, report) = if !confirm {
            ("import-preview", ReportKind::SavePreview)
        } else if self.existed {
            ("import-replace", ReportKind::Mutation)
        } else {
            ("import-create", ReportKind::Mutation)
        };
        let mut job = SaveJob::new(repo, service, &self.uid, kind, report)?;
        job.command.arg("-SaveFile").arg(path_text(&self.file));
        if let Some(hash) = &self.hash {
            job.command.args(["-SourceHash", hash]);
        }
        Ok(job)
    }

    fn finish_preview(&mut self, r: &Value) -> Result<()> {
        ensure!(
            r["uid"] == self.uid && r["applied"] == false,
            "导入预览目标不匹配"
        );
        self.hash = Some(
            r["sourceHash"]
                .as_str()
                .filter(|x| hex_token(x, 64))
                .context("缺少源存档摘要")?
                .to_owned(),
        );
        self.existed = r["existed"].as_bool().context("缺少目标状态")?;
        Ok(())
    }
}

impl SavesPage {
    pub(crate) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            backup_id: input(window, cx, "32 位备份 ID", String::new()),
            import_file: input(window, cx, "选择非 C 盘的存档 JSON", String::new()),
            pending: None,
        }
    }

    pub(crate) fn invalidate_preview(&mut self) {
        self.pending = None;
    }

    pub(crate) fn finish_preview(&mut self, result: &Value) -> Result<Vec<String>> {
        let mut pending = self.pending.take().context("预览状态已失效")?;
        match &mut pending {
            Pending::Backup(plan) => plan.finish_preview(result)?,
            Pending::Import(plan) => plan.finish_preview(result)?,
        }
        self.pending = Some(pending);
        Ok(preview(result, 120))
    }

    fn prepare(
        &mut self,
        action: Action,
        repo: &Path,
        service: Option<&LocalService>,
        uid: String,
        cx: &App,
    ) -> Result<SaveJob> {
        let prior = self.pending.take();
        let active = service.filter(|s| !s.stopping);
        match action {
            Action::List => {
                let service = active.context("请先启动本窗口的本机服务")?;
                SaveJob::new(repo, service, &uid, "backups", ReportKind::Inspection)
            }
            Action::PreviewBackup(action) => {
                let id = if action == BackupAction::Create {
                    String::new()
                } else {
                    let id = self.backup_id.read(cx).value().trim().to_owned();
                    ensure!(hex_token(&id, 32), "请输入备份列表里的 32 位备份 ID");
                    id
                };
                let service = active.context("请先启动本窗口的本机服务")?;
                ensure!(service.writable, "该服务为只读");
                let plan = BackupPlan {
                    action,
                    owner: service.id(),
                    uid,
                    id,
                    guard: None,
                    approved: false,
                };
                let job = plan.job(repo, service, false)?;
                self.pending = Some(Pending::Backup(plan));
                Ok(job)
            }
            Action::ConfirmBackup => {
                let Some(Pending::Backup(plan)) = prior else {
                    anyhow::bail!("请先预览并核对备份操作");
                };
                let service = active
                    .filter(|s| s.writable && s.id() == plan.owner)
                    .context("目标或服务已变化，请重新预览")?;
                ensure!(
                    plan.approved
                        && plan.uid == uid
                        && (plan.action == BackupAction::Create
                            || self.backup_id.read(cx).value().trim() == plan.id),
                    "目标或服务已变化，请重新预览"
                );
                plan.job(repo, service, true)
            }
            Action::PreviewImport | Action::ConfirmImport => {
                let file = backend::local(self.import_file.read(cx).value().trim())?;
                ensure!(file.is_file(), "请选择已有存档 JSON");
                let service = active
                    .filter(|s| s.writable)
                    .context("请先启用存档管理并启动本机服务")?;
                let confirm = matches!(action, Action::ConfirmImport);
                let plan = if confirm {
                    let Some(Pending::Import(plan)) = prior else {
                        anyhow::bail!("请先预览导入");
                    };
                    ensure!(
                        plan.owner == service.id()
                            && plan.uid == uid
                            && plan.file == file
                            && plan.hash.is_some(),
                        "源文件、UID 或服务已变化，请重新预览"
                    );
                    plan
                } else {
                    ImportPlan {
                        owner: service.id(),
                        uid,
                        file,
                        hash: None,
                        existed: false,
                    }
                };
                let job = plan.job(repo, service, confirm)?;
                if !confirm {
                    self.pending = Some(Pending::Import(plan));
                }
                Ok(job)
            }
        }
    }
}

impl Desktop {
    fn save_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let uid = self.value(Field::PlayerUid, cx);
        match self
            .saves
            .prepare(action, &self.repo, self.service.as_ref(), uid, cx)
        {
            Ok(job) => self.start_command(job.command, job.directory, job.report, cx),
            Err(e) => {
                self.status = format!("{e:#}");
                cx.notify();
            }
        }
    }

    pub(crate) fn render_saves(&self, cx: &mut Context<Self>) -> Div {
        let ready = self.running.is_none() && self.service.as_ref().is_some_and(|s| !s.stopping);
        let writable = ready && self.service.as_ref().is_some_and(|s| s.writable);
        let (pending, import) = match &self.saves.pending {
            Some(Pending::Backup(plan)) if plan.approved => (Some(plan), None),
            Some(Pending::Import(plan)) if plan.hash.is_some() => (None, Some(plan)),
            _ => (None, None),
        };
        let import_review = import
            .map(|p| {
                format!(
                    "UID {}：{} · {}",
                    p.uid,
                    if p.existed {
                        "先备份，再覆盖存档"
                    } else {
                        "创建新存档"
                    },
                    p.file.file_name().unwrap_or_default().to_string_lossy()
                )
            })
            .unwrap_or_else(|| "导入时请选择已有 JSON，预览后再确认。".into());
        let review = pending
            .map(|p| format!("确认 UID {} · {} · {}", p.uid, p.action.label(), p.id))
            .unwrap_or_else(|| "先预览，再确认；恢复前会保留救援备份。".into());
        card(
            "存档备份",
            "仅作用于此窗口启动的本机服务。写入需在启动前显式开启；导入和恢复前须退出游戏。",
        )
        .child(self.row("玩家 UID", Field::PlayerUid, None, cx))
        .child(self.row("备份 ID", Field::BackupId, None, cx))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button("backup-list", "列出备份", true, ready)
                        .on_click(cx.listener(|this, _, _, cx| this.save_action(Action::List, cx))),
                )
                .children(
                    [
                        ("backup-new", "预览创建", BackupAction::Create),
                        ("backup-recover", "预览恢复", BackupAction::Restore),
                        ("backup-delete", "预览删除", BackupAction::Delete),
                    ]
                    .into_iter()
                    .map(|(key, label, action)| {
                        button(key, label, false, writable).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.save_action(Action::PreviewBackup(action), cx)
                            },
                        ))
                    }),
                ),
        )
        .child(div().text_color(rgb(MUTED)).child(review))
        .child(
            button(
                "backup-confirm",
                "确认执行上述备份操作",
                true,
                writable && pending.is_some(),
            )
            .on_click(cx.listener(|this, _, _, cx| this.save_action(Action::ConfirmBackup, cx))),
        )
        .child(self.row(
            "导入源文件",
            Field::ImportFile,
            Some(("pick-import", false)),
            cx,
        ))
        .child(div().text_color(rgb(MUTED)).child(import_review))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button("save-import-preview", "预览导入 JSON", false, writable).on_click(
                        cx.listener(|this, _, _, cx| this.save_action(Action::PreviewImport, cx)),
                    ),
                )
                .child(
                    button(
                        "save-import-commit",
                        "确认按预览导入",
                        true,
                        writable && import.is_some(),
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| this.save_action(Action::ConfirmImport, cx)),
                    ),
                ),
        )
    }
}

fn hex_token(value: &str, n: usize) -> bool {
    value.len() == n
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
