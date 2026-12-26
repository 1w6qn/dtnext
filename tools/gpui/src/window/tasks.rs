use super::*;

#[derive(Clone, Copy)]
pub(super) enum Pick {
    Client,
    Resources,
    Schemas,
    Update,
}

pub(super) fn inspect(repo: &Path) -> Result<Value> {
    let path = repo.join("run/native-gpui/game-directory.json");
    let dir = if path.try_exists()? {
        backend::read_json(&path, 16384)?["path"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    } else {
        String::new()
    };
    job(repo, "client-inspect", &["-GameDir", &dir])
}

pub(super) fn save(repo: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let dir = backend::subdirs(repo, &["run", "native-gpui"])?;
    ensure!(dir == repo.join("run/native-gpui"), "桌面配置目录被重定向");
    native::atomic(&dir.join(name), &serde_json::to_vec_pretty(value)?)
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
        self.feedback = Some((message, error));
        self.notice_seq += 1;
        let seq = self.notice_seq;
        cx.spawn(async move |this, cx| {
            Timer::after(Duration::from_secs(if error { 8 } else { 3 })).await;
            let _ = this.update(cx, |app, cx| {
                if app.notice_seq == seq {
                    app.feedback = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn run<T: Send + 'static>(
        &mut self,
        title: &'static str,
        work: impl FnOnce(&Path) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.service_refresh = None;
        self.busy = Some(title);
        self.feedback = None;
        cx.notify();
        let repo = self.repo.clone();
        let task = cx.background_executor().spawn(async move { work(&repo) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.busy = None;
                match result {
                    Ok(value) => done(app, value, window, cx),
                    Err(err) => app.notice(format!("{err:#}"), true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run(
            "正在检测本地环境…",
            |repo| Ok((library::load(repo), service::discover(repo), inspect(repo))),
            |app, (lib, services, client), _, cx| {
                app.backups = BackupView::Slots;
                match lib {
                    Ok(lib) => app.library = lib,
                    Err(e) => app.notice(format!("读取资源和存档失败 · {e:#}"), true, cx),
                }
                match services {
                    Ok(v) => {
                        app.set_services(v);
                    }
                    Err(e) => app.notice(format!("发现服务失败 · {e:#}"), true, cx),
                }
                match client {
                    Ok(v) => {
                        app.record(
                            "客户端",
                            v["message"].as_str().unwrap_or("已检测到客户端").into(),
                            false,
                        );
                        app.client = v;
                    }
                    Err(e) => app.notice(format!("客户端检测失败 · {e:#}"), true, cx),
                }
            },
            window,
            cx,
        );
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
                    Err(e) => app.notice(format!("服务检测失败 · {e:#}"), true, cx),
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
                format!("{message} · 本地库刷新失败，请在启动台刷新，无需重复提交 · {e:#}"),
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
        self.run(
            "正在更新本地库…",
            move |repo| {
                update(repo)?;
                Ok(library::load(repo))
            },
            |app, lib, _, cx| {
                app.history = false;
                app.dialog = None;
                app.finish_library_write(lib, "已更新本地库", cx);
            },
            w,
            cx,
        );
    }

    pub(super) fn open_acquire(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.run(
            "正在检测本机资源版本…",
            inspect,
            |app, info, _, _| {
                app.client = info;
                app.dialog = Some(Dialog::Acquire(app.library.schemas.clone()));
            },
            w,
            cx,
        );
    }

    pub(super) fn acquire(&mut self, schemas: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(client), Some(version)) = (
            self.client["version"].as_str(),
            self.client["resourceVersion"].as_str(),
        ) else {
            return self.notice("请先检测客户端和资源版本", true, cx);
        };
        let game = self.game_path().to_owned();
        let client = client.to_owned();
        let version = version.to_owned();
        self.run(
            "正在从本机客户端生成并校验资源包…",
            move |repo| {
                library::acquire(repo, &game, &client, &version, &schemas)?;
                Ok(library::load(repo))
            },
            |app, library, _, cx| {
                app.history = false;
                if matches!(app.dialog, Some(Dialog::Acquire(_))) {
                    app.dialog = None;
                }
                app.finish_library_write(library, "已获取并选用本机资源包", cx);
            },
            w,
            cx,
        );
    }

    pub(super) fn pick(&mut self, kind: Pick, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let files = matches!(kind, Pick::Update);
        let prompt = match kind {
            Pick::Resources => "选择包含 release.json 的发布目录",
            Pick::Schemas => "选择包含 gacha_table.json 的表结构目录",
            Pick::Client => "选择游戏安装目录",
            Pick::Update => "选择桌面更新包 ZIP",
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
                let path = match result {
                    Ok(Some(mut paths)) if !paths.is_empty() => paths.remove(0),
                    Err(e) => return app.notice(e.to_string(), true, cx),
                    _ => return,
                };
                let text = path_text(&path);
                match kind {
                    Pick::Schemas => {
                        if !backend::safe_path(&path) || !path.join("gacha_table.json").is_file() {
                            return app.notice(
                                "请选择包含 gacha_table.json 的本机表结构目录",
                                true,
                                cx,
                            );
                        }
                        app.dialog = Some(Dialog::Acquire(Some(path)));
                    }
                    Pick::Resources => {
                        app.edit_library(move |repo| library::import(repo, &path), w, cx)
                    }
                    Pick::Client => app.run(
                        "正在核对客户端…",
                        move |repo| {
                            let info = job(repo, "client-inspect", &["-GameDir", &text])?;
                            ensure!(info["found"] == true, "{}", info["message"]);
                            save(
                                repo,
                                "game-directory.json",
                                &serde_json::json!({"path":info["path"]}),
                            )?;
                            Ok(info)
                        },
                        |app, info, _, cx| {
                            app.client = info;
                            app.notice("已保存安装目录", false, cx);
                        },
                        w,
                        cx,
                    ),
                    Pick::Update => app.run(
                        "正在校验更新包…",
                        move |repo| {
                            let info = job(
                                repo,
                                "desktop-update",
                                &["-Action", "preview", "-Archive", &text],
                            )?;
                            Ok((text, info))
                        },
                        |app, (path, info), _, _| app.dialog = Some(Dialog::Update(path, info)),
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
        self.dialog = None;
    }

    pub(super) fn start(&mut self, launch: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let official = launch && self.official;
        if launch && self.client["found"] != true {
            self.go(Page::Client, cx);
            return self.notice("请先选择游戏安装目录", true, cx);
        }
        if !official
            && launch
            && (self.client["bridgeStatus"] != "registered"
                || self.client["bridgeVersionMismatch"] == true)
        {
            self.go(Page::Client, cx);
            return self.notice("请先安装或更新匹配的客户端桥", true, cx);
        }
        let dir = self.game_path().to_owned();
        let visible_release = self.library.selected_release.clone();
        let visible_slot = self.library.selected_slot.clone();
        let client_version = self.client["version"].as_str().map(str::to_owned);
        let previous_service = self.service.as_ref().map(|service| service.pid);
        self.run(
            if launch {
                "正在启动游戏…"
            } else {
                "正在启动服务…"
            },
            move |repo| {
                if official {
                    job(
                        repo,
                        "client-action",
                        &["-Action", "official", "-GameDir", &dir],
                    )?;
                    return Ok(None);
                }
                // The root registry is authoritative even if another tool changed
                // its selection while this desktop window remained open.
                let lib=library::load(repo)?;
                let slot=lib.selected_slot.as_ref().context("请先选择存档")?;
                let selected=lib.selected_release.as_deref().context("请选择可用资源（同版本多份未确认时不会任意选取）")?;
                ensure!(visible_slot.as_ref().is_none_or(|old|old==slot),"存档选择已变化，请刷新后再启动");
                ensure!(visible_release.as_deref().is_none_or(|old|lib.effective_release(old).is_some_and(|release|release.id==selected)),
                    "资源选择已变化，请刷新后再启动");
                let release=lib.effective_release(selected).context("已选资源已失效")?;
                if launch {
                    ensure!(client_version.as_deref()==Some(release.client.as_str()),"请选择与当前客户端版本匹配的资源");
                }
                let instances=service::discover(repo)?;
                let service=instances.iter().find(|s|Some(s.pid)==previous_service)
                    .or_else(||instances.iter().find(|s|s.slot==*slot || s.game==8080 || s.manage==8081))
                    .cloned();
                let instance = if let Some(s) = service {
                    ensure!(
                        s.slot == *slot && s.release == selected,
                        "运行中的服务使用其他存档或资源，请使用服务页「应用所选资源并重启」或停止原实例"
                    );
                    s
                } else {
                    service::start(repo, &lib, 8080, 8081)?
                };                let result = if launch {
                    instance.launch(repo, &lib, &dir)
                } else {
                    Ok(())
                };
                Ok(Some((instance, result, lib)))
            },
            move |app, instance, w, cx| {
                if let Some((instance, result, lib)) = instance {
                    app.library=lib;
                    app.switch_service(Some(instance));
                    app.refresh_service(cx);
                    if let Err(e) = result {
                        return app.notice(format!("服务已启动，游戏未启动 · {e:#}"), true, cx);
                    }
                }
                app.notice(
                    if launch {
                        "已启动游戏"
                    } else {
                        "本地服务已启动"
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
        if self.busy.is_some() {
            return;
        }
        let Some(s) = self.service.as_ref().filter(|s| {
            s.managed() && Some(&s.slot) == self.library.selected_slot.as_ref()
        }) else {
            self.backups = BackupView::Slots;
            return self.notice("请先启动当前存档的本地服务", true, cx);
        };
        let s = s.clone();
        self.backups = BackupView::Loading;
        self.run(
            if create {
                "正在创建备份…"
            } else {
                "正在读取备份…"
            },
            move |repo| {
                let result = if create {
                    s.backup(repo).and_then(|()| {
                        s.backups(repo).context("备份已创建，列表刷新失败，请重新打开备份记录")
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
                            app.notice("已创建备份", false, cx);
                        }
                    }
                    Err(e) => {
                        if loading {
                            app.backups = BackupView::Slots;
                        }
                        if loading || create {
                            app.notice(format!("{e:#}"), true, cx);
                        }
                    }
                }
            },
            w,
            cx,
        );
    }
    pub(super) fn plugins(
        &mut self,
        toggle: Option<(String, bool, String)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = self.game_path().to_owned();
        self.run(
            "正在读取插件配置…",
            move |repo| {
                let backup = path_text(&repo.join("run/native-gpui/plugin-backups"));
                let mut args = vec!["-GameDir", &dir];
                if let Some((id, on, revision)) = &toggle {
                    args.extend([
                        "-PluginId",
                        id,
                        "-Key",
                        "enabled",
                        "-ValueJson",
                        if *on { "true" } else { "false" },
                        "-Revision",
                        revision,
                        "-BackupDir",
                        &backup,
                    ]);
                }
                let info = job(repo, "client-plugins", &args)?;
                Ok((info, inspect(repo)?))
            },
            |app, (info, client), _, _| {
                app.client = client;
                app.dialog = Some(Dialog::Plugins(info));
            },
            w,
            cx,
        );
    }
}
