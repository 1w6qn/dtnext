mod overview;
mod recovery;
pub(crate) use overview::Tab as Section;


use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use chrono::{DateTime, Local};
use gpui::{
    App, Context, Div, Entity, InteractiveElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{InputEvent, InputState},
};
use serde::Deserialize;
use serde_json::Value;

use crate::{
    Desktop, Field, Page, backend, history_key, input, path_text,
    reports::Report,
    service::{LocalService, ManageJob},
    tasks::TaskCommand,
    window::{button, card, page_tabs},
};

#[derive(Clone, PartialEq, Eq)]
struct Target {
    owner: u32,
    uid: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Backup {
    id: String,
    created_at: i64,
    label: String,
    rescue: bool,
    #[serde(default)]
    checksum: String,
    size: u64,
    package_hash: Option<String>,
}

impl Backup {
    fn matches_package(&self, list: &BackupList, selected: Option<&str>) -> bool {
        self.package_hash.as_deref().is_some_and(|hash| {
            hex_token(hash, 64) && Some(hash) == selected && Some(hash) == list.current_package_hash.as_deref()
        })
    }

    fn title(&self) -> String {
        let time = DateTime::from_timestamp(self.created_at, 0)
            .map(|ts| {
                ts.with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|| self.created_at.to_string());
        let label = if self.rescue {
            "恢复前自动备份"
        } else if self.label.is_empty() {
            "手动备份"
        } else {
            &self.label
        };
        format!("{time}  ·  {label}")
    }
}

#[derive(Deserialize)]
struct BackupList {
    entries: Vec<Backup>,
    limit: usize,
    #[serde(rename = "currentPackageHash")]
    current_package_hash: Option<String>,
}

impl BackupList {
    fn parse(result: &Value) -> Result<Self> {
        let mut list: Self = serde_json::from_value(result.clone()).context("无法读取备份清单")?;
        ensure!(
            list.entries.iter().all(|row| hex_token(&row.id, 32)),
            "备份清单含无效 ID"
        );
        list.entries
            .sort_by(|a, b| b.created_at.cmp(&a.created_at).then(a.id.cmp(&b.id)));
        Ok(list)
    }

