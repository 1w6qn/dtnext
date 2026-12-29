mod capture;
mod catalog;
pub(super) mod i18n;
mod layout;
mod overview;
mod players;

use super::*;
use crate::native::Session;
use layout::*;
use overview::{shard_table, uptime};
use serde_json::json;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Overview,
    Players,
    Catalog,
    System,
    Capture,
}

const SECTIONS: [(Section, &str, &str); 5] = [
    (Section::Overview, "grid", "运行概览"),
    (Section::Players, "users", "玩家管理"),
    (Section::Catalog, "box", "游戏内容"),
    (Section::System, "pulse", "服务诊断"),
    (Section::Capture, "requests", "请求抓包"),
];

type Submit = Box<dyn FnOnce(&mut Console, &mut Window, &mut Context<Console>)>;
struct Confirmation {
    title: String,
    detail: String,
    submit: &'static str,
    action: Submit,
}

impl EventEmitter<LocaleChanged> for Console {}

struct Console {
    repo: PathBuf,
    service: Service,
    launcher: WeakEntity<Desktop>,
    launcher_window: AnyWindowHandle,
    theme: Appearance,
    art: Arc<RenderImage>,
    token: Entity<InputState>,
    session: Option<Arc<Session>>,
    section: Section,
    overview: Value,
    updated: String,
    players: players::Players,
    catalog: catalog::Catalog,
    capture: capture::Capture,
    confirmation: Option<Confirmation>,
    jobs: Jobs,
}

impl Desktop {
    pub(super) fn open_console(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let pid = service.pid;
        if let Some(handle) = self.consoles.get(&pid)
            && handle.update(cx, |_, w, _| w.activate_window()).is_ok()
        {
            return;
        }
        let launcher = cx.entity();
        let launcher_window = window.window_handle();
        let art = match art::console(cx) {
            Ok(art) => art,
            Err(e) => return self.notice(tr_format!("无法加载控制台插画 · {}", "Could not load console artwork · {}", error_text(&e)), true, cx),
        };
        let preferred = size(px(1050.), px(728.));
        let initial = cx.primary_display().map_or(preferred, |display| {
            let screen = display.bounds().size;
            size(
                preferred.width.min(screen.width * 0.94),
                preferred.height.min(screen.height * 0.9),
            )
        });
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, initial, cx))),
            window_min_size: Some(size(
                initial.width.min(px(620.)),
                initial.height.min(px(460.)),
            )),
            titlebar: Some(TitlebarOptions {
                title: Some(console_title(service.manage).into()),
                ..TitleBar::title_bar_options()
            }),
            ..Default::default()
        };
        let repo = self.repo.clone();
        let theme = self.theme;
        match cx.open_window(options, move |w, cx| {
            #[cfg(windows)]
            super::motion::install(w);
            let view = cx.new(|cx| {
                Console::new(repo, service, launcher, launcher_window, theme, art, w, cx)
            });
            cx.new(|cx| Root::new(view, w, cx))
        }) {
            Ok(handle) => {
                self.consoles.insert(pid, handle);
            }
            Err(e) => self.notice(tr_format!("无法打开管理控制台 · {}", "Could not open the admin console · {}", error_text(&e)), true, cx),
        }
    }
}

fn console_title(port: u16) -> String {
    tr_format!("DoctorateNext · Terminal 管理控制台 · {}", "DoctorateNext · Admin Terminal · {}", port)
}

fn encode(value: &str) -> String {
    percent_encoding::utf8_percent_encode(value, percent_encoding::NON_ALPHANUMERIC).to_string()
}

impl TaskWindow for Console {
    fn jobs(&mut self) -> &mut Jobs {
        &mut self.jobs
    }

    fn task_error(&mut self, error: anyhow::Error, w: &mut Window, cx: &mut Context<Self>) {
        if Session::unauthorized(&error) {
            self.logout(w, cx);
            self.notice(tr("管理令牌无效，请重新登录。"), true, cx);
        } else {
            if self
                .session
                .as_ref()
                .is_some_and(|session| !session.ready())
            {
                self.logout(w, cx);
            }
            self.notice(error_text(&error), true, cx);
        }
    }
}

