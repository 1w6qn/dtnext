use super::*;
use native::checkin::{self as api, Dashboard, Host, Session};
use std::collections::HashSet;
use zeroize::Zeroizing;

mod view;

pub(super) struct Automation {
    host: Option<Host>,
    account: Entity<InputState>,
    password: Entity<InputState>,
    panel: Option<Panel>,
    loading: bool,
    error: Option<String>,
}

struct Panel {
    session: Session,
    dashboard: Dashboard,
    tasks: Vec<api::Task>,
    accounts: HashSet<String>,
    selected: HashSet<String>,
    last_run: Option<String>,
}

#[derive(Clone)]
pub(super) enum Action {
    Start(String),
    Stop(String),
    Run {
        dry: bool,
        accounts: Vec<(String, String)>,
        tasks: Vec<(String, String)>,
    },
}

impl Automation {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Desktop>) -> Self {
        Self {
            host: None,
            account: localized_input("checkin 用户名", w, cx, |s| s),
            password: password(w, cx),
            panel: None,
            loading: false,
            error: None,
        }
    }

    fn connected(&mut self, host: Host) {
        self.host = Some(host);
        self.panel = None;
        self.error = None;
    }
}

fn password(w: &mut Window, cx: &mut Context<Desktop>) -> Entity<InputState> {
    let input = localized_input("checkin 管理员或成员口令", w, cx, |s| s.masked(true));
    cx.subscribe_in(
        &input,
        w,
        |app, _, event: &gpui_component::input::InputEvent, w, cx| {
            if matches!(event, gpui_component::input::InputEvent::PressEnter { .. }) {
                app.checkin_login(w, cx);
            }
        },
    )
    .detach();
    input
}

impl Desktop {
    fn checkin_dir(&self) -> String {
        api::directory(&self.repo, self.prefs.checkin_dir.as_deref())
    }