    fn find(&self, id: &str) -> Option<&Backup> {
        self.entries.iter().find(|b| b.id == id)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SaveTab {
    #[default]
    Backups,
    Import,
}

pub(crate) struct SavesPage {
    tab: SaveTab,
    selected_backup: Option<String>,
    library: overview::Library,
    recovery: recovery::Recovery,
    pub(crate) import_file: Entity<InputState>,
    players_owner: Option<u32>,
    players: Option<Vec<String>>,
    target: Option<Target>,
    backups: Option<BackupList>,
    plan: Option<Plan>,
    receipt: Option<String>,
    pending_write: Option<PendingWrite>,
}

struct PendingWrite {
    target: Target,
    plan: Plan,
}

impl PendingWrite {
    fn receipt(&self, result: &Value) -> Result<&'static str> {
        ensure!(result["uid"] == self.target.uid, "存档回执目标不匹配");
        let rescue = || result["rescueId"].as_str().is_some_and(|id| hex_token(id, 32));
        let action = result["saveAction"].as_str();
        match &self.plan.operation {
            Operation::Create(id) if action == Some("backup-create")
                && result["backup"]["id"] == *id => match result["alreadyCreated"].as_bool() {
                    Some(false) => Ok("已创建备份"),
                    Some(true) => Ok("该备份已存在"),
                    None => anyhow::bail!("缺少创建备份确认"),
                },
            Operation::Delete(id) if action == Some("backup-delete") && result["id"] == *id => {
                Ok("已删除备份")
            }
            Operation::Restore(id) if action == Some("backup-restore") && result["id"] == *id => {
                match result["applied"].as_bool() {
                    Some(false) => Ok("当前存档与备份一致"),
                    Some(true) if rescue() => Ok("已恢复存档"),
                    _ => anyhow::bail!("缺少恢复确认或救援备份编号"),
                }
            }
            Operation::Import(_) if result["applied"] == true
                && result["existed"] == self.plan.replace
                && result["sourceUid"].as_str() == self.plan.source_uid.as_deref()
                && if self.plan.replace {
                    action == Some("import-replace") && rescue()
                } else {
                    action == Some("import-create")
                } => Ok("已导入存档"),
            _ => anyhow::bail!("操作回执与预览不符"),
        }
    }
}

enum Action {
    Players,
    List,
    Create,
    Restore(String),
    Delete(String),
    Import,
    Confirm,
}

enum Operation {
    Create(String),
    Restore(String),
    Delete(String),
    Import(PathBuf),
}

impl Operation {
    fn label(&self) -> &'static str {
        match self {
            Self::Create(_) => "创建备份",
            Self::Restore(_) => "恢复存档",
            Self::Delete(_) => "删除备份",
            Self::Import(_) => "导入存档",
        }
    }
}

struct Review {
    lines: Vec<String>,
    allowed: bool,
}

struct Plan {
    operation: Operation,
    package: String,
    guard: Option<String>,
    replace: bool,
    review: Option<Review>,
    official_source: Option<String>,
    source_uid: Option<String>,
}

impl Plan {
    fn command(
        &self,
        repo: &Path,
        service: &LocalService,
        uid: &str,
        confirm: bool,
    ) -> Result<TaskCommand> {
        ensure!(
            service.writable,
            "当前服务只读，请到本机服务设置启用存档写入后重新启动"
        );
        let (script, kind) = match (&self.operation, confirm) {
            (Operation::Create(_) | Operation::Delete(_), false) => {
                (ManageJob::Query, "backups")
            }
            (Operation::Restore(_), false) => (ManageJob::Save, "backup-preview"),
            (Operation::Import(_), false) => (ManageJob::Save, "import-preview"),
            (Operation::Create(_), true) => (ManageJob::Save, "backup-create"),
            (Operation::Restore(_), true) => (ManageJob::Save, "backup-restore"),
            (Operation::Delete(_), true) => (ManageJob::Save, "backup-delete"),
            (Operation::Import(_), true) => (
                ManageJob::Save,
                if self.replace {
                    "import-replace"
                } else {
                    "import-create"
                },
            ),
        };
        let mut command = service.manage_command(repo, script, kind)?;
        command.args(["-Key", uid]);
        if confirm || matches!(&self.operation, Operation::Import(_) | Operation::Restore(_)) {
            command.args(["-PackageHash", &self.package]);
        }
        match &self.operation {
            Operation::Import(file) => {
                command.arg("-SaveFile").arg(path_text(file));
                if confirm {
                    command.args([
                        "-SourceHash",
                        self.guard.as_deref().context("缺少导入预览")?,
                    ]);
                }
            }
            Operation::Restore(id) => {
                command.args(["-BackupId", id]);
                if confirm {
                    command.args(["-Guard", self.guard.as_deref().context("缺少恢复预览")?]);
                }
            }
            Operation::Create(id) | Operation::Delete(id) if confirm => {
                command.args(["-BackupId", id]);
            }
            _ => {}
        }
        let dir = backend::report_dir(repo, "backups")?;
        Ok(if confirm {
            TaskCommand::mutation(command, dir)
                .with_report(Report::OnSuccess(Desktop::apply_save_receipt))
        } else {
            TaskCommand::json(command, dir, Report::OnSuccess(Desktop::apply_save_preview))
        })
    }

