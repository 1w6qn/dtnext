use super::*;

#[derive(Clone, Copy)]
pub(super) enum Pick {
    Client,
    Resources,
    Schemas,
    Update,
}

pub(super) fn save(repo: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let dir = backend::subdirs(repo, &["run", "native-gpui"])?;
    ensure!(dir == repo.join("run/native-gpui"), tr("桌面配置目录被重定向"));
    native::atomic(&dir.join(name), &serde_json::to_vec_pretty(value)?)
}

impl TaskWindow for Desktop {
    fn jobs(&mut self) -> &mut Jobs {
        &mut self.jobs
    }

    fn task_error(&mut self, error: anyhow::Error, _: &mut Window, cx: &mut Context<Self>) {
        self.notice(error_text(&error), true, cx);
    }
}

struct Environment {
    library: Result<Library>,
    services: Result<Vec<Service>>,
    client: Result<Client>,
}

impl Environment {
    fn read(repo: &Path) -> Self {
        Self {
            library: library::load(repo),
            services: service::discover(repo),
            client: Client::inspect(repo),
        }
    }
}

impl Desktop {
    pub(super) fn notice(
        &mut self,
        message: impl Into<String>,
        error: bool,
        cx: &mut Context<Self>,
    ) {
        let message = message.into();
        self.record("启动器", message.clone(), error);
        self.show_notice(message, error, cx);
    }