    fn checkin_folder(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("选择 checkin 根目录").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = request.await else {
                return;
            };
            let Some(path) = paths.first() else { return };
            let _ = this.update(cx, |app, cx| {
                if app.jobs.busy()
                    || app.checkin.loading
                    || app.checkin.host.as_ref().is_some_and(Host::online)
                {
                    return;
                }
                app.preferences(
                    Preferences {
                        checkin_dir: Some(path_text(path)),
                        ..app.prefs.clone()
                    },
                    cx,
                );
                app.checkin.host = None;
                app.checkin_refresh(cx);
            });
        })
        .detach();
    }

    pub(super) fn checkin_tick(&mut self, cx: &mut Context<Self>) {
        if self.dialog.current.is_some() {
            return;
        }
        if let Some(host) = &self.checkin.host
            && (self.checkin.panel.is_some() || host.setup_required || (host.pid != 0 && !host.online()))
        {
            self.checkin_refresh(cx);
        }
    }

    pub(super) fn checkin_refresh(&mut self, cx: &mut Context<Self>) {
        if self.checkin.loading {
            return;
        }
        self.checkin.loading = true;
        let session = self.checkin.panel.as_ref().map(|p| p.session.clone());
        let dir = self.checkin_dir();
        let repo = self.repo.clone();
        enum Update {
            Service(Host),
            Summary(Dashboard),
        }
        let task = cx.background_executor().spawn(async move {
            if let Some(session) = session {
                session.dashboard().map(Update::Summary)
            } else {
                api::control(&repo, &dir, "status", None).map(Update::Service)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                let state = &mut app.checkin;
                state.loading = false;
                state.error = None;
                match result {
                    Ok(Update::Service(host)) => state.connected(host),
                    Ok(Update::Summary(data)) => {
                        if let Some(panel) = &mut state.panel {
                            panel
                                .accounts
                                .retain(|id| data.accounts.iter().any(|a| a.enabled && &a.id == id));
                            panel.dashboard = data;
                        }
                    }
                    Err(error) => {
                        if state.panel.take().is_none() || !state.host.as_ref().is_some_and(Host::online) {
                            state.host = None;
                        }
                        state.error = Some(error_text(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn checkin_open(&mut self, page: &str, cx: &mut Context<Self>) {
        if let Some(host) = &self.checkin.host
            && host.online()
        {
            cx.open_url(&host.url(page));
        } else {
            self.checkin_refresh(cx);
        }
    }

    fn checkin_login(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.checkin.host.clone() else {
            return;
        };
        if self.jobs.busy() || self.checkin.loading || self.checkin.panel.is_some() {
            return;
        }
        let user = self.checkin.account.read(cx).value().trim().to_owned();
        let secret = Zeroizing::new(self.checkin.password.read(cx).value().to_string());
        if secret.is_empty() {
            return self.notice(tr("请输入 checkin 口令"), true, cx);
        }
        self.checkin.password = password(w, cx);
        self.run(
            tr("正在登录 checkin…"),
            move |_| {
                let session = Session::login(host.port, host.pid, user, secret)?;
                let dashboard = session.dashboard()?;
                let tasks = session.tasks()?;
                Ok(Panel {
                    session,
                    dashboard,
                    accounts: HashSet::new(),
                    selected: tasks.iter().map(|t| t.id.clone()).collect(),
                    tasks,
                    last_run: None,
                })
            },
            |app, panel, _, _| {
                app.checkin.error = None;
                app.checkin.panel = Some(panel);
            },
            w,
            cx,
        );
    }

    fn checkin_logout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() {
            return;
        }
        let Some(panel) = self.checkin.panel.take() else {
            return;
        };
        self.run(
            tr("正在退出 checkin…"),
            move |_| panel.session.logout(),
            |_, _, _, _| {},
            w,
            cx,
        );
    }

    fn checkin_review(&mut self, dry: bool, cx: &mut Context<Self>) {
        let Some(panel) = &self.checkin.panel else { return };
        let accounts: Vec<_> = panel
            .dashboard
            .accounts
            .iter()
            .filter(|a| a.enabled && panel.accounts.contains(&a.id))
            .map(|a| (a.id.clone(), a.label.clone()))
            .collect();
        let tasks: Vec<_> = panel
            .tasks
            .iter()
            .filter(|t| panel.selected.contains(&t.id))
            .map(|t| (t.id.clone(), t.label.clone()))
            .collect();
        if accounts.is_empty() || tasks.is_empty() {
            return self.notice(tr("请至少选择一个账号和一项任务。"), true, cx);
        }
        self.dialog
            .show(Dialog::Checkin(Action::Run { dry, accounts, tasks }));
    }

    pub(super) fn checkin_confirm(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() || self.checkin.loading {
            return;
        }
        self.dialog.close();
        match action {
            Action::Run { accounts, tasks, dry } => {
                let Some(panel) = &self.checkin.panel else { return };
                let session = panel.session.clone();
                let ids = |pairs: Vec<(String, String)>| pairs.into_iter().map(|v| v.0).collect::<Vec<_>>();
                self.run(
                    tr("正在提交运行请求…"),
                    move |_| session.run(&ids(accounts), &ids(tasks), dry),
                    |app, id, _, cx| {
                        if let Some(panel) = &mut app.checkin.panel {
                            panel.last_run = Some(id);
                        }
                        app.notice(tr("已开始运行，可在运行记录中查看进度。"), false, cx);
                        app.checkin_refresh(cx);
                    },
                    w,
                    cx,
                );
            }
            Action::Start(dir) => self.checkin_control(dir, None, w, cx),
            Action::Stop(id) => {
                if let Some(host) = &self.checkin.host {
                    self.checkin_control(host.root.clone(), Some(id), w, cx);
                }
            }
        }
    }

    fn checkin_control(&mut self, dir: String, stop: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let (cmd, title) = if stop.is_some() {
            ("stop", tr("正在停止 checkin…"))
        } else {
            ("start", tr("正在启动 checkin…"))
        };
        self.run(
            title,
            move |repo| api::control(repo, &dir, cmd, stop.as_deref()),
            |app, host, w, cx| {
                app.checkin.connected(host);
                app.checkin.password = password(w, cx);
            },
            w,
            cx,
        );
    }
}