    fn preview(
        &mut self,
        result: &Value,
        uid: &str,
        backups: &mut Option<BackupList>,
    ) -> Result<()> {
        let mut review = Review {
            lines: Vec::new(),
            allowed: true,
        };
        match &mut self.operation {
            Operation::Create(id) => {
                let list = BackupList::parse(result)?;
                *id = result["nextId"]
                    .as_str()
                    .filter(|id| hex_token(id, 32))
                    .context("未生成备份 ID")?
                    .to_owned();
                ensure!(list.find(id).is_none(), "备份编号已使用，请重新预览");
                review.allowed = list.entries.len() < list.limit;
                review.lines.push(if review.allowed {
                    format!("保存当前玩家的完整分区快照，占用一个备份位。备份 ID {id}")
                } else {
                    "备份位已满，请先删除一份备份。".into()
                });
                *backups = Some(list);
            }
            Operation::Delete(id) => {
                let list = BackupList::parse(result)?;
                let row = list.find(id).context("备份已不存在，请刷新列表")?;
                review.lines.push(format!("{}  ·  {}", row.title(), id));
                review
                    .lines
                    .push("将永久删除这份备份，当前玩家存档会保留。".into());
                *backups = Some(list);
            }
            Operation::Restore(id) => {
                ensure!(
                    result["uid"] == uid && result["backup"]["id"].as_str() == Some(id.as_str()),
                    "恢复预览目标不匹配"
                );
                let row: Backup = serde_json::from_value(result["backup"].clone())?;
                review.lines.push(format!("{}  ·  {}", row.title(), id));
                for (key, label) in [
                    ("added", "新增分区"),
                    ("changed", "改写分区"),
                    ("removed", "移除分区"),
                ] {
                    let names: Vec<String> = serde_json::from_value(result[key].clone())
                        .context("恢复预览缺少分区差异")?;
                    review.lines.push(format!(
                        "{label}　{}",
                        if names.is_empty() {
                            "无".into()
                        } else {
                            names.join("、")
                        }
                    ));
                }
                review.allowed = result["canRestore"]
                    .as_bool()
                    .context("恢复预览缺少可用状态")?;
                self.guard = Some(token(result, "guard")?);
                review.lines.push(if review.allowed {
                    "确认前请退出游戏。恢复时自动占用一个备份位保存当前存档，完成后可用救援备份回退。".into()
                } else if result["equal"] == true {
                    "备份与当前存档一致，无需恢复。".into()
                } else { "需要一个空备份位保存恢复前的救援备份，请先腾出空位。".into() });
            }
            Operation::Import(file) => {
                ensure!(
                    result["uid"] == uid && result["applied"] == false,
                    "导入预览目标不匹配"
                );
                self.guard = Some(token(result, "sourceHash")?);
                self.replace = result["existed"].as_bool().context("缺少目标状态")?;
                self.source_uid = result["sourceUid"].as_str().map(str::to_owned);
                review.lines.push(format!("源文件　{}", path_text(file)));
                let source = [
                    result["sourceUid"]
                        .as_str()
                        .map(|s| format!("{} UID {s}", if self.official_source.as_deref() == Some(s) { "官服" } else { "源" })),
                    result["nickname"].as_str().map(str::to_owned),
                    result["level"].as_i64().map(|lv| format!("等级 {lv}")),
                ];
                let source: Vec<_> = source.into_iter().flatten().collect();
                if !source.is_empty() {
                    review.lines.push(source.join("  ·  "));
                }
                review.lines.push(if self.replace {
                    "将用该文件覆盖目标玩家的完整存档。请退出游戏，确认后先创建覆盖前备份，再导入。"
                        .into()
                } else {
                    "目标 UID 尚无存档。请退出游戏，确认后将使用源文件创建完整存档。".into()
                });
            }
        }
        self.review = Some(review);
        Ok(())
    }
}

impl SavesPage {
    pub(crate) fn player_choices(&self, owner: Option<u32>) -> impl Iterator<Item = &str> {
        self.players.as_deref().filter(|_| owner.is_some() && owner == self.players_owner)
            .into_iter().flatten().map(String::as_str)
    }

    pub(crate) fn stage_choices(&self, query: &str) -> Vec<crate::search_select::Candidate> {
        self.library.stage_choices(query)
    }

    pub(crate) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            import_file: input(window, cx, "选择本机存档 JSON", String::new()),
            tab: SaveTab::default(),
            selected_backup: None,
            library: overview::Library::new(window, cx),
            recovery: Default::default(),
            players_owner: None,
            players: None,
            target: None,
            backups: None,
            plan: None,
            receipt: None,
            pending_write: None,
        }
    }

    fn clear_target(&mut self) {
        self.selected_backup = None;
        self.target = None;
        self.backups = None;
        self.plan = None;
    }

    pub(crate) fn invalidate_preview(&mut self) {
        self.receipt = None;
        self.library.invalidate();
        self.invalidate_backup_preview();
    }

    pub(crate) fn invalidate_backup_preview(&mut self) {
        self.clear_target();
        self.players_owner = None;
        self.players = None;
    }

    /// 切到「导入存档」标签，供官服账号页带着源文件跳转过来。
    pub(crate) fn review_receipt(&mut self, import:bool) {
        self.invalidate_backup_preview();
        self.tab = if import { SaveTab::Import } else { SaveTab::Backups };
    }

    pub(crate) fn preset_import(&mut self) {
        self.tab = SaveTab::Import;
    }

