#![cfg_attr(windows, windows_subsystem = "windows")]

mod appearance;
mod backend;
#[path = "../../xtask/src/shared/catalog.rs"]
pub mod tool_catalog;
#[path = "../../xtask/src/shared/toolchain.rs"]
mod toolchain;
mod native;
mod commands;
mod game_ui;
mod assets;
mod presentation;
mod features;
mod flows;
mod log_view;
mod pages;
mod reports;
mod catalog;
mod save_profiles;
mod search_select;
mod service;
mod service_status;
mod smoke;
mod tasks;
mod visual;
mod window;
mod workspace;
mod finder;
#[cfg(windows)]
mod window_motion;

use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Duration,
};

use anyhow::{Context as _, Result, ensure};
use gpui::{
    App, AppContext, Application, Bounds, Context, Entity, TitlebarOptions, Window, WindowBounds,
    WindowOptions, px, size,
};
use gpui_component::{
    Root,
    input::{InputEvent, InputState},
};

use catalog::resources::Release;
use commands::Tool;
use reports::preview;
use smoke::Smoke;
use tasks::{TaskCommand, Tasks, Update};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Page {
    Launch,
    Tools,
    Releases,
    History,
    Solve,
    Replay,
    Planner,
    Story,
    Friends,
    Maintenance,
    Versions,
    Backups,
    SaveLibrary,
    Official,
    Client,
    Server,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Field {
    GamePort,
    ManagePort,
    Regulation,
    GameDir,
    ThemeBackground,
    ThemePanel,
    ThemeText,
    ThemeAccent,
    RemoteName,
    RemoteOrigin,
    ReleaseRoot,
    AssetProfile,
    HistorySearch,
    HistorySlot,
    HistoryDay,
    PlayerUid,
    ImportFile,
    RoomKey,
    Stage,
    Replay,
    OfficialPhone,
    OfficialPassword,
    OfficialStage,
}
struct Desktop {
    workspace_focus: gpui::FocusHandle,
    appearance: appearance::Appearance,
    appearance_error: bool,
    custom_theme_inputs: [Entity<InputState>; 4],
    theme_feedback: Option<String>,
    repo: PathBuf,
    management_only: bool,
    page: Page,
    workspace: workspace::Workspace,
    finder: finder::Finder,
    launch: pages::connection::LaunchPage,
    artwork: presentation::artwork::Artwork,
    client_live: pages::client_live::ClientLive,
    client_panel: pages::client_live::ClientPanel,
    battle: pages::battle_plan::Ui,
    replay_import: bool,
    client_log_source: String,
    server_page: pages::connection::ServerPage,
    task_details: bool,
    releases: Vec<Release>,
    resources: pages::releases::ResourcePage,
    resource_tab: pages::releases::ResourceTab,
    selected: usize,
    service: Option<service::LocalService>,
    service_log: Option<PathBuf>,
    service_status: String,
    local_status: service_status::Status,
    external_server: Option<(service_status::External, service_status::Sample)>,
    server_watch: service_status::Watch,
    profiles: save_profiles::Profiles,
    profile_error: Option<String>,
    profile_cleanup: Option<String>,
    allow_save_writes: bool,
    saves: pages::saves::SavesPage,
    official: pages::official::OfficialPage,
    stories: pages::story::Stories,
    friends: pages::friends::FriendsPage,
    game_port: Entity<InputState>,
    manage_port: Entity<InputState>,
    regulation: Entity<InputState>,
    game_dir: Entity<InputState>,
    remote_name: Entity<InputState>,
    remote_origin: Entity<InputState>,
    settings_tab: pages::connection::SettingsTab,
    connections: pages::remote_launch::Connections,
    release_root: Entity<InputState>,
    asset_profile: Entity<InputState>,
    history: features::history::HistoryPage,
    player_uid: Entity<InputState>,
    room_key: Entity<InputState>,
    room_cursor: Option<String>,
    stage: Entity<InputState>,
    replay: Entity<InputState>,
    official_roster: Option<PathBuf>,
    official_replay: Option<PathBuf>,
    pending_resource: Option<String>,
    versions: pages::versions::VersionsPage,
    planner: pages::planner::PlannerUi,
    client_solver: pages::client_solver::Ui,
    tasks: Tasks,
    search_select: search_select::State,
}

fn launch_value(key: &str) -> String {
    std::env::var(format!("DTNEXT_GUI_{key}")).unwrap_or_default()
}
fn launch_path(key: &str) -> Result<Option<PathBuf>> {
    let value = launch_value(key);
    (!value.is_empty())
        .then(|| backend::local(&value))
        .transpose()
}
fn path_text(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}
fn input(
    window: &mut Window,
    cx: &mut App,
    hint: &'static str,
    text: String,
) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
    if !text.is_empty() {
        input.update(cx, |input, cx| input.set_value(text, window, cx));
    }
    input
}