    pub(super) fn run<T: Send + 'static>(
        &mut self,
        title: &'static str,
        work: impl FnOnce(&Path) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.service_refresh = None;
        let repo = self.repo.clone();
        self.submit(title, move || work(&repo), done, window, cx);
    }

    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run(
            tr("正在检测本地环境…"),
            |repo| Ok(Environment::read(repo)),
            |app, state, _, cx| app.apply_environment(state, cx),
            window,
            cx,
        );
    }

    fn apply_environment(&mut self, state: Environment, cx: &mut Context<Self>) {
        self.backups = BackupView::Slots;
        match state.library {
            Ok(library) => self.library = library,
            Err(e) => self.notice(tr_format!("读取资源和存档失败 · {}", "Could not load resources and saves · {}", error_text(&e)), true, cx),
        }
        match state.services {
            Ok(list) => self.set_services(list),
            Err(e) => self.notice(tr_format!("发现服务失败 · {}", "Server discovery failed · {}", error_text(&e)), true, cx),
        }
        match state.client {
            Ok(client) => {
                let message = client.message.as_deref().unwrap_or(tr("已检测到客户端"));
                self.record("客户端", tr(message).to_owned(), false);
                self.client = client;
            }
            Err(e) => {
                let message = tr_format!("客户端检测失败 · {}", "Client check failed · {}", error_text(&e));
                if !self.client.found {
                    self.client.message = Some(message.clone());
                }
                self.notice(message, true, cx);
            }
        }
    }

    fn set_services(&mut self, list: Vec<Service>) {
        let pid = self.service.as_ref().map(|s| s.pid);
        self.service = list
            .iter()
            .find(|s| Some(s.pid) == pid)
            .or_else(|| {
                list.iter()
                    .find(|s| Some(&s.slot) == self.library.selected_slot.as_ref())
            })
            .or_else(|| list.first())
            .cloned();
        self.services = list;
        self.backups = BackupView::Slots;
    }

    pub(super) fn refresh_service(&mut self, cx: &mut Context<Self>) {
        if self.service_refresh.is_some() {
            return;
        }
        let repo = self.repo.clone();
        let task = cx
            .background_executor()
            .spawn(async move { service::discover(&repo) });
        self.service_refresh = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                app.service_refresh = None;
                match result {
                    Ok(v) => app.set_services(v),
                    Err(e) => app.notice(tr_format!("服务检测失败 · {}", "Server check failed · {}", error_text(&e)), true, cx),
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn finish_library_write(
        &mut self,
        library: Result<Library>,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        self.backups = BackupView::Slots;
        match library {
            Ok(library) => {
                self.library = library;
                self.notice(message, false, cx);
            }
            Err(e) => self.notice(
                tr_format!("{message} · 本地库刷新失败，请在启动台刷新，无需重复提交 · {}", "{message} · Library refresh failed. Refresh on Home without resubmitting · {}", error_text(&e)),
                true,
                cx,
            ),
        }
    }

    pub(super) fn edit_library(
        &mut self,
        update: impl FnOnce(&Path) -> Result<()> + Send + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.write_library(tr("正在更新本地库…"), tr("已更新本地库"), update, w, cx);
    }

    fn write_library(
        &mut self,
        title: &'static str,
        message: &'static str,
        update: impl FnOnce(&Path) -> Result<()> + Send + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = self.dialog.revision;
        self.run(
            title,
            move |repo| {
                update(repo)?;
                Ok(library::load(repo))
            },
            move |app, library, _, cx| {
                app.history = false;
                if app.dialog.revision == dialog {
                    app.dialog.close();
                }
                app.finish_library_write(library, message, cx);
            },
            w,
            cx,
        );
    }

    pub(super) fn acquire(&mut self, schemas: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(client), Some(version)) = (
            self.client.version.clone(),
            self.client.resource_version.clone(),
        ) else {
            return self.notice(tr("请先检测客户端和资源版本"), true, cx);
        };
        let game = self.client.path.clone();
        self.write_library(
            tr("正在从本机客户端生成并校验资源包…"),
            tr("已获取并选用本机资源包"),
            move |repo| library::acquire(repo, &game, &client, &version, &schemas),
            w,
            cx,
        );
    }

    pub(super) fn pick(&mut self, kind: Pick, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() {
            return;
        }
        let dialog = self.dialog.revision;
        let files = matches!(kind, Pick::Update);
        let prompt = match kind {
            Pick::Resources => tr("选择包含 release.json 的发布目录"),
            Pick::Schemas => tr("选择包含 gacha_table.json 的表结构目录"),
            Pick::Client => tr("选择游戏安装目录"),
            Pick::Update => tr("选择桌面更新包 ZIP"),
        };
        let request = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories: !files,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let Ok(result) = request.await else {
                return;
            };
            let _ = this.update_in(cx, |app, w, cx| {
                if app.dialog.revision != dialog || app.jobs.busy() {
                    return;
                }
                let path = match result {
                    Ok(Some(mut paths)) if !paths.is_empty() => paths.remove(0),
                    Err(e) => return app.notice(error_text(&e), true, cx),
                    _ => return,
                };
                let text = path_text(&path);
                match kind {
                    Pick::Schemas => {
                        if !backend::safe_path(&path) || !path.join("gacha_table.json").is_file() {
                            return app.notice(
                                tr("请选择包含 gacha_table.json 的本机表结构目录"),
                                true,
                                cx,
                            );
                        }
                        app.dialog.show(Dialog::Acquire(Some(path)));
                    }
                    Pick::Resources => {
                        app.edit_library(move |repo| library::import(repo, &path), w, cx)
                    }
                    Pick::Client => app.run(
                        tr("正在核对客户端…"),
                        move |repo| Client::select(repo, &text),
                        |app, info, _, cx| {
                            app.client = info;
                            app.notice(tr("已保存安装目录"), false, cx);
                        },
                        w,
                        cx,
                    ),
                    Pick::Update => app.run(
                        tr("正在校验更新包…"),
                        move |repo| {
                            let info = job(
                                repo,
                                "desktop-update",
                                &["-Action", "preview", "-Archive", &text],
                            )?;
                            Ok((text, info))
                        },
                        move |app, (path, info), _, _| {
                            if app.dialog.revision == dialog {
                                app.dialog.show(Dialog::Update(path, info));
                            }
                        },
                        w,
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    pub(super) fn switch_service(&mut self, service: Option<Service>) {
        self.service_refresh = None;
        self.service = service;
        self.backups = BackupView::Slots;
    }

    pub(super) fn service_changed(
        &mut self,
        running: Option<service::Running>,
        cx: &mut Context<Self>,
    ) {
        let service = running.map(|running| {
            self.library = running.library;
            running.service
        });
        self.switch_service(service);
        self.refresh_service(cx);
    }

    pub(super) fn start(&mut self, launch: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() {
            return;
        }
        let official = launch && self.official;
        if launch && !self.client.found {
            self.go(Page::Client, cx);
            return self.notice(tr("请先选择游戏安装目录"), true, cx);
        }
        if !official
            && launch
            && (!self.client.installed() || self.client.bridge_version_mismatch)
        {
            self.go(Page::Client, cx);
            return self.notice(tr("请先安装或更新匹配的客户端桥"), true, cx);
        }
        let request = service::StartRequest {
            slot: self.library.selected_slot.clone(),
            release: self.library.selected_release.clone(),
            previous_pid: self.service.as_ref().map(|s| s.pid),
            client: launch.then(|| service::GameClient {
                dir: self.client.path.clone(),
                version: self.client.version.clone(),
            }),
        };
        self.run(
            if launch {
                tr("正在启动游戏…")
            } else {
                tr("正在启动服务…")
            },
            move |repo| {
                if let Some(client) = request.client.as_ref().filter(|_| official) {
                    job(
                        repo,
                        "client-action",
                        &["-Action", "official", "-GameDir", &client.dir],
                    )?;
                    return Ok(None);
                }
                request.start(repo).map(Some)
            },
            move |app, instance, w, cx| {
                if let Some((running, result)) = instance {
                    app.service_changed(Some(running), cx);
                    if let Err(e) = result {
                        return app.notice(tr_format!("服务已启动，游戏未启动 · {}", "Server started but the game failed to launch · {}", error_text(&e)), true, cx);
                    }
                }
                app.notice(
                    if launch {
                        tr("已启动游戏")
                    } else {
                        tr("本地服务已启动")
                    },
                    false,
                    cx,
                );
                if launch && app.prefs.minimize {
                    w.minimize_window();
                }
            },
            w,
            cx,
        );
    }

    pub(super) fn backups(&mut self, create: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() {
            return;
        }
        let Some(s) = self.service.as_ref().filter(|s| {
            s.managed() && Some(&s.slot) == self.library.selected_slot.as_ref()
        }) else {
            self.backups = BackupView::Slots;
            return self.notice(tr("请先启动当前存档的本地服务"), true, cx);
        };
        let s = s.clone();
        self.backups = BackupView::Loading;
        self.run(
            if create {
                tr("正在创建备份…")
            } else {
                tr("正在读取备份…")
            },
            move |repo| {
                let result = if create {
                    s.backup(repo).and_then(|()| {
                        s.backups(repo).context(tr("备份已创建，列表刷新失败，请重新打开备份记录"))
                    })
                } else {
                    s.backups(repo)
                };
                Ok(result)
            },
            move |app, result, _, cx| {
                let loading = matches!(app.backups, BackupView::Loading);
                match result {
                    Ok(items) => {
                        if loading {
                            app.backups = BackupView::Records(items);
                        }
                        if create {
                            app.notice(tr("已创建备份"), false, cx);
                        }
                    }
                    Err(e) => {
                        if loading {
                            app.backups = BackupView::Slots;
                        }
                        if loading || create {
                            app.notice(error_text(&e), true, cx);
                        }
                    }
                }
            },
            w,
            cx,
        );
    }
}
