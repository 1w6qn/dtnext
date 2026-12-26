mod art;
mod console;
mod controls;
mod dialogs;
mod logs;
mod official_import;
mod official_observation;
mod pages;
mod tasks;

use anyhow::{Context as _, Result, ensure};
use gpui::{prelude::*, *};
use gpui_component::{
    Root, TitleBar,
    input::{Input, InputState},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::{
    appearance::{self, Appearance, CustomColors, Palette},
    backend, job,
    library::{self, Library},
    native, path_text,
    service::{self, Backup, Service},
};
use controls::*;
use dialogs::Dialog;

fn resource_date(version: &str) -> String {
    let parts: Vec<_> = version.split('-').collect();
    if parts.len() == 7
        && parts[..6]
            .iter()
            .all(|v| v.len() == 2 && v.bytes().all(|b| b.is_ascii_digit()))
        && parts[6].bytes().all(|b| b.is_ascii_digit())
    {
        let parsed = || -> Option<chrono::NaiveDateTime> {
            let y = 2000 + parts[0].parse::<i32>().ok()?;
            let date =
                chrono::NaiveDate::from_ymd_opt(y, parts[1].parse().ok()?, parts[2].parse().ok()?)?;
            date.and_hms_opt(
                parts[3].parse().ok()?,
                parts[4].parse().ok()?,
                parts[5].parse().ok()?,
            )
        };
        if let Some(date) = parsed() {
            return date.format("%Y-%m-%d %H:%M:%S").to_string();
        }
    }
    "资源时间未知".to_owned()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Page {
    #[default]
    Home,
    Resources,
    Saves,
    Client,
    Server,
    Logs,
    OfficialObservation,
    Settings,
}

impl Page {
    const MENU: &[(Self, &'static str)] = &[
        (Self::Home, "home"),
        (Self::Resources, "layers"),
        (Self::Saves, "archive"),
        (Self::Client, "monitor"),
        (Self::Server, "server"),
        (Self::OfficialObservation, "requests"),
        (Self::Logs, "terminal"),
        (Self::Settings, "settings"),
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Home => "启动台",
            Self::Resources => "资源版本",
            Self::Saves => "存档管理",
            Self::Client => "客户端",
            Self::Server => "服务端",
            Self::Logs => "运行日志",
            Self::OfficialObservation => "官服抓包",
            Self::Settings => "设置",
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    start: Page,
    minimize: bool,
    custom: CustomColors,
}

#[derive(Clone, Copy)]
enum BridgeFiles {
    Missing,
    MissingProxy,
    Installable,
    Unverified,
    UpdateAvailable,
    Current,
}

struct ClientComponents<'a> {
    installed: bool,
    files: BridgeFiles,
    plugin_issue: Option<&'a str>,
}

impl ClientComponents<'_> {
    fn can_edit_plugins(&self) -> bool {
        self.installed && self.plugin_issue.is_none()
    }
}

enum BackupView {
    Slots,
    Loading,
    Records(Vec<Backup>),
}

struct Desktop {
    consoles: std::collections::HashMap<u32, WindowHandle<Root>>,
    repo: PathBuf,
    art: art::Artwork,
    page: Page,
    prefs: Preferences,
    theme: Appearance,
    library: Library,
    client: Value,
    service: Option<Service>,
    services: Vec<Service>,
    service_refresh: Option<Task<()>>,
    backups: BackupView,
    logs: logs::Logs,
    observation: official_observation::Observation,
    official: bool,
    history: bool,
    dialog: Option<Dialog>,
    busy: Option<&'static str>,
    feedback: Option<(String, bool)>,
    notice_seq: u64,
}

impl Desktop {
    fn components(&self) -> ClientComponents<'_> {
        let installed = self.client["bridgeStatus"] == "registered";
        let artifact = &self.client["bridgeArtifact"];
        let files = if artifact["bridgeReady"] != true {
            BridgeFiles::Missing
        } else if self.client["bridgeStatus"] == "clean" {
            if artifact["proxyReady"] == true {
                BridgeFiles::Installable
            } else {
                BridgeFiles::MissingProxy
            }
        } else if !installed {
            BridgeFiles::Unverified
        } else if artifact["updateAvailable"] == true {
            BridgeFiles::UpdateAvailable
        } else {
            BridgeFiles::Current
        };
        ClientComponents {
            installed,
            files,
            plugin_issue: self.client["pluginToolIssue"].as_str(),
        }
    }

    fn new(
        repo: PathBuf,
        theme: Appearance,
        mut prefs: Preferences,
        art: art::Artwork,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Appearance::Custom(colors) = theme {
            prefs.custom = colors;
        }
        let mut desktop = Self {
            consoles: Default::default(),
            repo,
            art,
            page: prefs.start,
            theme,
            prefs,
            library: Library::default(),
            client: Value::Null,
            service: None,
            services: vec![],
            service_refresh: None,
            backups: BackupView::Slots,
            logs: logs::Logs::new(window, cx),
            observation: Default::default(),
            official: false,
            history: false,
            dialog: None,
            busy: None,
            feedback: None,
            notice_seq: 0,
        };
        desktop.record("启动器", "启动器已就绪".into(), false);
        desktop.refresh(window, cx);
        if desktop.page == Page::OfficialObservation {
            desktop.observation_check(cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut ticks = 0;
            loop {
                Timer::after(Duration::from_secs(1)).await;
                if this
                    .update_in(cx, |app, window, cx| {
                        if app.page == Page::Logs {
                            app.refresh_logs(cx);
                        }
                        app.observation_tick(cx);
                        ticks += 1;
                        if ticks >= 8
                            && window.is_window_active()
                            && app.busy.is_none()
                            && matches!(app.page, Page::Home | Page::Server)
                        {
                            ticks = 0;
                            app.refresh_service(cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        desktop
    }

    fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.dialog = None;
        if page != Page::Saves {
            self.backups = BackupView::Slots;
        }
        self.page = page;
        if page == Page::Logs {
            self.refresh_logs(cx);
        }
        if page == Page::OfficialObservation {
            self.observation_check(cx);
        }
        cx.notify();
    }

    fn sidebar(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut bar = col()
            .w(px(if narrow { 62. } else { 192. }))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(p.border.opacity(0.23))
            .px(px(8.))
            .py(px(18.))
            .gap(px(3.));
        for &(page, key) in Page::MENU {
            let title = page.title();
            if page == Page::Logs {
                bar = bar.child(div().flex_1());
            }
            let active = self.page == page;
            let fg = if active { p.accent } else { p.text };
            let item = row()
                .h(px(44.))
                .w_full()
                .rounded(px(9.))
                .gap(px(15.))
                .when(active, |d| d.bg(p.selected))
                .when(narrow, |d| d.justify_center())
                .when(!narrow, |d| d.px(px(15.)))
                .child(icon(key, 23., fg))
                .when(!narrow, |d| {
                    d.child(bold(title, 16., if active { p.text } else { fg }))
                });
            let link = click(key, item, cx, move |app, _, cx| app.go(page, cx));
            bar = bar.child(link.when(narrow, |link| {
                link.tooltip(move |w, c| gpui_component::tooltip::Tooltip::new(title).build(w, c))
            }));
        }
        bar
    }
}

impl Render for Desktop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.theme.palette();
        let width = f32::from(window.viewport_size().width);
        let narrow = width < 900.;
        let compact = width < 740.;
        let page = match self.page {
            Page::Home => self.home(window, compact, cx),
            Page::Resources => self.resources(compact, cx),
            Page::Saves => self.saves(compact, cx),
            Page::Client => self.client_page(compact, cx),
            Page::Server => self.server_page(compact, cx),
            Page::Logs => self.logs_page(window, cx),
            Page::OfficialObservation => self.observation_page(compact, cx),
            Page::Settings => self.settings(compact, cx),
        };
        let gutter = if compact {
            10.
        } else if self.page == Page::Logs {
            16.
        } else {
            ((width - 192. - 1160.) / 2.).max(16.)
        };
        let main = col()
            .px(px(gutter))
            .pb(px(22.))
            .flex_1()
            .min_w_0()
            .h_full()
            .child(page)
            .id(("page", self.page as usize))
            .when(self.page != Page::Logs, |d| d.overflow_y_scroll());
        let mut root = col()
            .relative()
            .size_full()
            .bg(p.background)
            .text_color(p.text)
            .font_family("Microsoft YaHei UI")
            .text_size(px(15.))
            .line_height(relative(1.4))
            .on_key_down(cx.listener(|app, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && app.dialog.take().is_some() {
                    cx.notify();
                }
            }))
            .child(
                TitleBar::new()
                    .bg(p.background)
                    .border_color(p.border.opacity(0.25))
                    .child(
                        row()
                            .gap(px(13.))
                            .pl(px(6.))
                            .child(icon("brand", 23., p.primary))
                            .child(
                                bold("DoctorateNext", 17., p.text)
                                    .font_family("Segoe UI")
                                    .font_weight(FontWeight::BOLD),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .min_h_0()
                    .flex_1()
                    .child(self.sidebar(narrow, cx))
                    .child(main),
            );
        if let Some(dialog) = &self.dialog {
            root = root.child(self.modal(dialog, cx));
        }
        let status = self
            .busy
            .map(|s| (s.to_owned(), false))
            .or_else(|| self.feedback.clone());
        if let Some((msg, error)) = status {
            let fg = if error { p.danger } else { p.accent };
            root = root.child(
                row()
                    .absolute()
                    .bottom(px(18.))
                    .left(px(if narrow { 76. } else { 207. }))
                    .right(px(16.))
                    .justify_center()
                    .child(click(
                        "notice",
                        row()
                            .max_w_full()
                            .px(px(16.))
                            .py(px(10.))
                            .gap(px(12.))
                            .shadow_lg()
                            .rounded(px(12.))
                            .bg(p.panel)
                            .border_1()
                            .border_color(fg.opacity(0.55))
                            .child(div().min_w_0().text_color(fg).child(msg))
                            .when(self.busy.is_none(), |d| d.child(icon("x", 16., p.muted))),
                        cx,
                        |app, _, cx| {
                            app.feedback = None;
                            cx.notify();
                        },
                    )),
            );
        }
        root
    }
}

pub(crate) fn open(repo: PathBuf) -> Result<()> {
    let theme = appearance::load(&repo).context("请检查 run/native-gpui/appearance.json")?;
    let path = repo.join("run/native-gpui/desktop.json");
    let prefs = if path.try_exists()? {
        serde_json::from_value(backend::read_json(&path, 4096)?).context("桌面偏好设置无效")?
    } else {
        Preferences::default()
    };
    let art = art::Artwork::load()?;
    let failure = Arc::new(Mutex::new(None));
    let startup = Arc::clone(&failure);
    Application::new()
        .with_assets(art::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            theme.apply(cx);
            let preferred = size(px(1096.), px(736.));
            let initial = cx.primary_display().map_or(preferred, |display| {
                let screen = display.bounds().size;
                size(
                    preferred.width.min(screen.width * 0.88),
                    preferred.height.min(screen.height * 0.83),
                )
            });
            let bounds = Bounds::centered(None, initial, cx);
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let window = cx.open_window(
                WindowOptions {
                    window_min_size: Some(size(
                        px(560.).min(initial.width),
                        px(400.).min(initial.height),
                    )),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("DoctorateNext".into()),
                        ..TitleBar::title_bar_options()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    #[cfg(windows)]
                    crate::window_motion::install(window);
                    let desktop = cx.new(|cx| Desktop::new(repo, theme, prefs, art, window, cx));
                    cx.new(|cx| Root::new(desktop, window, cx))
                },
            );
            match window {
                Ok(_) => cx.activate(true),
                Err(error) => {
                    *startup.lock().unwrap() = Some(error);
                    cx.quit();
                }
            }
        });
    failure.lock().unwrap().take().map_or(Ok(()), Err)
}