impl Desktop {
    fn new(
        repo: PathBuf,
        management_only: bool,
        appearance: appearance::Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let custom = appearance::load_custom(&repo);
        let resources = pages::releases::ResourcePage::new(&repo, window, cx);
        let releases = resources.registry.root.clone().unwrap_or_else(|| repo.join("data/resources"));
        let empty = String::new();
        let game_directory = pages::connection::preferred_game_directory(&repo);
        let prefer_maxed = launch_value("MAXED") == "1";
        let (profiles, profile_error, profile_cleanup) = match save_profiles::Profiles::load(&repo, prefer_maxed) {
            Ok(mut profiles) => {
                let notice = match profiles.recycle_legacy(&repo) {
                    Ok(0) => None,
                    Ok(count) => Some(format!("已将 {count} 个旧格式存档移入回收区。")),
                    Err(error) => Some(format!("自动回收旧存档失败：{error:#}")),
                };
                (profiles, None, notice)
            }
            Err(error) => (save_profiles::Profiles::defaults(prefer_maxed), Some(format!("{error:#}")), None),
        };
        let this = Self {
            workspace_focus: cx.focus_handle(),
            appearance,
            appearance_error: false,
            custom_theme_inputs: [custom.background, custom.panel, custom.text, custom.accent]
                .map(|color| input(window, cx, "#RRGGBB", format!("#{color:06X}"))),
            theme_feedback: None,
            connections: pages::remote_launch::Connections::load(&repo),
            official: pages::official::OfficialPage::new(&repo, window, cx),
            stories: pages::story::Stories::new(window, cx),
            friends: pages::friends::FriendsPage::new(window, cx),
            management_only,
            page: if management_only { Page::Releases } else { Page::Launch },
            workspace: workspace::Workspace::default(),
            finder: finder::Finder::new(&repo, window, cx),
            repo,
            launch: Default::default(),
            artwork: Default::default(),
            client_live: Default::default(),
            client_panel: Default::default(),
            battle: pages::battle_plan::Ui::default(),
            replay_import: false,
            client_log_source: "unity".into(),
            server_page: Default::default(),
            task_details: false,
            releases: Vec::new(),
            resources,
            resource_tab: Default::default(),
            selected: 0,
            service: None,
            service_log: None,
            service_status: "未启动".into(),
            local_status: service_status::Status::new(service_status::State::Stopped),
            external_server: None,
            server_watch: Default::default(),
            profiles,
            profile_error,
            profile_cleanup,
            allow_save_writes: false,
            saves: pages::saves::SavesPage::new(window, cx),
            game_port: input(
                window,
                cx,
                "游戏端口",
                std::env::var("DTNEXT_GUI_GAMEPORT").unwrap_or_else(|_| "18443".into()),
            ),
            manage_port: input(
                window,
                cx,
                "管理端口",
                std::env::var("DTNEXT_GUI_MANAGEPORT").unwrap_or_else(|_| "18444".into()),
            ),
            regulation: input(
                window,
                cx,
                "可选：与所选发布匹配的卫戍规程 JSON",
                launch_value("REGULATIONPATH"),
            ),
            game_dir: input(window, cx, "", game_directory),
            remote_name: input(window, cx, "例如：朋友的测试服", empty.clone()),
            remote_origin: input(window, cx, "https://server.example.com:8443", empty.clone()),
            settings_tab: Default::default(),
            release_root: input(
                window,
                cx,
                "资源发布根目录",
                std::env::var("DTNEXT_GUI_RELEASEROOT").unwrap_or_else(|_| path_text(&releases)),
            ),
            asset_profile: input(window, cx, "可选：现有分发 TOML，不应用", empty.clone()),
            history: features::history::HistoryPage::new(window, cx),
            player_uid: input(window, cx, "玩家 UID", empty.clone()),
            room_key: input(window, cx, "卫戍房间号或玩家 UID", empty.clone()),
            room_cursor: None,
            stage: input(window, cx, "关卡代码或 stageId，例如 H8-4", "H8-4".into()),
            official_roster: None,
            official_replay: None,
            pending_resource: None,
            versions: Default::default(),
            replay: input(window, cx, "录屏 AVI、部署方案、Journal 或原生报告 JSON", empty.clone()),
            planner: pages::planner::PlannerUi::default(),
            client_solver: pages::client_solver::Ui::default(),
            tasks: Tasks::default(),
            search_select: Default::default(),
        };
        this.observe_save_selection(cx);
        this.observe_friends(cx);
        this.observe_search_select(cx);
        for field in &this.custom_theme_inputs {
            cx.subscribe(field, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
        }

        for field in [&this.official.phone, &this.official.password] {
            cx.subscribe(field, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
        }
        this
    }

    fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        self.search_select.close();
        self.finder.close();
        self.workspace.enter(self.page, page);
        if page == Page::Solve {
            self.load_save_display_catalog(cx);
        }
        if self.page == Page::Official && page != Page::Official { self.official.hide_legacy(); }
        if self.page == Page::Backups && page != Page::Backups {
            self.saves.invalidate_backup_preview();
        }
        if self.page == Page::Launch && page != Page::Launch {
            self.launch.cancel_guided();
        }
        if self.page == Page::Versions && page != Page::Versions {
            self.abandon_version_change();
        }
        if self.page != page && !self.tasks.busy() {
            self.task_details = false;
        }
        self.page = page;
        self.ensure_save_overview(cx);
        self.ensure_artwork(cx);
        if page == Page::Launch {
            if self.connections.target == pages::remote_launch::LaunchTarget::Local {
                self.find_existing_server(cx);
            }
        }
        if page == Page::Server {
            self.find_existing_server(cx);
            self.start_server_log_follow(cx);
        }
        self.ensure_history_catalog(cx);
        if page == Page::Friends && !self.tasks.busy() {
            self.refresh_friends(cx);
        }
        self.ensure_versions(cx);
        cx.notify();
    }

    fn select_release(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.tasks.busy()
            && self.service.is_none()
            && index <= self.releases.len()
            && self.selected != index
        {
            self.search_select.close();
            self.history.invalidate_catalog();
            self.selected = index;
            self.drop_save_display_catalog();
            self.clear_save_artwork();
            self.ensure_save_overview(cx);
            self.tasks.results.remove(&Page::Releases);
            self.ensure_history_catalog(cx);
            cx.notify();
        }
    }

    fn field(&self, field: Field) -> &Entity<InputState> {
        match field {
            Field::GamePort => &self.game_port,
            Field::ManagePort => &self.manage_port,
            Field::Regulation => &self.regulation,
            Field::GameDir => &self.game_dir,
            Field::ThemeBackground => &self.custom_theme_inputs[0],
            Field::ThemePanel => &self.custom_theme_inputs[1],
            Field::ThemeText => &self.custom_theme_inputs[2],
            Field::ThemeAccent => &self.custom_theme_inputs[3],
            Field::RemoteName => &self.remote_name,
            Field::RemoteOrigin => &self.remote_origin,
            Field::ReleaseRoot => &self.release_root,
            Field::AssetProfile => &self.asset_profile,
            Field::HistorySearch => &self.history.search,
            Field::HistorySlot => &self.history.slot,
            Field::HistoryDay => &self.history.day,
            Field::PlayerUid => &self.player_uid,
            Field::ImportFile => &self.saves.import_file,
            Field::RoomKey => &self.room_key,
            Field::Stage => &self.stage,
            Field::Replay => &self.replay,
            Field::OfficialPhone => &self.official.phone,
            Field::OfficialPassword => &self.official.password,
            Field::OfficialStage => &self.official.stage,
        }
    }
    fn value(&self, field: Field, cx: &App) -> String {
        self.field(field).read(cx).value().trim().to_owned()
    }
    fn refresh_releases(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.service.is_some() {
            return;
        }
        self.search_select.close();
        self.history.invalidate_catalog();
        self.drop_save_display_catalog();
        self.clear_save_artwork();
        self.tasks.results.remove(&Page::Releases);
        self.tasks.origin = None;
        self.tasks.directory = None;
        self.tasks.lines.clear();
        self.tasks.status = match self.scan_releases(cx) {
            Ok(rejected) => format!(
                "发现 {} 份本机资源，跳过 {rejected} 份校验失败的资源。",
                self.releases.len()
            ),
            Err(e) => format!("{e:#}"),
        };
        self.ensure_history_catalog(cx);
        cx.notify();
    }
    fn scan_releases(&mut self, cx: &App) -> Result<usize> {
        let old = self.releases.get(self.selected).map(|r| r.id.clone());
        let old_root = self.resources.scanned_root.take();
        self.releases.clear();
        self.selected = 0;
        self.launch.resource_pinned = false;
        self.resources.recycled.clear();
        let default_root = self.repo.join("data/resources");
        let root = if self.using_default_resource_root(cx) && !default_root.try_exists()? {
            // 新解压的桌面包不带资源。空库完成扫描后即可在资源页导入首个发布。
            backend::subdirs(&self.repo, &["data", "resources"])?
        } else {
            backend::local(&self.value(Field::ReleaseRoot, cx))?
        };
        let index = crate::catalog::resources::releases(&root)?;
        self.resources.registry = crate::catalog::resources::registry::Registry::load(&self.repo)?;
        let library = self.resources.registry.library(&root);
        let hidden = library.hidden_groups(&index.all);
        let default = index.all.get(index.selected).map(|r| r.id.clone());
        let (recycled, visible) = index.all.into_iter().partition(|r| hidden.contains(&r.group));
        self.resources.recycled = recycled;
        self.releases = visible;
        let find = |id: &str| self.releases.iter().position(|r| r.id == id);
        // 未命中时用列表尾后位置表示未选；固定项暂时缺失也不能改用其它内容。
        self.launch.resource_pinned = library.selected.is_some();
        self.selected = if let Some(pin) = library.selected.as_deref() {
            find(pin).unwrap_or(self.releases.len())
        } else {
            let preferred = old.as_deref()
                .filter(|_| old_root.as_ref() == Some(&root))
                .and_then(find)
                .or_else(|| default.as_deref().and_then(find))
                .unwrap_or(0);
            if self.external_server.is_none() && self.installed_resource_versions(cx).is_some() {
                self.matching_installed_resource(preferred, cx).unwrap_or(self.releases.len())
            } else {
                preferred
            }
        };
        self.resources.scanned_root = Some(root);
        Ok(index.rejected)
    }
    fn refresh_prepared_resource(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.pending_resource.take() else {
            return;
        };
        self.history.invalidate_catalog();
        self.drop_save_display_catalog();
        self.clear_save_artwork();
        let result = self.scan_releases(cx).and_then(|_| {
            self.releases
                .iter()
                .position(|release| release.id == id)
                .context("新资源未通过本机目录校验。")
        });
        match result {
            Ok(_) if self.launch.resource_pinned => {
                self.tasks.status = "资源已准备，仍保留手动固定的版本。".into();
            }
            Ok(index) if self.matching_installed_resource(index, cx) == Some(index) => {
                self.select_release(index, cx);
                self.launch.resource_prepared();
                self.tasks.status = "资源就绪，现在可以启动本机私服。".into();
            }
            Ok(_) => self.tasks.status = "资源已准备，但与检测结果不符，请重新检测游戏安装。".into(),
            Err(err) => self.tasks.status = format!("{err:#}"),
        }
    }
    fn using_default_resource_root(&self, cx: &App) -> bool {
        let p = self.value(Field::ReleaseRoot, cx);
        let expected = self.repo.join("data/resources");
        Path::new(&p) == Path::new(&path_text(&expected))
            || backend::local(&p)
                .ok()
                .zip(expected.canonicalize().ok())
                .is_some_and(|(selected, default)| selected == default)
    }
    fn receive_resource_preparation(&mut self, value: &serde_json::Value) -> Result<Vec<String>> {
        let candidate = value["candidate"]["release"]
            .as_str()
            .context("准备结果缺少资源 ID")?;
        // The current window will rescan via the pending task completion (with App access).
        let id = candidate.to_owned();
        ensure!(
            id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "准备结果的资源 ID 无效"
        );
        self.pending_resource = Some(id);
        Ok(vec!["资源已准备好，不会更改正在使用的资源或存档。".into()])
    }
    fn release(&self) -> Result<&Release> {
        self.releases
            .get(self.selected)
            .context("未找到可用的离线内容包。请在「本机资源」打开包含 releases 子目录的资源库，再返回重试。")
    }
    fn choose(
        &mut self,
        field: Field,
        directories: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: Some("选择".into()),
        });
        let input = self.field(field).clone();
        let desktop = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(paths))) = picker.await {
                    if let Some(path) = paths.first() {
                        let selected = path_text(path);
                        let _ = cx.update(|window, cx| {
                            if matches!(field, Field::GameDir) {
                                let _ = desktop.update(cx, |ui, cx| {
                                    ui.set_game_directory(selected, window, cx);
                                });
                                return;
                            }
                            input.update(cx, |input, cx| input.set_value(selected.clone(), window, cx));
                            let _ = desktop.update(cx, |ui, cx| {
                                ui.search_select.remember(field, selected);
                                ui.search_select.close();
                                match field {
                                    Field::ReleaseRoot => ui.scan_and_save_resource_library(cx),
                                    _ => cx.notify(),
                                }
                            });
                        });
                    }
                }
            })
            .detach();
    }
    fn open_report(&self, cx: &App) {
        if let Some(path) = &self.tasks.directory {
            cx.reveal_path(path);
        }
    }

    fn run(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let command = self.prepare_tool(tool, cx);
        self.start_task(command, cx);
    }

    fn start_task(&mut self, prepared: Result<TaskCommand>, cx: &mut Context<Self>) {
        let command = match prepared {
            Ok(command) => command,
            Err(e) => {
                self.workspace.ledger.reject(self.page,&format!("{e:#}"));
                self.tasks.reject(self.page, format!("{e:#}"));
                self.finish_official_read();
                cx.notify();
                return;
            }
        };
        if !self.tasks.try_start(command, self.page) {
            return;
        }
        self.begin_receipt();
        self.workspace.report = None;
        self.task_details = false;
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(150)).await;
                let busy = this.update(cx, |ui, cx| {
                    match ui.tasks.poll() {
                        Update::Pending => {}
                        Update::Changed => {
                            // Cancelled and failed jobs also finish on this branch.
                            ui.discard_inactive_server_query();
                            cx.notify();
                        }
                        Update::Complete {
                            output,
                            status,
                            report,
                        } => {
                            if status.success() && ui.tasks.origin == Some(Page::Maintenance) {
                                ui.invalidate_versions();
                            }
                            if !ui.discard_inactive_server_query() {
                                output.finish(ui, report, status);
                            }
                            ui.refresh_prepared_resource(cx);
                            ui.observe_running_client(cx);
                            ui.ensure_artwork(cx);
                            cx.notify();
                        }
                    }
                    let running = ui.tasks.busy();
                    ui.update_launch_task(cx);
                    if !running {
                        ui.finish_squad_job();
                        ui.finish_save_write();
                        ui.finish_official_read();
                        ui.remember_result();
                        ui.match_startup_resource(cx);
                        ui.ensure_history_catalog(cx);
                        ui.ensure_save_overview(cx);
                        if ui.tasks.origin != Some(Page::Versions) {
                            ui.ensure_versions(cx);
                        }
                        let entity = cx.entity().downgrade();
                        cx.defer(move |app| {
                            let _ = entity.update(app, |ui, cx| {
                                ui.check_unconfirmed_squad(cx);
                                if !ui.tasks.busy() { ui.continue_guided_launch(cx); }
                            });
                        });
                    }
                    running
                });
                if !matches!(busy, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn replay(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        if self.open_recorded_video(cx) { return; }
        let input = backend::local(&self.value(Field::Replay, cx)).and_then(|p| {
            let value = backend::read_json(&p, 16 * 1024 * 1024)?;
            Ok((p, value))
        });
        self.show_replay(input, cx);
    }

    fn show_replay(&mut self, input: Result<(PathBuf, serde_json::Value)>, cx: &mut Context<Self>) {
        self.tasks.origin = Some(Page::Replay);
        self.tasks.directory = input.as_ref().ok().and_then(|(p, _)| p.parent()).map(Path::to_owned);
        self.tasks.visual = None;
        self.battle.open_journal(input.as_ref().ok().map(|(_, v)| v));
        match input.and_then(|(_, v)| {
            ensure!(v.is_object(), "请选择部署方案、Journal 或原生报告 JSON");
            if v.get("plan").is_some() && v.get("frames_per_second").is_some() {
                let (sheet, lines) = pages::battle_plan::Sheet::parse(&v)?;
                self.battle.step = 0;
                return Ok((Some(visual::Visual::Battle(sheet)), lines));
            }
            let lines = pages::replay_report::result(&v).ok().filter(|_| v["actions"].is_array())
                .unwrap_or_else(|| preview(&v, 180));
            Ok((visual::Visual::replay(&v), lines))
        }) {
            Ok((visual, lines)) => {
                self.tasks.visual = visual;
                self.tasks.lines = lines;
                self.tasks.status = "已读取回放；没有启动游戏。".into();
            }
            Err(e) => {
                self.tasks.lines.clear();
                self.tasks.status = format!("{e:#}");
            }
        }
        self.remember_result();
        if self.battle.has_journal() { self.workspace.report = None; }
        cx.notify();
    }
    fn local_service(&mut self, cx: &mut Context<Self>) {
        if self.service.is_some() && self.block_squad_exit("停服", cx) {
            return;
        }
        if self.tasks.busy() {
            return;
        }
        if self.service.is_some() {
            self.preview_service_stop(cx);
            return;
        }
        let result = (|| -> Result<_> {
            let game = self
                .value(Field::GamePort, cx)
                .parse()
                .context("游戏端口无效")?;
            let manage = self
                .value(Field::ManagePort, cx)
                .parse()
                .context("管理端口无效")?;
            let value = self.value(Field::Regulation, cx);
            let regulation = (!value.is_empty())
                .then(|| backend::local(&value))
                .transpose()?;
            ensure!(self.profile_error.is_none(), "存档库未能加载，请先查看存档页");
            ensure!(self.external_server.is_none(), "已有本机服务正在运行；请在启动它的窗口停服，或继续当前游戏");
            let slot = self.profiles.active();
            let _catalog_lease = save_profiles::Profiles::catalog_lock(&self.repo)?;
            let disk = save_profiles::Profiles::load(&self.repo, slot.template.maxed())?;
            ensure!(disk.slots.iter().any(|s| s.id == slot.id && !s.removed),
                "此存档已从列表移除，请重新打开控制台");
            service::LocalService::start(
                &self.repo,
                self.release()?,
                game,
                manage,
                slot,
                regulation.as_deref(),
                self.allow_save_writes,
            )
        })();
        self.watch_local_service(result, cx);
    }

    fn watch_local_service(&mut self, result: Result<service::LocalService>, cx: &mut Context<Self>) {
        match result {
            Ok(service) => {
                self.saves.invalidate_preview();
                self.set_service_log(&service);
                self.service_status = format!(
                    "正在核对服务 · 游戏端口 {} · 管理端口 {}。关闭工具箱后仍将托管。",
                    service.game_port, service.manage_port,
                );
                self.external_server = None;
                self.server_watch.choices.clear();
                self.server_watch.selected = None;
                let service_id = service.id();
                self.server_watch.restart(service_status::Discovery::Idle);
                self.local_status = service_status::Status::new(service_status::State::Starting);
                self.service = Some(service);
                self.follow_service_status(service_id, cx);
                let executor = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    loop {
                        executor.timer(Duration::from_millis(500)).await;
                        let Ok(active) = this.update(cx, |ui, cx| {
                            let Some(service) = &mut ui.service else {
                                return false;
                            };
                            if service.id() != service_id { return false; }
                            match service.status() {
                                Ok(None) => true,
                                Ok(Some(clean)) => {
                                    ui.service_status = if clean {
                                        "已完成存档落盘并停服。".into()
                                    } else {
                                        "进程已退出，没有收到完整保存回执。请检查服务日志。".into()
                                    };
                                    ui.local_status = service_status::Status::new(
                                        if clean { service_status::State::Stopped } else { service_status::State::Failed }
                                    );
                                    ui.service = None;
                                    ui.discard_inactive_server_query();
                                    ui.saves.invalidate_preview();
                                    ui.ensure_save_overview(cx);
                                    if ui.showing_local_status() { ui.find_existing_server(cx); }
                                    cx.notify();
                                    false
                                }
                                Err(e) => {
                                    ui.local_status = service_status::Status::new(service_status::State::Failed);
                                    ui.service_status = format!("无法读取服务进程状态：{e}");
                                    cx.notify();
                                    false
                                }
                            }
                        }) else {
                            break;
                        };
                        if !active {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(e) => {
                self.local_status = service_status::Status::new(service_status::State::Failed);
                self.service_status = format!("{e:#}");
            }
        }
        cx.notify();
    }
}

fn history_key(value: &str) -> bool {
    (1..=96).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

fn find_repo() -> Result<(PathBuf, bool, String)> {
    // 只从本进程定位。快捷方式或旧版工作目录不是配置 / 存档的可信来源。
    let executable = std::env::current_exe()?;
    for dir in executable.ancestors().skip(1) {
        let manifest = dir.join("build-manifest.json");
        if manifest.try_exists().context("无法访问桌面清单")? {
            let info = backend::read_json(&manifest, 1024 * 1024)
                .context("桌面清单损坏，请从完整安装包修复")?;
            ensure!(info["schema"] == 1, "桌面清单版本不受支持");
            let management = match info["platform"].as_str() {
                Some("windows-x64-desktop") => false,
                Some("windows-x64-management") => true,
                _ => anyhow::bail!("这不是可用的 Windows 桌面包，请重新完整解压"),
            };
            ensure!(dir.join("config/dtnext.toml").is_file(),
                "桌面包不完整，未找到服务配置，请完整解压后重试");
            let label = workspace::feedback_build(&info).unwrap_or_else(|| "发行版本未核实".into());
            return Ok((backend::local(&path_text(dir))?, management, label));
        }
        ensure!(!dir.join(crate::tool_catalog::LAUNCHER).is_file(),
            "发行包缺少 build-manifest.json，请修复当前版本");
        if dir.join("Cargo.toml").is_file() && dir.join("tools/gpui/Cargo.toml").is_file()
            && dir.join("start-gui.vbs").is_file()
        {
            return Ok((backend::local(&path_text(dir))?, false, "本地源码构建（提交未核实）".into()));
        }
    }
    anyhow::bail!("请完整解压 Windows 桌面包，或从开发仓库运行 cargo xtask run gui")
}

fn main() -> Result<()> {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == native::JOB) {
        std::process::exit(native::entry());
    }
    let diagnostic = std::env::args()
        .nth(1)
        .is_some_and(|arg| arg.starts_with("--smoke-"));
    let _logging = find_repo().ok().and_then(|(repo, _, _)| {
        match dtnext_log::init(dtnext_log::Config {
            file: Some(repo.join("run/native-gpui/logs").join(format!("gui-{}.log", std::process::id()))),
            console: dtnext_log::Console::Off,
            ..Default::default()
        }, "gui") {
            Ok(guard) => Some(guard),
            Err(error) => {
                dtnext_log::report_error("gui-log", &error);
                #[cfg(windows)]
                if !diagnostic {
                    show_startup_dialog("DoctorateNext · 日志提示", &format!("日志文件不可用，桌面仍将继续启动：{}", dtnext_log::sanitize(&error.to_string())), 0x30);
                }
                None
            }
        }
    });
    dtnext_log::info!("desktop started");
    let result = run();
    #[cfg(windows)]
    if !diagnostic {
        if let Err(error) = result {
            dtnext_log::error!(error = %dtnext_log::sanitize(&format!("{error:#}")), "desktop startup failed");
            show_startup_error(&dtnext_log::sanitize(&format!("{error:#}")));
            return Err(error);
        }
    }
    #[cfg(not(windows))]
    let _ = diagnostic;
    result
}

#[cfg(windows)]
fn show_startup_error(message: &str) {
    show_startup_dialog("DoctorateNext · 启动失败", message, 0x10);
}

#[cfg(windows)]
fn show_startup_dialog(title: &str, message: &str, flags: u32) {
    use std::ffi::c_void;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(
            owner: *mut c_void,
            text: *const u16,
            title: *const u16,
            flags: u32,
        ) -> i32;
    }
    let message: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    // The strings remain alive for the synchronous dialog; no main window exists yet.
    unsafe { MessageBoxW(std::ptr::null_mut(), message.as_ptr(), title.as_ptr(), flags) };
}

fn run() -> Result<()> {
    let (repo, management_only, build_label) = find_repo()?;
    let smoke = Smoke::parse()?;
    let history_entry = std::env::args()
        .nth(1)
        .is_some_and(|arg| arg == "--history");
    let failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let result_flag = failed.clone();
    Application::new()
        .with_assets(game_ui::GameAssets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            let appearance = appearance::load(&repo);
            appearance.apply(cx);
            let preferred = size(px(1096.), px(736.));
            let initial = cx.primary_display().map_or(preferred, |display| {
                let screen = display.bounds().size;
                size(preferred.width.min(screen.width * 0.88), preferred.height.min(screen.height * 0.83))
            });
            let bounds = Bounds::centered(None, initial, cx);
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let testing = smoke.is_some();
            let success_flag = result_flag.clone();
            let result = cx.open_window(
                WindowOptions {
                    show: !testing,
                    window_min_size: Some(size(px(560.).min(initial.width), px(400.).min(initial.height))),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("DoctorateNext".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    let desktop = cx.new(|cx| {
                        let mut ui = Desktop::new(repo, management_only, appearance, window, cx);
                        ui.workspace.ledger.build = build_label;
                        if history_entry && !ui.management_only {
                            ui.page = Page::History;
                            ui.history.standalone = true;
                        }
                        ui
                    });
                    #[cfg(windows)]
                    window_motion::install(window);
                    if !testing {
                        desktop.update(cx, |ui, cx| {
                            ui.refresh_releases(cx);
                            if !history_entry {
                                ui.find_existing_server(cx);
                            }
                            if !ui.management_only {
                                ui.inspect_client_at_startup(cx);
                            }
                        });
                        let weak = desktop.downgrade();
                        window.on_window_should_close(cx, move |_, cx| {
                            weak.update(cx, |ui, cx| {
                                if ui.block_squad_exit("关闭窗口", cx) {
                                    return false;
                                }
                                ui.launch.cancel_guided();
                                if ui.tasks.prevent_close() {
                                    cx.notify();
                                    return false;
                                }
                                // Owned server holds its own lease. Only an explicit, confirmed
                                // stop asks it to flush; closing the window simply releases UI control.
                                true
                            })
                            .unwrap_or(true)
                        });
                    }
                    if let Some(smoke) = smoke {
                        smoke.run(window, &desktop, cx, success_flag);
                    }
                    cx.new(|cx| Root::new(desktop, window, cx))
                },
            );
            if let Err(e) = result {
                result_flag.store(true, Ordering::Relaxed);
                if testing {
                    dtnext_log::diagnostic!("打开 GPUI 控制台失败：{e:#}");
                } else {
                    #[cfg(windows)]
                    show_startup_error(&format!("打开桌面窗口失败：{e:#}"));
                }
                cx.quit();
            } else if !testing {
                cx.activate(true);
            }
        });
    if failed.load(Ordering::Relaxed) {
        std::process::exit(1);
    }
    Ok(())
}