impl Console {
    fn new(
        repo: PathBuf,
        service: Service,
        launcher: Entity<Desktop>,
        launcher_window: AnyWindowHandle,
        theme: Appearance,
        art: Arc<RenderImage>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.subscribe_in(&launcher, w, |app, _, _: &LocaleChanged, w, cx| {
            w.set_window_title(&console_title(app.service.manage));
            cx.emit(LocaleChanged);
            cx.notify();
        })
        .detach();
        cx.observe(&launcher, |app, desktop, cx| {
            let theme = desktop.read(cx).theme;
            if theme != app.theme {
                app.theme = theme;
                cx.notify();
            }
        })
        .detach();
        let mut app = Self {
            repo,
            service,
            launcher: launcher.downgrade(),
            launcher_window,
            theme,
            art,
            token: Self::token_input(w, cx),
            session: None,
            section: Section::Overview,
            overview: Value::Null,
            updated: String::new(),
            players: players::Players::new(w, cx),
            catalog: catalog::Catalog::new(w, cx),
            capture: capture::Capture::new(w, cx),
            confirmation: None,
            jobs: Jobs::default(),
        };
        if app.service.managed() {
            app.login(None, w, cx);
        }
        cx.spawn_in(w, async move |this, cx| {
            let mut tick = 0;
            loop {
                Timer::after(Duration::from_secs(2)).await;
                tick = (tick + 1) % 5;
                if this
                    .update_in(cx, |app, w, cx| {
                        if app.session.is_none()
                            || app.jobs.busy()
                            || app.confirmation.is_some()
                            || !w.is_window_active()
                        {
                            return;
                        }
                        match app.section {
                            Section::Capture => app.tick_capture(w, cx),
                            Section::Overview if tick == 0 => app.refresh_overview("", w, cx),
                            _ => {}
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        app
    }

    fn token_input(w: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let input = localized_input("输入或粘贴管理令牌", w, cx, |input| input.masked(true));
        cx.subscribe_in(
            &input,
            w,
            |app, _, event: &gpui_component::input::InputEvent, w, cx| {
                if matches!(event, gpui_component::input::InputEvent::PressEnter { .. })
                    && app.session.is_none()
                {
                    app.login_with_token(w, cx);
                }
            },
        )
        .detach();
        input
    }

    fn login_with_token(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let token = self.token.read(cx).value().trim().to_owned();
        if token.is_empty() {
            return self.notice(tr("请输入管理令牌"), true, cx);
        }
        self.login(Some(token), w, cx);
    }

    fn login(&mut self, token: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() {
            return;
        }
        self.token = Self::token_input(w, cx);
        let service = self.service.clone();
        let repo = self.repo.clone();
        self.task(
            tr("正在连接本机管理端口…"),
            move || {
                let session = Session::console(&repo, &service, token)?;
                let overview = session.get("overview")?;
                Ok((session, overview))
            },
            |app, (session, data), _, _| {
                app.session = Some(Arc::new(session));
                app.show_overview(data);
            },
            w,
            cx,
        )
    }

    fn logout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() {
            return;
        }
        self.session = None;
        self.token = Self::token_input(w, cx);
        self.section = Section::Overview;
        self.overview = Value::Null;
        self.players = players::Players::new(w, cx);
        self.catalog = catalog::Catalog::new(w, cx);
        self.capture = capture::Capture::new(w, cx);
        self.confirmation = None;
        self.jobs.dismiss();
        cx.notify();
    }

    fn task<T: Send + 'static>(
        &mut self,
        title: &'static str,
        work: impl FnOnce() -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirmation.is_none() {
            self.submit(title, work, done, w, cx);
        }
    }

    fn run<T: Send + 'static>(
        &mut self,
        title: &'static str,
        work: impl FnOnce(&Session) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.clone() else {
            return;
        };
        self.task(title, move || work(&session), done, w, cx)
    }

    fn open_official_import(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(launcher) = self.launcher.upgrade() else {
            return self.notice(tr("请回到本机启动台"), true, cx);
        };
        if self
            .launcher_window
            .update(cx, |_, window, app| {
                window.activate_window();
                launcher.update(app, |desktop, ctx| {
                    if desktop.jobs.busy() {
                        desktop.notice(tr("启动台正在执行其他操作，请稍后再导入"), true, ctx);
                        return;
                    }
                    desktop.go(Page::Saves, ctx);
                    desktop.official_import(window, ctx);
                });
            })
            .is_err()
        {
            self.notice(tr("请从本机启动台的存档管理打开官服导入"), true, cx);
        }
    }

    fn readonly(&self) -> bool {
        self.overview["readonly"] != false
    }

    fn notice(&mut self, msg: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.show_notice(msg.into(), error, cx);
    }

    fn confirm(
        &mut self,
        title: impl Into<String>,
        detail: impl Into<String>,
        submit: &'static str,
        action: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.confirmation = Some(Confirmation {
            title: title.into(),
            detail: detail.into(),
            submit,
            action: Box::new(action),
        })
    }

    fn show_overview(&mut self, data: Value) {
        self.overview = data;
        self.updated = chrono::Local::now().format("%H:%M:%S").to_string();
    }

    fn refresh_overview(&mut self, title: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        self.run(
            title,
            |session| session.get("overview"),
            |app, data, _, _| app.show_overview(data),
            w,
            cx,
        );
    }

    fn navigate(&mut self, page: Section, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() {
            return;
        }
        self.section = page;
        if page == Section::Players && self.players.editing() {
            return;
        }
        self.refresh(w, cx)
    }

    fn refresh(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self.section {
            Section::Overview => self.refresh_overview(tr("正在刷新服务状态…"), w, cx),
            Section::Players => self.refresh_players(w, cx),
            Section::Catalog => self.refresh_catalog(w, cx),
            Section::System => self.refresh_system(w, cx),
            Section::Capture => self.refresh_capture(w, cx),
        }
    }
}
