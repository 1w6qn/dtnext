//! 原客户端优先；只读官服快照与显式导入的本机副本不同步写入。
//! 保留已有的兼容读取器，默认不展示凭据表单。

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

mod sync;
use sync::AutoSync;

use anyhow::{Context as _, Result, ensure};
use chrono::{DateTime, Local};
use gpui::{
    App, AppContext as _, Context, Div, Entity, FontWeight, ParentElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};
use gpui_component::input::InputState;
use serde_json::Value;

pub(crate) const OFFICIAL_GACHA_HISTORY: &str = "https://ak.hypergryph.com/user/headhunting";

use crate::{
    Desktop, Field, Page, backend, path_text,
    reports::Report,
    tasks::TaskCommand,
    window::{button, card, page_tabs},
};

/// 本机保存的官服会话（uid/secret/seqnum）。界面只读其中可展示的字段。
pub(crate) struct Session {
    uid: String,
    logged_in_at: i64,
    client: String,
    assets: String,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum OfficialTab {
    #[default]
    Account,
    Save,
    Sync,
    Gacha,
    Replay,
}

pub(crate) struct OfficialPage {
    tab: OfficialTab,
    pub(crate) phone: Entity<InputState>,
    pub(crate) password: Entity<InputState>,
    pub(crate) stage: Entity<InputState>,
    session: Option<Session>,
    account: Option<Value>,
    pools: Option<Value>,
    replay: Option<Value>,
    feedback: Option<String>,
    auto_sync: AutoSync,
    account_options: bool,
    show_legacy: bool,
    pending_read: bool,
    copy_issue: Option<(String, &'static str)>,
    /// 登录成功后在下一次渲染时清空密码框（登录回执里没有窗口句柄）。
    clear_password: bool,
}

impl OfficialPage {
    pub(crate) fn workspace_section(&self) -> usize { self.tab as usize }

    pub(crate) fn replay_choices(&self, query: &str) -> Vec<crate::search_select::Candidate> {
        use crate::search_select::{Candidate, SearchQuery};
        let query = SearchQuery::new(query);
        self.account.as_ref().and_then(|account| account["replays"].as_array())
            .into_iter().flatten().filter_map(|stage| {
                let id = stage["stageId"].as_str()?;
                let code = stage["code"].as_str().unwrap_or(id);
                let name = stage["name"].as_str().unwrap_or("");
                let label = [code, name, id].into_iter().filter(|value| !value.is_empty()).collect::<Vec<_>>().join(" · ");
                query.matches(id, &label).then(|| Candidate::new(id, label))
            }).take(128).collect()
    }

    pub(crate) fn new(repo: &Path, window: &mut Window, cx: &mut App) -> Self {
        Self {
            tab: Default::default(),
            phone: crate::input(window, cx, "官服手机号", String::new()),
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("官服密码")
                    .masked(true)
            }),
            stage: crate::input(window, cx, "关卡编号或 stageId，如 1-7", String::new()),
            session: load_session(repo),
            account: None,
            pools: None,
            replay: None,
            feedback: None,
            auto_sync: AutoSync::default(),
            account_options: false,
            show_legacy: false,
            pending_read: false,
            copy_issue: None,
            clear_password: false,
        }
    }

    pub(crate) fn copy_result(&mut self, slot: &str, issue: Option<&'static str>) {
        self.copy_issue = issue.map(|why| (slot.to_owned(), why));
    }

    pub(crate) fn hide_legacy(&mut self) {
        self.show_legacy = false;
        self.clear_password = true;
    }

    pub(crate) fn signed_in(&self) -> bool {
        self.session.is_some()
    }
}

fn directory(repo: &Path) -> Result<PathBuf> {
    backend::subdirs(repo, &["run", "native-gpui", "official"])
}

fn session_path(repo: &Path) -> Result<PathBuf> {
    Ok(directory(repo)?.join("session.json"))
}

pub(super) fn sync_path(repo: &Path) -> PathBuf {
    repo.join("run/native-gpui/official/syncData.json")
}

