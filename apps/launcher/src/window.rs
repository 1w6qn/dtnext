mod appearance;
mod art;
mod checkin;
mod client;
mod console;
mod controls;
mod diagnostics;
mod dialogs;
mod i18n;
mod jobs;
mod logs;
#[cfg(windows)]
mod motion;
mod official;
mod pages;
mod tasks;

use anyhow::{Context as _, Result, ensure};
use dtnext_i18n::Locale;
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
    backend, job,
    library::{self, Library},
    native, path_text,
    service::{self, Backup, Service},
};
use appearance::{Appearance, CustomColors, Palette};
use client::{BridgeFiles, Client, Inspection, Plugins};
use controls::*;
use dialogs::{Dialog, DialogSlot};
pub(crate) use i18n::{apply as apply_locale, error_text, is_english, tr};
use i18n::diagnostic;
use jobs::{Jobs, TaskWindow};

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
    tr("资源时间未知").to_owned()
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
    Checkin,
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
        (Self::Checkin, "pulse"),
        (Self::Logs, "terminal"),
        (Self::Settings, "settings"),
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Home => tr("启动台"),
            Self::Resources => tr("资源版本"),
            Self::Saves => tr("存档管理"),
            Self::Client => tr("客户端"),
            Self::Server => tr("服务端"),
            Self::Logs => tr("运行日志"),
            Self::OfficialObservation => tr("官服抓包"),
            Self::Checkin => tr("账号自动化"),
            Self::Settings => tr("设置"),
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    locale: Locale,
    start: Page,
    minimize: bool,
    custom: CustomColors,
    checkin_dir: Option<String>,
}

struct LocaleChanged;

impl EventEmitter<LocaleChanged> for Desktop {}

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
    client: Client,
    service: Option<Service>,
    services: Vec<Service>,
    service_refresh: Option<Task<()>>,
    backups: BackupView,
    logs: logs::Logs,
    observation: official::observation::Observation,
    checkin: checkin::Automation,
    official: bool,
    history: bool,
    dialog: DialogSlot,
    jobs: Jobs,
}

impl Desktop {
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
            client: Client::default(),
            service: None,
            services: vec![],
            service_refresh: None,
            backups: BackupView::Slots,
            logs: logs::Logs::new(window, cx),
            observation: Default::default(),
            checkin: checkin::Automation::new(window, cx),
            official: false,
            history: false,
            dialog: DialogSlot::default(),
            jobs: Jobs::default(),
        };
        desktop.record("启动器", tr("启动器已就绪").into(), false);
        desktop.refresh(window, cx);
        if desktop.page == Page::OfficialObservation {
            desktop.observation_check(cx);
        }
        if desktop.page == Page::Checkin {
            desktop.checkin_refresh(cx);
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
                            && !app.jobs.busy()
                            && matches!(app.page, Page::Home | Page::Server | Page::Checkin)
                        {
                            ticks = 0;
                            if app.page == Page::Checkin {
                                app.checkin_tick(cx);
                            } else {
                                app.refresh_service(cx);
                            }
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
        self.dialog.close();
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
        if page == Page::Checkin {
            self.checkin_refresh(cx);
        }
        cx.notify();
    }

    fn sidebar(&self, narrow: bool, cx: &Context<Self>) -> Stateful<Div> {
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
        bar.id("sidebar").overflow_y_scroll()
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
            Page::Checkin => self.checkin_page(compact, cx),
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
                                bold("DoctorateNext · Dock", 17., p.text)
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
        if let Some(dialog) = &self.dialog.current {
            root = root.child(self.modal(dialog, cx));
        }
        if let Some((msg, error)) = self.jobs.status() {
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
                            .child(div().min_w_0().text_color(fg).child(msg.to_owned()))
                            .when(!self.jobs.busy(), |d| d.child(icon("x", 16., p.muted))),
                        cx,
                        |app, _, cx| {
                            app.jobs.dismiss();
                            cx.notify();
                        },
                    )),
            );
        }
        root
    }
}

fn preferences(repo: &Path) -> Result<Preferences> {
    let path = repo.join("run/native-gpui/desktop.json");
    if path.try_exists()? {
        serde_json::from_value(backend::read_json(&path, 4096)?).context("桌面偏好设置无效")
    } else {
        Ok(Preferences::default())
    }
}

pub(crate) fn load_locale(repo: &Path) {
    // 后台任务和独立更新器没有窗口，偏好文件损坏时仍须能执行修复。
    if let Ok(prefs) = preferences(repo) {
        i18n::apply(prefs.locale);
    }
}

pub(crate) fn open(repo: PathBuf) -> Result<()> {
    let prefs = preferences(&repo)?;
    i18n::apply(prefs.locale);
    let theme = appearance::load(&repo).context("请检查 run/native-gpui/appearance.json")?;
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
                        title: Some("DoctorateNext · Dock".into()),
                        ..TitleBar::title_bar_options()
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    #[cfg(windows)]
                    motion::install(window);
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