    fn prepare(
        &mut self,
        action: Action,
        repo: &Path,
        service: &LocalService,
        selected: Option<&str>,
        uid: String,
        cx: &App,
    ) -> Result<TaskCommand> {
        if matches!(action, Action::Players) {
            self.players_owner = Some(service.id());
            let cmd = service.manage_command(repo, ManageJob::Query, "players")?;
            return Ok(TaskCommand::json(
                cmd,
                backend::report_dir(repo, "backups")?,
                Report::OnSuccess(Desktop::apply_save_players),
            ));
        }
        ensure!(uid.len() <= 64 && history_key(&uid), "请输入有效的目标 UID");
        let target = Target {
            owner: service.id(),
            uid: uid.clone(),
        };
        if self.target.as_ref() != Some(&target) {
            self.clear_target();
        }
        self.target = Some(target.clone());
        let previous = self.plan.take();
        let operation = match action {
            Action::List => {
                self.backups = None;
                let mut cmd = service.manage_command(repo, ManageJob::Query, "backups")?;
                cmd.args(["-Key", &uid]);
                return Ok(TaskCommand::json(
                    cmd,
                    backend::report_dir(repo, "backups")?,
                    Report::OnSuccess(Desktop::apply_backup_list),
                ));
            }
            Action::Confirm => {
                let plan = previous.context("请先预览存档操作")?;
                ensure!(selected == Some(plan.package.as_str()), "预览后内容包已变化，请刷新并重新预览");
                ensure!(
                    plan.review.as_ref().is_some_and(|r| r.allowed),
                    "请重新预览并核对存档操作"
                );
                if let Operation::Import(file) = &plan.operation {
                    ensure!(
                        &backend::local(self.import_file.read(cx).value().trim())? == file,
                        "源文件已变化，请重新预览"
                    );
                }
                let job = plan.command(repo, service, &uid, true)?;
                if matches!(&plan.operation, Operation::Import(_) | Operation::Restore(_)) {
                    // 写入可能已提交，即使随后丢失回执也不能继续显示写前的数据。
                    if uid == "1" {
                        self.library.invalidate();
                    }
                    self.players = None;
                }
                self.pending_write = Some(PendingWrite { target, plan });
                self.receipt = None;
                self.backups = None;
                return Ok(job);
            }
            Action::Players => unreachable!(),
            Action::Create => Operation::Create(String::new()),
            Action::Restore(id) => Operation::Restore(id),
            Action::Delete(id) => Operation::Delete(id),
            Action::Import => {
                let file = backend::local(self.import_file.read(cx).value().trim())?;
                ensure!(file.is_file(), "请选择已有存档 JSON");
                Operation::Import(file)
            }
        };
        if let Operation::Delete(id) | Operation::Restore(id) = &operation {
            let list = self.backups.as_ref().context("请刷新备份清单")?;
            let entry = list.find(id).context("备份清单已变化，请刷新后重新选择")?;
            if matches!(&operation, Operation::Restore(_)) {
                ensure!(entry.matches_package(list, selected), "备份与当前内容包不匹配或缺少校验，请核对原版本");
            }
            self.selected_backup = Some(id.clone());
        }
        let official_source = match &operation {
            Operation::Import(file) => super::official::imported_snapshot_uid(repo, file),
            _ => None,
        };
        let plan = Plan {
            operation,
            package: selected.context("请先核对本机服务的内容包")?.to_owned(),
            official_source,
            source_uid: None,
            guard: None,
            replace: false,
            review: None,
        };
        let job = plan.command(repo, service, &uid, false)?;
        self.plan = Some(plan);
        Ok(job)
    }
}