fn load_session(repo: &Path) -> Option<Session> {
    let value = backend::read_json(&session_path(repo).ok()?, 64 * 1024).ok()?;
    if value["secret"].as_str().is_none_or(str::is_empty) {
        return None;
    }
    let uid = match &value["uid"] {
        Value::String(uid) => uid.clone(),
        value => value.as_u64()?.to_string(),
    };
    if !official_uid(&uid) {
        return None;
    }
    Some(Session {
        uid,
        logged_in_at: value["logged_in_at"].as_i64().unwrap_or(0),
        client: value["client_version"].as_str().unwrap_or("—").to_owned(),
        assets: value["res_version"].as_str().unwrap_or("—").to_owned(),
    })
}

pub(crate) fn official_uid(uid: &str) -> bool {
    (1..=64).contains(&uid.len()) && uid.bytes().all(|byte| byte.is_ascii_digit())
}

pub(super) fn imported_snapshot_uid(repo: &Path, file: &Path) -> Option<String> {
    if file.canonicalize().ok()? != sync_path(repo) {
        return None;
    }
    let session = load_session(repo)?;
    let value = backend::read_json(&session_path(repo).ok()?, 64 * 1024).ok()?;
    let origin = value["base_url"].as_str().unwrap_or("https://ak-gs-gf.hypergryph.com");
    matches!(origin, "https://ak-gs-gf.hypergryph.com" | "https://ak-gs-gf.hypergryph.com/")
        .then_some(session.uid)
}