impl Desktop {
    pub(crate) fn observe_save_selection(&self, cx: &mut Context<Self>) {
        self.saves.library.observe(cx);
        cx.subscribe(
            &self.player_uid,
            |ui, field, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    let uid = field.read(cx).value();
                    if ui
                        .saves
                        .target
                        .as_ref()
                        .is_some_and(|t| t.uid != uid.trim())
                    {
                        ui.saves.clear_target();
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } if ui.page == Page::Backups => {
                    ui.save_action(Action::List, cx)
                }
                _ => {}
            },
        )
        .detach();
        cx.subscribe(&self.saves.import_file, |ui, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                if matches!(
                    ui.saves.plan.as_ref().map(|p| &p.operation),
                    Some(Operation::Import(_))
                ) {
                    ui.saves.plan = None;
                }
                cx.notify();
            }
        })
        .detach();
    }

    fn save_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.page != Page::Backups {
            return;
        }
        let uid = self.value(Field::PlayerUid, cx);
        let active_release=self.release().ok().map(|v|v.id.clone());
        let selected = self.recovery_package().map(str::to_owned);
        let command = self
            .service
            .as_ref()
            .filter(|s| !s.stopping)
            .context("请先启动本窗口的本机服务")
            .and_then(|s| {
                ensure!(s.work == self.profiles.active().work_dir(&self.repo), "服务档位已变化，请重新打开存档");
                if !matches!(action,Action::List|Action::Players) {
                    ensure!(self.profile_error.is_none() && selected.is_some()
                        && self.connections.target == crate::pages::remote_launch::LaunchTarget::Local
                        && active_release.as_deref()==Some(&s.release_id), "仅在匹配本机档位和资源时可写，请重新核对");
                }
                let id=match &action {
                    Action::Restore(id)=>Some(id),
                    Action::Confirm=>self.saves.plan.as_ref().and_then(|p| match &p.operation {
                        Operation::Restore(id)=>Some(id),_=>None }),
                    _=>None
                };
                if let Some(id)=id {
                    let list=self.saves.backups.as_ref().context("请重新读取备份")?;
                    let row=list.find(id).context("请重新读取备份")?;
                    ensure!(row.matches_package(list, selected.as_deref()), "备份版本未核实，无法替换，请刷新并核对原版本");
                    ensure!(uid!="1" || self.profiles.reviewed(id,&row.checksum,selected.as_deref().unwrap_or("")),
                        "请先停服，将该备份恢复到新副本并查看概览，再决定是否替换原档。");
                }
                self.saves.prepare(action, &self.repo, s, selected.as_deref(), uid, cx)
            });
        self.start_task(command, cx);
    }

    fn save_owner(&self) -> Option<u32> {
        self.service
            .as_ref()
            .filter(|s| !s.stopping && self.page == Page::Backups)
            .map(LocalService::id)
    }

    fn save_target(&self) -> Option<&Target> {
        self.saves
            .target
            .as_ref()
            .filter(|target| Some(target.owner) == self.save_owner())
    }

    fn apply_save_players(&mut self, result: &Value) -> Result<Vec<String>> {
        if self.save_owner().is_none() || self.save_owner() != self.saves.players_owner {
            return Ok(Vec::new());
        }
        self.saves.players = Some(
            result["items"]
                .as_array()
                .context("缺少玩家清单")?
                .iter()
                .filter_map(|row| {
                    row["uid"]
                        .as_str()
                        .filter(|uid| uid.len() <= 64 && history_key(uid))
                        .map(str::to_owned)
                })
                .collect(),
        );
        Ok(Vec::new())
    }

    fn apply_backup_list(&mut self, result: &Value) -> Result<Vec<String>> {
        if self.save_target().is_some() {
            self.saves.backups = Some(BackupList::parse(result)?);
        }
        Ok(Vec::new())
    }

    fn apply_save_preview(&mut self, result: &Value) -> Result<Vec<String>> {
        let Some(uid) = self.save_target().map(|target| target.uid.clone()) else {
            return Ok(Vec::new());
        };
        if let Some(plan) = self.saves.plan.as_mut() {
            plan.preview(result, &uid, &mut self.saves.backups)?;
        }
        Ok(Vec::new())
    }

    fn apply_save_receipt(&mut self, result: &Value) -> Result<Vec<String>> {
        let pending = self.saves.pending_write.as_ref().context("没有待确认的存档操作")?;
        let slot = self.profiles.active();
        ensure!(self.service.as_ref().is_some_and(|s| !s.stopping
            && s.id() == pending.target.owner && s.work == slot.work_dir(&self.repo)),
            "服务或档位已变化");
        ensure!(self.recovery_package() == Some(pending.plan.package.as_str())
            && result["checkedPackage"].as_str() == Some(pending.plan.package.as_str()),
            "内容包回执不符，请先核对存档，不要重复执行");
        let action = pending.receipt(result)?;
        let pending = self.saves.pending_write.take().expect("checked pending write");
        let mut message = format!("{}  ·  UID {}  ·  {action}", slot.name, pending.target.uid);
        if let Some(id) = result["rescueId"].as_str() {
            message.push_str(&format!("。救援备份 ID {id}"));
        }
        if self.save_target() == Some(&pending.target) {
            self.saves.backups = BackupList::parse(&result["backupList"]).ok();
            if self.saves.backups.is_none() {
                message.push_str("。请刷新备份列表");
            }
        }
        let label = pending.plan.operation.label();
        let location = slot.work_dir(&self.repo);
        if let Some(note) = self.apply_restore_or_import(pending, result) {
            message.push_str(&note);
        }
        self.workspace.ledger.confirm(Page::Backups, label, Some(location));
        self.saves.receipt = Some(message.clone());
        Ok(vec![message])
    }

    pub(crate) fn finish_save_write(&mut self) {
        // 成功的回执已由 apply_save_receipt 消费；进程故障或回执无效时保留原目标。
        if let Some(pending) = self.saves.pending_write.take() {
            if pending.target.uid == "1" && pending.plan.official_source.is_some() {
                self.official.copy_result(&self.profiles.active().id,
                    Some("未能核对导入回执；请先刷新私服存档，不要重复覆盖。"));
            }
            self.saves.receipt = Some(format!(
                "{}  ·  UID {}  ·  {}未确认，请刷新核对后再操作。{}",
                self.profiles.active().name, pending.target.uid, pending.plan.operation.label(),
                self.tasks.status
            ));
        }
    }

    fn apply_restore_or_import(&mut self, pending: PendingWrite, result: &Value) -> Option<String> {
        if result["applied"] != true {
            return None;
        }
        let source = match pending.plan.operation {
            Operation::Restore(_) => None,
            Operation::Import(_) => pending.plan.official_source.filter(|uid|
                result["sourceUid"].as_str() == Some(uid.as_str())),
            _ => return None,
        };
        let slot = self.profiles.active();
        if pending.target.uid == "1" { self.official.copy_result(&slot.id, None); }
        if slot.official_origin(&pending.target.uid).is_none() && source.is_none() {
            return None;
        }
        let profile = slot.id.clone();
        match self.profiles.update(&self.repo, |profiles|
            profiles.set_official_origin(&profile, &pending.target.uid, source.as_deref()))
        {
            Ok(()) if source.is_some() => Some("。已标记为官服导入的独立副本".into()),
            Ok(()) => Some("。已清除旧的官服来源标记".into()),
            Err(error) => {
                if pending.target.uid == "1" {
                    self.official.copy_result(&profile, Some("档案已更新，但来源记录未能保存，原有标记可能已过期。"));
                }
                Some(format!("。存档已更新，但来源标记未保存：{error}"))
            },
        }
    }
}

fn hex_token(value: &str, n: usize) -> bool {
    value.len() == n
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn token(result: &Value, key: &str) -> Result<String> {
    result[key]
        .as_str()
        .filter(|s| hex_token(s, 64))
        .map(str::to_owned)
        .context("预览缺少有效校验摘要")
}

impl Desktop {
    pub(crate) fn render_saves(&self, cx: &mut Context<Self>) -> Div {
        let service = self.service.as_ref().filter(|s| !s.stopping);
        let ready = service.is_some() && !self.tasks.busy();
        let write_mode = service.is_some_and(|s| s.writable);
        let writable = write_mode && ready;
        let uid = self.value(Field::PlayerUid, cx);
        let target_ok = uid.len() <= 64 && history_key(&uid);
        let selected = self.save_target().filter(|target| target.uid == uid);
        let backups = selected.and(self.saves.backups.as_ref());
        let plan = selected.and(self.saves.plan.as_ref());
        let players = self
            .saves
            .players
            .as_ref()
            .filter(|_| self.save_owner() == self.saves.players_owner);
        let tab = self.saves.tab;
        let p = self.appearance.palette();
        let controls = div().flex().flex_col().gap_3().p_4().rounded(px(24.)).bg(p.panel)
        .when(!write_mode, |d| {
            let reason = if service.is_some() {
                "当前服务为只读。要写入存档，请在本机服务设置中正常停服，启用存档写入后重新启动。"
            } else {
                "启动本机服务后即可读取玩家。需要写入时，在启动前启用存档管理。"
            };
            d.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(div().flex_1().min_w(px(230.)).text_sm().text_color(p.muted).child(reason))
                    .child(
                        button("save-open-settings", "本机服务设置", false, true).on_click(
                            cx.listener(|ui, _, _, cx| {
                                ui.open_server_settings(cx);
                            }),
                        ),
                    ),
            )
        })
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(div().flex_1().min_w(px(240.)).child(self.row("玩家 UID", Field::PlayerUid, None, cx)))
                .child(
                    button("save-players", "选择已有玩家", false, ready)
                        .on_click(cx.listener(|ui, _, _, cx| ui.save_action(Action::Players, cx))),
                )
                .child(
                    button("save-list", "查看备份", true, ready && target_ok)
                        .on_click(cx.listener(|ui, _, _, cx| ui.save_action(Action::List, cx))),
                ),
        )
        .when_some(self.profiles.active().official_origin(&uid), |d, origin| {
            d.child(div().text_sm().text_color(p.accent)
                .child(format!("官服导入 · 独立副本 · 来源 UID {}", super::official::masked_uid(origin))))
        })
        .when_some(players, |d, players| {
            if players.is_empty() {
                return d.child(div().text_sm().child("当前服务暂无玩家。"));
            }
            d.child(
                div()
                    .id("save-player-picker")
                    .max_h(px(76.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(players.iter().enumerate().map(|(i, id)| {
                        let id = id.clone();
                        crate::window::choice(Button::new(("save-player", i)).small().label(id.clone()), id == uid, cx)
                            .disabled(!ready)
                            .on_click(cx.listener(move |ui, _, win, cx| {
                                if ui.tasks.busy() {
                                    return;
                                }
                                ui.player_uid
                                    .update(cx, |input, cx| input.set_value(id.clone(), win, cx));
                                ui.save_action(Action::List, cx);
                            }))
                    })),
            )
        });

        let mut list = div().flex().flex_col().gap_2();
        if let Some(backups) = backups {
            list = list.child(crate::visual::progress(
                p,
                "备份位已使用",
                backups.entries.len(),
                backups.limit,
            ));
            let selected_row = self
                .saves
                .selected_backup
                .as_deref()
                .and_then(|id| backups.find(id))
                .or_else(|| backups.entries.first());
            if let Some(row) = selected_row {
                let restore_id = row.id.clone();
                let delete_id = row.id.clone();
                let mut rows = div()
                    .id("save-backup-list")
                    .max_h(px(228.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1();
                for (i, entry) in backups.entries.iter().enumerate() {
                    let id = entry.id.clone();
                    let active = row.id == id;
                    let matched = entry.matches_package(backups, self.recovery_package());
                    rows = rows.child(
                        Button::new(("save-select-backup", i))
                            .ghost().w_full().h_auto().px_3().py_2().justify_start()
                            .rounded(px(14.)).bg(if active { p.selected } else { p.panel })
                            .disabled(self.tasks.busy())
                            .child(div().flex().items_center().justify_center().size(px(36.)).rounded_full()
                                .bg(if active { p.primary } else { p.surface })
                                .child(crate::game_ui::glyph(
                                    if active { "icons/check.svg" } else { "game-ui/backup.svg" },
                                    if active { p.on_primary } else { p.accent }, 20.,
                                )))
                            .child(div().flex().flex_col().items_start().min_w_0().gap_1()
                                .child(div().text_sm().font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(p.text).child(entry.title()))
                                .child(div().flex().items_center().gap_2().text_xs()
                                    .child(div().text_color(if matched { p.good } else { p.warning })
                                        .child(if matched { "内容包匹配" } else { "内容包未匹配" }))
                                    .child(div().text_color(p.muted).child(format!("{} KiB", entry.size.div_ceil(1024))))))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if !ui.tasks.busy() {
                                    ui.saves.selected_backup = Some(id.clone());
                                    ui.saves.plan = None;
                                    cx.notify();
                                }
                            })),
                    );
                }
                let matching = plan.filter(|p| matches!(&p.operation, Operation::Restore(id) | Operation::Delete(id) if id == &row.id));
                let compatible = row.matches_package(backups, self.recovery_package());
                let pack = row.package_hash.as_deref().unwrap_or("无内容包");
                let reviewed=uid!="1" || self.profiles.reviewed(&row.id,&row.checksum,pack);
                let hint = if compatible && !reviewed {
                    "先正常停服，在这里选「查看可恢复备份」→「恢复到新副本」。查看副本概览后，可切回原档再决定是否替换。".to_owned()
                } else if compatible {
                    "内容包匹配，可预览恢复。".to_owned()
                } else if row.package_hash.is_none() {
                    "该备份缺少内容包指纹，不能在这里替换原档。请保留备份，核对来源版本。".to_owned()
                } else if let Some(release) = self.releases.iter().find(|r| {
                    r.package.file_name().and_then(|name| name.to_str()) == Some(pack)
                }) {
                    format!("请停服，在资源库切回 {} · {} 后重新启动。", release.client, release.assets)
                } else {
                    "本地资源库未找到原包，请先导入匹配的资源发布。".to_owned()
                };
                list = list.child(rows).child(
                    card(
                        cx,
                        row.title(),
                        hint,
                    )
                    .child(div().text_xs().text_color(p.muted)
                        .child(format!("备份 ID · {} · {} KiB\n内容包 · {pack}", row.id, row.size.div_ceil(1024))))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                button("save-restore-selected", "预览替换原档", false, writable && compatible && reviewed)
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.save_action(Action::Restore(restore_id.clone()), cx)
                                    })),
                            )
                            .child(
                                button("save-delete-selected", "删除…", false, writable).ghost().text_color(p.danger).on_click(
                                    cx.listener(move |ui, _, _, cx| {
                                        ui.save_action(Action::Delete(delete_id.clone()), cx)
                                    }),
                                ),
                            ),
                    )
                    .children(
                        matching.and_then(|p| self.render_save_review(&uid, p, writable, cx)),
                    ),
                );
            } else {
                list = list.child(div().text_sm().child("该玩家还没有备份。"));
            }
        } else {
            list = list.child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(if service.is_some() {
                        "选择玩家后可查看备份。"
                    } else {
                        "尚未连接本机服务。"
                    }),
            );
        }
        let list = list
            .child(
                div().flex().child(
                    button("save-create", "创建备份…", false, writable && target_ok)
                        .on_click(cx.listener(|ui, _, _, cx| ui.save_action(Action::Create, cx))),
                ),
            )
            .children(
                plan.filter(|p| matches!(p.operation, Operation::Create(_)))
                    .and_then(|p| self.render_save_review(&uid, p, writable, cx)),
            );
        let import = card(
            cx,
            "导入存档",
            "选择官服存档 JSON，预览来源账号和目标 UID 后确认。",
        )
        .child(self.row(
            "源文件",
            Field::ImportFile,
            Some(("pick-import", false)),
            cx,
        ))
        .child(
            button(
                "save-import",
                "预览导入",
                false,
                writable && target_ok && !self.value(Field::ImportFile, cx).is_empty(),
            )
            .on_click(cx.listener(|ui, _, _, cx| ui.save_action(Action::Import, cx))),
        )
        .children(
            plan.filter(|p| matches!(p.operation, Operation::Import(_)))
                .and_then(|p| self.render_save_review(&uid, p, writable, cx)),
        );
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.))
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(crate::window::page_title("备份与导入"))
                    .child(div().text_sm().rounded_full().px_3().py_1()
                        .bg(if write_mode { p.secondary_container } else { p.surface })
                        .text_color(if write_mode { p.on_secondary_container } else { p.muted }).child(
                        match (service.is_some(), write_mode) {
                            (true, true) => "本机服务 · 可写",
                            (true, false) => "本机服务 · 只读",
                            _ => "本机服务 · 未启动",
                        },
                    )),
            )
            .child(page_tabs(
                [
                    (SaveTab::Backups, "save-backups-tab", "玩家与备份"),
                    (SaveTab::Import, "save-import-tab", "导入存档"),
                ],
                tab, !self.tasks.busy(), cx, |ui, item, cx| {
                    if ui.saves.tab != item {
                        ui.saves.tab = item;
                        ui.saves.plan = None;
                        cx.notify();
                    }
                },
            ))
            .child(
                div()
                    .id(("saves-panel", tab as usize))
                    .w_full()
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .when(tab==SaveTab::Backups && service.is_none(),|d|d.child(self.render_recovery(cx)))
                            .child(controls)
                            .children(
                                self.saves.receipt.as_ref()
                                    .map(|m| div().px_4().py_3().rounded(px(16.))
                                        .bg(p.selected).text_color(p.text).text_sm().child(format!("上次操作：{m}"))),
                            )
                            .child(if tab == SaveTab::Backups {
                                list
                            } else {
                                import
                            }),
                    ),
            )
    }

    fn render_save_review(
        &self,
        uid: &str,
        plan: &Plan,
        writable: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let review = plan.review.as_ref()?;
        let p = self.appearance.palette();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_4()
                .rounded(px(20.))
                .bg(p.tertiary_container).text_color(p.on_tertiary_container)
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(format!("{}预览　·　{}　·　目标 UID {uid}",
                    plan.operation.label(), self.profiles.active().name)))
                .children(
                    review
                        .lines
                        .iter()
                        .map(|line| div().text_sm().child(line.clone())),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .when(review.allowed, |d| {
                            d.child(
                                button(
                                    "save-confirm",
                                    format!("确认{}", plan.operation.label()),
                                    true,
                                    writable,
                                )
                                .on_click(
                                    cx.listener(|ui, _, _, cx| ui.save_action(Action::Confirm, cx)),
                                ),
                            )
                        })
                        .child(
                            button("save-dismiss", "关闭预览", false, !self.tasks.busy()).on_click(
                                cx.listener(|ui, _, _, cx| {
                                    ui.saves.plan = None;
                                    cx.notify();
                                }),
                            ),
                        ),
                ),
        )
    }
}