fn time_label(epoch: i64) -> String {
    if epoch <= 0 { return "未记录".to_owned(); }
    DateTime::from_timestamp(epoch, 0)
        .map(|ts| {
            ts.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".to_owned())
}

pub(crate) fn masked_uid(uid: &str) -> String {
    let tail = uid
        .char_indices()
        .rev()
        .take(4)
        .last()
        .map(|(index, _)| &uid[index..])
        .unwrap_or(uid);
    format!("…{tail}")
}

fn count(value: &Value, key: &str) -> i64 {
    value[key].as_i64().unwrap_or(0)
}

impl Desktop {
    pub(crate) fn official_login(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.official.auto_sync.reading {
            return;
        }
        self.official.auto_sync.stop();
        self.official.feedback = None;
        if !self.official.show_legacy { return; }
        self.official.pending_read = true;
        let prepared = self.official_login_command(cx);
        self.start_task(prepared, cx);
    }

    pub(crate) fn official_refresh(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.official.auto_sync.reading {
            return;
        }
        self.official.feedback = None;
        self.official.pending_read = true;
        let prepared = self.official_refresh_command();
        self.start_task(prepared, cx);
    }

    pub(crate) fn official_pools(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.official.auto_sync.reading {
            return;
        }
        self.official.feedback = None;
        let prepared = self.official_pools_command();
        self.start_task(prepared, cx);
    }

    pub(crate) fn official_replay(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.official.auto_sync.reading {
            return;
        }
        self.official.feedback = None;
        let prepared = self.official_replay_command(cx);
        self.start_task(prepared, cx);
    }

    pub(crate) fn official_sign_out(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.official.auto_sync.reading {
            return;
        }
        let result = (|| -> Result<()> {
            let dir = directory(&self.repo)?;
            let lock = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(dir.join("session.json.lock"))
                .context("无法打开官服会话锁")?;
            lock.try_lock().context("官服会话正在使用，稍后再退出")?;
            for name in ["session.json", "syncData.json"] {
                match fs::remove_file(dir.join(name)) {
                    Ok(()) => {}
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => return Err(error).context("删除本机官服会话失败"),
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.official.auto_sync.stop();
                self.official.auto_sync.last_success = None;
                self.official.session = None;
                self.official.account_options = false;
                self.official.account = None;
                self.official.pools = None;
                self.official.replay = None;
                self.official.feedback = None;
                self.official.clear_password = true;
                self.tasks.status = "已退出官服账号，本机会话与账号数据已删除。".into();
            }
            Err(error) => self.official.feedback = Some(format!("{error:#}")),
        }
        cx.notify();
    }

    /// 把刚读取的官服存档带进「备份与导入」，由原有预览、备份和确认流程写入私服。
    pub(crate) fn official_open_in_saves(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = sync_path(&self.repo);
        let expected = self
            .official
            .session
            .as_ref()
            .map(|session| session.uid.as_str());
        let verified = (|| {
            let expected = expected?;
            let active = load_session(&self.repo)?;
            let snapshot = backend::read_json(&path, 32 * 1024 * 1024).ok()?;
            let uid = &snapshot["status"]["uid"];
            let matches = uid.as_str() == Some(expected)
                || uid.as_u64().is_some_and(|uid| uid.to_string() == expected);
            Some(active.uid == expected && matches)
        })() == Some(true);
        if !verified {
            self.official.feedback = Some("存档与当前官服会话不一致，请先刷新账号数据。".into());
            cx.notify();
            return;
        }
        let text = path_text(&path);
        self.saves
            .import_file
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.saves.preset_import();
        self.official.feedback = None;
        self.navigate(Page::Backups, cx);
    }

    pub(crate) fn official_open_in_replay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self
            .official
            .replay
            .as_ref()
            .and_then(|value| value["journalFile"].as_str())
            .map(str::to_owned)
        else {
            self.official.feedback = Some("请先导出一份录像。".into());
            cx.notify();
            return;
        };
        self.replay
            .update(cx, |input, cx| input.set_value(file, window, cx));
        self.navigate(Page::Replay, cx);
        self.replay(cx);
    }



    fn official_login_command(&self, cx: &App) -> Result<TaskCommand> {
        let phone = self.value(Field::OfficialPhone, cx);
        let password = self
            .field(Field::OfficialPassword)
            .read(cx)
            .value()
            .to_string();
        ensure!(
            (6..=20).contains(&phone.len()) && phone.bytes().all(|b| b.is_ascii_digit()),
            "请输入官服手机号（6–20 位数字）"
        );
        ensure!(!password.is_empty(), "请输入官服密码");
        let dir = directory(&self.repo)?;
        let mut cmd = backend::tool_command(&self.repo, "data-package", &["tmp", "temp"])?;
        cmd.args(["official", "login", "--phone", phone.as_str(), "--out"])
            .arg(path_text(&dir));
        if let Some(release) = self.releases.get(self.selected) {
            cmd.arg("--package").arg(path_text(&release.package));
        }
        // 密码只走环境变量：不进入命令行、日志或报告目录。
        cmd.env("DTNEXT_OFFICIAL_PASSWORD", password);
        Ok(TaskCommand::json(
            cmd,
            backend::report_dir(&self.repo, "official-login")?,
            Report::OnSuccess(Self::receive_official_login),
        ))
    }

    fn official_session_file(&self) -> Result<PathBuf> {
        let path = session_path(&self.repo)?;
        ensure!(path.is_file(), "请先用手机号密码登录官服");
        Ok(path)
    }

    fn current_official_session_file(&self) -> Result<PathBuf> {
        let displayed = self.official.session.as_ref().context("请先登录官服")?;
        let on_disk = load_session(&self.repo).context("本机会话不存在，请重新登录")?;
        ensure!(
            displayed.uid == on_disk.uid,
            "官服账号已切换，请先刷新账号数据"
        );
        self.official_session_file()
    }

    fn official_sync_process(&self) -> Result<std::process::Command> {
        let session_path = self.current_official_session_file()?;
        let session = self.official.session.as_ref().context("请先登录官服")?;
        let dir = directory(&self.repo)?;
        let mut cmd = backend::tool_command(&self.repo, "data-package", &["tmp", "temp"])?;
        cmd.args(["official", "sync", "--session"])
            .arg(path_text(&session_path))
            .args(["--expected-uid", &session.uid, "--out"])
            .arg(path_text(&dir));
        if let Some(release) = self.releases.get(self.selected) {
            cmd.arg("--package").arg(path_text(&release.package));
        }
        Ok(cmd)
    }

    fn official_refresh_command(&self) -> Result<TaskCommand> {
        Ok(TaskCommand::json(
            self.official_sync_process()?,
            backend::report_dir(&self.repo, "official-sync")?,
            Report::OnSuccess(Self::receive_official_login),
        ))
    }

    fn official_pools_command(&self) -> Result<TaskCommand> {
        let session = self.current_official_session_file()?;
        let release = self.release().context(
            "需要一份本机内容包才能解析卡池名与开放时间；请先在「本机资源」准备或选择资源",
        )?;
        let dir = directory(&self.repo)?;
        let mut cmd = backend::tool_command(&self.repo, "data-package", &["tmp", "temp"])?;
        cmd.args(["official", "pools", "--session"])
            .arg(path_text(&session))
            .arg("--package")
            .arg(path_text(&release.package))
            .arg("--out")
            .arg(path_text(&dir));
        Ok(TaskCommand::json(
            cmd,
            backend::report_dir(&self.repo, "official-pools")?,
            Report::OnSuccess(Self::receive_official_pools),
        ))
    }

    fn official_replay_command(&self, cx: &App) -> Result<TaskCommand> {
        let session = self.current_official_session_file()?;
        let stage = self.value(Field::OfficialStage, cx);
        ensure!(
            !stage.is_empty()
                && stage.len() <= 120
                && stage
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'#')),
            "请输入关卡编号或 stageId，如 1-7"
        );
        let dir = directory(&self.repo)?.join("replays").join(&stage);
        let mut cmd = backend::tool_command(&self.repo, "data-package", &["tmp", "temp"])?;
        cmd.args(["official", "replay", "--session"])
            .arg(path_text(&session))
            .arg("--stage")
            .arg(stage.as_str())
            .arg("--out")
            .arg(path_text(&dir));
        if let Some(release) = self.releases.get(self.selected) {
            cmd.arg("--package").arg(path_text(&release.package));
        }
        Ok(TaskCommand::json(
            cmd,
            backend::report_dir(&self.repo, "official-replay")?,
            Report::OnSuccess(Self::receive_official_replay),
        ))
    }

    pub(crate) fn receive_official_login(&mut self, value: &Value) -> Result<Vec<String>> {
        let account = value
            .get("account")
            .filter(|account| account.is_object())
            .context("登录结果缺少账号摘要")?;
        let uid = account["uid"].as_str().unwrap_or("");
        ensure!(official_uid(uid), "官服没有返回有效的账号 UID");
        let account_changed = self.official.session.as_ref().is_none_or(|session| session.uid != uid);
        let client = value["clientVersion"].as_str().unwrap_or("—").to_owned();
        let assets = value["resVersion"].as_str().unwrap_or("—").to_owned();
        self.official.session = Some(Session {
            uid: uid.to_owned(),
            logged_in_at: value["loggedInAt"].as_i64().unwrap_or(0),
            client: client.clone(),
            assets: assets.clone(),
        });
        self.official.account = Some(value.clone());
        self.official.auto_sync.record_success();
        self.official.pending_read = false;
        self.official.hide_legacy();
        if account_changed || value["kind"] == "login" {
            self.official.account_options = false;
            self.official.pools = None;
            self.official.replay = None;
            self.official.clear_password = true;
        }
        self.official.feedback = None;

        let mut lines = vec![format!(
            "已读取官服快照 · Lv {} · 客户端 {client} · 资源 {assets}",
            count(account, "level")
        )];
        let six_star = match account["sixStar"].as_i64() {
            Some(six) => format!("六星 {six}、"),
            None => String::new(),
        };
        lines.push(format!(
            "干员 {}（{six_star}精英二 {}）· 已通关 {} 关 · 可导出录像 {} 关",
            count(account, "operators"),
            count(account, "elite2"),
            count(account, "clearedStages"),
            count(account, "replayStages")
        ));
        if let Some(pools) = value["gacha"].as_array() {
            for pool in pools.iter().filter(|pool| pool["open"] == true).take(3) {
                lines.push(format!(
                    "卡池 {} · {}{}",
                    pool["name"].as_str().unwrap_or("—"),
                    draw_count(pool),
                    pity(pool)
                ));
            }
        }
        if let Some(path) = value["syncData"].as_str() {
            lines.push(format!("账号数据已保存到 {path}"));
        }
        Ok(lines)
    }

    pub(crate) fn receive_official_pools(&mut self, value: &Value) -> Result<Vec<String>> {
        ensure!(value["kind"] == "pools", "卡池导出结果不可识别");
        let pools = value["pools"]
            .as_array()
            .context("卡池导出结果缺少卡池列表")?;
        ensure!(!pools.is_empty(), "官服没有返回可用卡池");
        self.official.pools = Some(value.clone());
        self.official.feedback = None;
        let mut lines = vec![format!("已导出 {} 个卡池详情", pools.len())];
        for pool in pools {
            lines.push(format!(
                "{} · 开放至 {}",
                pool["name"].as_str().unwrap_or("—"),
                time_label(count(pool, "endTs"))
            ));
        }
        if let Some(path) = value["path"].as_str() {
            lines.push(format!("卡池详情已保存到 {path}"));
        }
        Ok(lines)
    }

    pub(crate) fn receive_official_replay(&mut self, value: &Value) -> Result<Vec<String>> {
        ensure!(value["kind"] == "replay", "录像导出结果不可识别");
        let native = value["nativeFile"]
            .as_str()
            .filter(|path| !path.is_empty())
            .context("录像导出结果缺少文件")?;
        let journal = value["journalFile"]
            .as_str()
            .filter(|path| !path.is_empty())
            .context("录像导出结果缺少 Journal")?;
        ensure!(Path::new(native).is_file(), "录像文件没有生成");
        ensure!(Path::new(journal).is_file(), "录像 Journal 没有生成");
        self.official.replay = Some(value.clone());
        self.official.feedback = None;
        Ok(vec![
            format!(
                "已导出 {} 的录像 · {} 名干员 · {:.1} KiB",
                value["stage"].as_str().unwrap_or("—"),
                count(value, "squad"),
                count(value, "bytes") as f64 / 1024.
            ),
            format!("原生录像 {native}"),
            format!("Journal {journal}"),
        ])
    }

    pub(crate) fn flush_official_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.official.clear_password) {
            return;
        }
        self.official
            .password
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
    }

    pub(crate) fn finish_official_read(&mut self) {
        if self.tasks.origin != Some(Page::Official) || self.tasks.busy()
            || !std::mem::take(&mut self.official.pending_read) { return; }
        let reason = match self.tasks.status.as_str() {
            text if text.starts_with("已取消") => "已取消读取。没有写入本机私服。",
            text if text.starts_with("无法读取结果") => "快照格式或来源未通过核对，未更新本机私服。",
            text if text.contains("超时") || text.contains("timed out") => "读取超时，请稍后重试。没有写入本机私服。",
            _ => "未收到可核对的快照，检查网络和登录状态后重试。没有写入本机私服。",
        };
        self.official.auto_sync.notice = Some(reason.into());
        self.official.clear_password = true;
    }

    fn render_snapshot_sources(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let slot = self.profiles.active();
        let sync = &self.official.auto_sync;
        let source = self.official.session.as_ref().map(|s| masked_uid(&s.uid))
            .unwrap_or_else(|| "未关联".into());
        let last = sync.last_success.map(time_label).unwrap_or_else(|| "本次打开后尚未成功读取".into());
        let copy = slot.official_origin("1").map(|uid| {
            let date = slot.imported_at("1").map(time_label).unwrap_or_else(|| "旧档未记录".into());
            format!("来源：官服 {} · 最近成功导入 {date}", masked_uid(uid))
        }).unwrap_or_else(|| "没有可核验的官服导入记录".into());
        let issue = self.official.copy_issue.as_ref().filter(|(id, _)| id == &slot.id);
        let sources = [
            ("官服只读快照", source, last, sync.notice.as_deref(), p.secondary_container, p.on_secondary_container),
            ("本机私服 · 主玩家", format!("{} #{}", slot.name, slot.short_id()), copy,
                issue.map(|(_, why)| *why), p.tertiary_container, p.on_tertiary_container),
        ];
        card(cx, "数据来源", "刷新只更新官服快照。导入、覆盖私服档必须另行预览和确认。")
            .child(div().grid().grid_cols(self.workspace.columns(260., 2)).gap_2().children(
                sources.map(|(title, name, detail, notice, bg, text)| {
                    div().min_w_0().flex().flex_col().gap_1().p_4()
                        .rounded(px(18.)).bg(bg).text_color(text)
                        .child(div().text_sm().child(title))
                        .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(name))
                        .child(div().text_sm().child(detail))
                        .when_some(notice, |panel, why| panel.child(
                            div().mt_1().rounded(px(10.)).p_2().bg(p.panel)
                                .text_sm().text_color(p.warning).child(why.to_owned())
                        ))
                }),
            ))
    }

    pub(crate) fn render_official(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy() || self.official.auto_sync.reading;
        let p = self.appearance.palette();
        let signed_in = self.official.signed_in();
        let tab = self.official.tab;
        let nav = page_tabs(
            [
                (OfficialTab::Account, "official-tab-account", "账号"),
                (OfficialTab::Save, "official-tab-save", "存档"),
                (OfficialTab::Sync, "official-tab-sync", "同步"),
                (OfficialTab::Gacha, "official-tab-gacha", "寻访"),
                (OfficialTab::Replay, "official-tab-replay", "录像"),
            ],
            tab, true, cx, |ui, next, cx| {
                ui.search_select.close();
                if next != OfficialTab::Account { ui.official.hide_legacy(); }
                ui.official.tab = next;
                cx.notify();
            },
        );
        let view = div().flex().flex_col().gap_3().child(nav);
        let view = view.when_some(self.official.feedback.as_ref(), |d, feedback|
            d.child(div().text_sm().text_color(p.warning).child(feedback.clone())));
        let file = button("official-pick-file", "预览已有存档 JSON", false, !busy)
            .on_click(cx.listener(|ui, _, window, cx| {
                if ui.tasks.busy() || ui.block_squad_exit("进入备份与导入", cx) { return; }
                ui.saves.invalidate_backup_preview();
                ui.saves.import_file.update(cx, |field, cx| field.set_value(String::new(), window, cx));
                ui.saves.preset_import();
                ui.navigate(Page::Backups, cx);
            }));
        if tab == OfficialTab::Account {
            let mut panel = if let Some(session) = &self.official.session {
                let sync = &self.official.auto_sync;
                let last = sync.last_success.map(|time| format!("最近读取 {}", time_label(time)))
                    .unwrap_or_else(|| "本次打开后尚未读取，请刷新快照。".into());
                card(cx, format!("官服 · {}", masked_uid(&session.uid)), last)
                    .when_some(sync.notice.as_ref(), |panel, notice| {
                        panel.child(div().text_sm().text_color(p.warning).child(notice.clone()))
                    })
                    .child(div().flex().flex_wrap().gap_2()
                        .child(button("official-refresh", "刷新只读快照", true, !busy)
                            .on_click(cx.listener(|ui, _, _, cx| ui.official_refresh(cx))))
                        .child(button("official-options", if self.official.account_options {
                            "收起账号管理"
                        } else { "账号管理" }, false, true)
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.official.account_options = !ui.official.account_options;
                                if !ui.official.account_options { ui.official.hide_legacy(); }
                                cx.notify();
                            }))))
                    .child(div().text_sm().text_color(p.muted)
                        .child("刷新仅更新官服快照，不会覆盖私服存档。"))
            } else {
                card(cx, "官服登录", "扫码或短信登录请使用官方客户端。桌面端不会读取客户端凭据，也无法接收登录结果。")
            };
            if signed_in && !self.official.account_options {
                return view.child(panel);
            }
            let more = button("official-more", if self.official.show_legacy {
                "收起兼容登录"
            } else { "兼容登录" }, false, !busy).on_click(cx.listener(|ui, _, _, cx| {
                if ui.official.show_legacy { ui.official.hide_legacy(); }
                else { ui.official.show_legacy = true; }
                cx.notify();
            }));
            panel = panel.child(div().flex().flex_wrap().gap_2()
                .when(!self.management_only, |row| row.child(
                    button("official-go-launch", "打开官服启动页", !signed_in, !busy)
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if ui.tasks.busy() || ui.block_squad_exit("切换到官服", cx) { return; }
                            ui.select_launch_target(crate::pages::remote_launch::LaunchTarget::Official, cx);
                            ui.navigate(Page::Launch, cx);
                        }))))
                .child(file)
                .child(more));
            if self.official.show_legacy {
                let ready = !self.value(Field::OfficialPhone, cx).is_empty()
                    && !self.field(Field::OfficialPassword).read(cx).value().is_empty();
                panel = panel.child(div().flex().flex_col().gap_2().max_w(px(560.))
                    .child(div().text_sm().text_color(p.muted)
                        .child("兼容读取器独立于官方客户端。仅在主动登录时读取，密码只用于本次登录。"))
                    .child(self.row("手机号", Field::OfficialPhone, None, cx))
                    .child(self.row("密码", Field::OfficialPassword, None, cx))
                    .child(div().flex().child(button("official-login", "登录并读取快照", true, !busy && ready)
                        .on_click(cx.listener(|ui, _, _, cx| ui.official_login(cx))))));
            }
            return view.child(panel.when_some(self.official.session.as_ref(), |panel, session| {
                panel.child(div().flex().flex_wrap().items_center().gap_2()
                    .child(div().flex_grow().text_xs().text_color(p.muted).child(format!(
                        "上次登录 {} · 客户端 {} · 资源 {}",
                        time_label(session.logged_in_at), session.client, session.assets
                    )))
                    .child(button("official-sign-out", "退出并移除本机快照", false, !busy)
                        .on_click(cx.listener(|ui, _, _, cx| ui.official_sign_out(cx)))))
            }));
        }

        let blocked = || card(cx, "需要官服快照", if signed_in {
            "已有本机登录记录，请刷新快照以核对有效性。"
        } else { "请先到「账号」使用兼容登录读取快照。" })
            .child(div().flex().flex_wrap().gap_2()
                .child(button("official-back-account", if signed_in { "刷新只读快照" } else { "前往账号" },
                    true, !signed_in || !busy)
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if signed_in { ui.official_refresh(cx); }
                        else { ui.official.tab = OfficialTab::Account; cx.notify(); }
                    })))
                .when(tab == OfficialTab::Save, |row| row.child(file)));
        if tab == OfficialTab::Sync {
            return view.child(if signed_in { self.render_official_auto_sync(cx) } else { blocked() });
        }
        let view = view.when(tab == OfficialTab::Gacha, |v| v.child(card(
            cx,
            "官服寻访记录",
            "官网仅可查询近 90 天记录，最近 30 分钟可能延迟。查询结果不会并入本机或导入记录。",
        )
        .child(
            button("official-gacha-history", "查询官服寻访记录 ↗", true, true)
                .on_click(cx.listener(|_, _, _, cx| cx.open_url(OFFICIAL_GACHA_HISTORY))),
        )));
        let Some(account) = &self.official.account else {
            if tab == OfficialTab::Gacha { return view; }
            return view.child(blocked());
        };

        if tab == OfficialTab::Save {
            let view = view.child(self.render_snapshot_sources(cx));
            let stats = account
                .get("account")
                .cloned()
                .unwrap_or_else(|| account.clone());
            let save = card(
                cx,
                "官服存档",
                "导入前请退出游戏。在「备份与导入」预览并确认后，整档写入本机私服的一个 UID，覆盖前会自动备份。",
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children([
                        format!("等级 {}", count(&stats, "level")),
                        format!(
                            "干员 {}（精英二 {}）",
                            count(&stats, "operators"),
                            count(&stats, "elite2")
                        ),
                        format!("已通关 {} 关", count(&stats, "clearedStages")),
                        format!("龙门币 {}", count(&stats, "gold")),
                        format!("合成玉 {}", count(&stats, "orundum")),
                        format!("至纯源石 {}", count(&stats, "originium")),
                        format!(
                            "理智 {}/{}",
                            count(&stats, "ap"),
                            count(&stats, "maxAp")
                        ),
                    ])
                    .map(|text| {
                        div()
                            .px_3()
                            .py_2()
                            .rounded(px(12.))
                            .text_sm()
                            .bg(p.surface)
                            .child(text)
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button("official-to-saves", "预览导入私服副本", true, !busy).on_click(
                            cx.listener(|this, _, window, cx| this.official_open_in_saves(window, cx)),
                        ),
                    )
                    .child(
                        button("official-reveal", "打开账号目录", false, !busy).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Ok(dir) = directory(&this.repo) {
                                    cx.reveal_path(&dir);
                                }
                            }),
                        ),
                    ),
            );

            return view.child(save);
        }

        if tab == OfficialTab::Gacha {
            let pools = card(
                cx,
                "卡池计数快照",
                "仅列本次同步的前 6 个卡池，保障计数只适用对应池的规则，不是逐抽记录，也不预测下次六星。",
            );
            let pools = match account["gacha"].as_array() {
                Some(list) if !list.is_empty() => {
                    let mut card = pools;
                    for pool in list.iter().take(6) {
                        card = card.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_sm()
                                        .child(pool["name"].as_str().unwrap_or("—").to_owned()),
                                )
                                .child(div().text_sm().text_color(p.muted).child(format!(
                                    "{}{}{}",
                                    match pool["open"].as_bool() {
                                        Some(true) => "开放中 · ",
                                        Some(false) => "已结束 · ",
                                        None => "",
                                    },
                                    draw_count(pool),
                                    pity(pool)
                                ))),
                        );
                    }
                    card
                }
                _ => pools.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("本次同步没有卡池计数，不能据此认定零抽。"),
                ),
            };
            let pools = pools.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        button("official-pools", "导出当前卡池详情", true, !busy)
                            .on_click(cx.listener(|this, _, _, cx| this.official_pools(cx))),
                    )
                    .when_some(
                        self.official
                            .pools
                            .as_ref()
                            .and_then(|value| value["path"].as_str()),
                        |row, path| {
                            row.child(
                                div()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child(path.to_owned()),
                            )
                        },
                    ),
            );

            return view.child(pools);
        }

        let mut replay = card(
            cx,
            "录像",
            "向官服请求该关已保存的原生录像，导出 ZIP 与其中的 Journal；不会提交结算，也不会上传录像。",
        )
        .child(self.row("关卡", Field::OfficialStage, None, cx))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(button("official-replay", "导出录像", true, !busy).on_click(
                    cx.listener(|this, _, _, cx| this.official_replay(cx)),
                ))
                .when(self.official.replay.is_some(), |row| {
                    row.child(
                        button("official-to-replay", "在回放检查中打开", false, !busy).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.official_open_in_replay(window, cx)
                            }),
                        ),
                    )
                }),
        );
        if account["replays"].as_array().is_some_and(|rows| !rows.is_empty()) {
            replay = replay.child(div().text_sm().text_color(p.muted).child(format!(
                "已有 {} 关录像，可在关卡候选里搜索或选择。", count(account, "stageCount")
            )));
        }
        view.child(replay)
    }
}

fn draw_count(pool: &Value) -> String {
    pool["pulls"].as_u64().map_or_else(|| "次数未知".into(), |n| format!("已抽 {n}"))
}

fn pity(pool: &Value) -> String {
    match pool["attain6Count"].as_u64() {
        Some(count) => format!(" · 本池首六星保障计数 {count}"),
        None => String::new(),
    }
}
