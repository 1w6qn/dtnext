use super::*;
use tasks::{Pick, save};

pub(super) enum Dialog {
    Mode,
    Slots,
    Services,
    StartPage,
    Slot(Option<String>, Entity<InputState>, bool),
    OfficialImport(official_import::Draft),
    Colors([Entity<InputState>; 4]),
    Acquire(Option<PathBuf>),
    Release(library::Release),
    Plugins(Value),
    PluginSummary,
    ClientInfo,
    Bridge(bool),
    Stop(Service, bool, Option<String>),
    Update(String, Value),
}

impl Desktop {
    fn preferences(&mut self, prefs: Preferences, cx: &mut Context<Self>) {
        match save(&self.repo, "desktop.json", &prefs) {
            Ok(()) => {
                self.prefs = prefs;
                self.dialog = None;
            }
            Err(e) => self.notice(format!("无法保存设置 · {e:#}"), true, cx),
        }
    }

    pub(super) fn appearance(&mut self, theme: Appearance, cx: &mut Context<Self>) {
        if let Err(e) = save(&self.repo, "appearance.json", &theme) {
            return self.notice(format!("无法保存主题 · {e:#}"), true, cx);
        }
        self.theme = theme;
        theme.apply(cx);
        self.dialog = None;
        if let Appearance::Custom(custom) = theme {
            self.preferences(
                Preferences {
                    custom,
                    ..self.prefs.clone()
                },
                cx,
            );
        }
        cx.refresh_windows();
    }

    pub(super) fn settings(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let themes = [
            ("深海", Appearance::DeepSea),
            ("日光", Appearance::Daylight),
            ("高对比度", Appearance::HighContrast),
            ("自定义", Appearance::Custom(self.prefs.custom)),
        ];
        let previews = row()
            .p(px(if compact { 8. } else { 18. }))
            .gap(px(if compact { 8. } else { 18. }))
            .w_full()
            .children(themes.into_iter().map(|(title, theme)| {
                let t = theme.palette();
                let selected = theme == self.theme;
                let miniature = row()
                    .relative()
                    .rounded(px(12.))
                    .h(px(if compact { 92. } else { 132. }))
                    .w_full()
                    .bg(t.background)
                    .border_2()
                    .border_color(if selected {
                        p.primary
                    } else {
                        p.border.opacity(0.46)
                    })
                    .p(px(7.))
                    .gap(px(7.))
                    .child(
                        col()
                            .w(relative(0.24))
                            .h_full()
                            .justify_between()
                            .py(px(5.))
                            .children((0..5).map(|i| {
                                row()
                                    .h(px(12.))
                                    .gap(px(4.))
                                    .px(px(3.))
                                    .rounded(px(3.))
                                    .when(i == 1, |d| d.bg(t.selected))
                                    .child(div().size(px(5.)).rounded_full().bg(t.muted))
                                    .child(
                                        div()
                                            .h(px(4.))
                                            .flex_1()
                                            .rounded_full()
                                            .bg(t.muted.opacity(0.6)),
                                    )
                            })),
                    )
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap(px(6.))
                            .py(px(4.))
                            .child(
                                row()
                                    .justify_between()
                                    .child(
                                        div().h(px(5.)).w(relative(0.36)).rounded_full().bg(t.text),
                                    )
                                    .child(
                                        div()
                                            .h(px(5.))
                                            .w(relative(0.2))
                                            .rounded_full()
                                            .bg(t.primary),
                                    ),
                            )
                            .child(
                                img(self.art.home.clone())
                                    .w_full()
                                    .h(relative(0.42))
                                    .object_fit(ObjectFit::Fill)
                                    .grayscale(theme == Appearance::HighContrast)
                                    .rounded(px(4.)),
                            )
                            .children((0..2).map(|_| {
                                row()
                                    .flex_1()
                                    .justify_between()
                                    .px(px(6.))
                                    .bg(t.surface)
                                    .rounded(px(4.))
                                    .child(
                                        div().h(px(4.)).w(relative(0.5)).bg(t.muted).rounded_full(),
                                    )
                                    .child(
                                        div()
                                            .h(px(6.))
                                            .w(relative(0.26))
                                            .bg(t.primary)
                                            .rounded_full(),
                                    )
                            })),
                    )
                    .when(selected, |d| {
                        d.child(
                            row()
                                .absolute()
                                .top(px(5.))
                                .right(px(5.))
                                .size(px(23.))
                                .justify_center()
                                .rounded_full()
                                .bg(p.primary)
                                .child(icon("check", 16., p.on_primary)),
                        )
                    });
                let preview = col()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .child(miniature)
                    .child(
                        row()
                            .gap(px(7.))
                            .child(bold(title, if compact { 14. } else { 17. }, p.text))
                            .when(matches!(theme, Appearance::Custom(_)), |d| {
                                d.child(icon("edit", 17., p.text))
                            }),
                    );
                click(title, preview, cx, move |a, w, c| match theme {
                    Appearance::Custom(v) => {
                        let fields = [v.background, v.panel, v.text, v.accent].map(|rgb| {
                            c.new(|c| InputState::new(w, c).default_value(format!("#{rgb:06X}")))
                        });
                        a.dialog = Some(Dialog::Colors(fields));
                    }
                    _ => a.appearance(theme, c),
                })
            }));
        let reset = click(
            "reset",
            secondary("refresh", "恢复默认", p),
            cx,
            |a, _, c| {
                a.preferences(Preferences::default(), c);
                a.appearance(Appearance::default(), c);
            },
        );
        let start = PAGES[self.prefs.start as usize].2;
        col()
            .flex_shrink_0()
            .child(heading("设置", p).child(reset))
            .child(section("外观主题", p).h(px(46.)).pt_0())
            .child(panel(p).child(previews))
            .child(section("启动与窗口", p))
            .child(
                panel(p)
                    .child(click(
                        "default-page",
                        line("home", "默认页面", false, p).child(
                            secondary("", start, p)
                                .gap(px(18.))
                                .child(icon("down", 17., p.accent)),
                        ),
                        cx,
                        |a, _, _| a.dialog = Some(Dialog::StartPage),
                    ))
                    .child(click(
                        "minimize-on-launch",
                        line("minus", "启动游戏后最小化", true, p)
                            .child(toggle(self.prefs.minimize, p)),
                        cx,
                        |a, _, c| {
                            a.preferences(
                                Preferences {
                                    minimize: !a.prefs.minimize,
                                    ..a.prefs.clone()
                                },
                                c,
                            )
                        },
                    )),
            )
            .child(section("关于", p))
            .child(
                panel(p).child(
                    row()
                        .h(px(68.))
                        .px(px(20.))
                        .gap(px(14.))
                        .child(icon("brand", 30., p.primary))
                        .child(bold("DoctorateNext", 18., p.text).font_family("Segoe UI"))
                        .child(label(concat!("v", env!("CARGO_PKG_VERSION")), 16., p.muted))
                        .child(div().flex_1())
                        .child(click(
                            "update",
                            primary("", "检查更新", p),
                            cx,
                            |a, w, c| a.pick(Pick::Update, w, c),
                        )),
                ),
            )
    }

    pub(super) fn slot_dialog(
        &mut self,
        slot: Option<&library::Slot>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = slot.map(|s| s.name.clone()).unwrap_or_default();
        let input = cx.new(|c| {
            InputState::new(w, c)
                .placeholder("输入存档名称")
                .default_value(name)
        });
        input.update(cx, |s, c| s.focus(w, c));
        self.dialog = Some(Dialog::Slot(slot.map(|s| s.id.clone()), input, false));
    }

    fn confirm(&mut self, w: &mut Window, c: &mut Context<Self>) {
        match self.dialog.as_ref() {
            Some(Dialog::Slot(id, input, maxed)) => {
                let name = input.read(c).value().to_string();
                let id = id.clone();
                let maxed = *maxed;
                self.edit_library(
                    move |repo| {
                        if let Some(id) = id {
                            library::rename_slot(repo, &id, &name)
                        } else {
                            library::create_slot(repo, &name, maxed)
                        }
                    },
                    w,
                    c,
                );
            }
            Some(Dialog::Colors(inputs)) => {
                let values = inputs.each_ref().map(|v| {
                    let text = v.read(c).value();
                    let digits = text.trim().trim_start_matches('#');
                    if digits.len() == 6 {
                        u32::from_str_radix(digits, 16).ok()
                    } else {
                        None
                    }
                });
                let [Some(background), Some(panel), Some(text), Some(accent)] = values else {
                    return self.notice("请使用六位十六进制颜色值", true, c);
                };
                let custom = CustomColors {
                    background,
                    panel,
                    text,
                    accent,
                };
                if !custom.valid() {
                    return self.notice("文字与背景、面板的对比度需达到 4.5", true, c);
                }
                self.appearance(Appearance::Custom(custom), c);
            }
            Some(Dialog::Acquire(Some(schemas))) => self.acquire(schemas.clone(), w, c),
            Some(Dialog::Release(r)) => self.verify(r.id.clone(), w, c),
            Some(Dialog::ClientInfo | Dialog::PluginSummary) => {
                let plugins = matches!(self.dialog, Some(Dialog::PluginSummary));
                self.dialog = None;
                self.run(
                    "正在离线构建客户端桥和插件配置工具…",
                    |repo| {
                        job(repo, "maintenance", &["-Kind", "client-bridge"])?;
                        tasks::inspect(repo)
                    },
                    move |app, info, w, c| {
                        app.client = info;
                        if plugins
                            && app.client["bridgeStatus"] == "registered"
                            && app.client["pluginToolIssue"].is_null()
                        {
                            app.plugins(None, w, c);
                        } else {
                            app.dialog = Some(Dialog::ClientInfo);
                        }
                    },
                    w,
                    c,
                );
            }
            Some(Dialog::Bridge(update)) => {
                let op = if *update { "update" } else { "install" };
                let dir = self.game_path().to_owned();
                self.dialog = None;
                self.run(
                    "正在处理客户端桥…",
                    move |repo| {
                        job(repo, "client-bridge", &["-GameDir", &dir, "-Action", op])?;
                        Ok(())
                    },
                    |a, _, w, c| a.refresh(w, c),
                    w,
                    c,
                );
            }
            Some(Dialog::Stop(s, restart, target)) => {
                let s = s.clone();
                let restart = *restart;
                let target = target.clone();
                self.dialog = None;
                self.run(
                    if restart {
                        "正在重启服务…"
                    } else {
                        "正在保存并停止服务…"
                    },
                    move |repo| {
                        if restart {
                            let lib = library::load(repo)?;
                            let target = target.as_deref().unwrap_or(&s.release);
                            let effective = lib
                                .effective_release(target)
                                .context("确认的资源已经不可用，请刷新")?;
                            ensure!(target == effective.id, "此资源已有修复版，请刷新后选择");
                            let restarted = s.restart(repo, &lib, target)?;
                            Ok((Some(restarted), Some(lib)))
                        } else {
                            s.stop()?;
                            Ok((None, None))
                        }
                    },
                    |a, (service, lib), _, c| {
                        if let Some(lib) = lib {
                            a.library = lib;
                        }
                        a.switch_service(service);
                        a.refresh_service(c);
                    },
                    w,
                    c,
                );
            }
            Some(Dialog::Update(path, info)) => {
                let path = path.clone();
                let sha = info["sha256"].as_str().unwrap_or_default().to_owned();
                self.dialog = None;
                self.run(
                    "正在准备更新…",
                    move |repo| {
                        job(
                            repo,
                            "desktop-update",
                            &["-Action", "queue", "-Archive", &path, "-ExpectedSha", &sha],
                        )
                    },
                    |a, v, _, c| a.notice(v["message"].as_str().unwrap_or("已安排更新"), false, c),
                    w,
                    c,
                );
            }
            _ => {}
        }
    }

    pub(super) fn modal(&self, dialog: &Dialog, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut body = col().gap(px(10.)).w_full();
        let mut submit = None;
        let option = |name: String, active: bool| {
            row()
                .justify_between()
                .rounded(px(9.))
                .px(px(14.))
                .h(px(41.))
                .bg(if active { p.selected } else { p.surface })
                .child(bold(name, 16., p.text).truncate())
                .when(active, |d| d.child(icon("check", 19., p.accent)))
        };
        let title = match dialog {
            Dialog::Mode => {
                for (name, official) in [("本地服", false), ("官服", true)] {
                    body = body.child(click(
                        name,
                        option(name.into(), self.official == official),
                        cx,
                        move |a, _, cx| {
                            a.official = official;
                            a.dialog = None;
                            a.refresh_portals(cx);
                        },
                    ));
                }
                "选择服务器"
            }
            Dialog::StartPage => {
                for (page, _, name) in PAGES {
                    body = body.child(click(
                        name,
                        option(name.into(), self.prefs.start == page),
                        cx,
                        move |a, _, c| {
                            a.preferences(
                                Preferences {
                                    start: page,
                                    ..a.prefs.clone()
                                },
                                c,
                            )
                        },
                    ));
                }
                "默认页面"
            }
            Dialog::Services => {
                for s in &self.services {
                    let item = s.clone();
                    body = body.child(click(
                        ("instance", s.pid as usize),
                        option(
                            format!("127.0.0.1:{}    PID {}", s.game, s.pid),
                            self.service.as_ref().is_some_and(|v| v.pid == s.pid),
                        ),
                        cx,
                        move |a, _, _| a.switch_service(Some(item.clone())),
                    ));
                }
                "切换服务实例"
            }
            Dialog::Slots => {
                for (i, slot) in self.library.slots.iter().enumerate() {
                    let id = slot.id.clone();
                    body = body.child(click(
                        ("quick-slot", i),
                        option(
                            slot.name.clone(),
                            Some(&id) == self.library.selected_slot.as_ref(),
                        ),
                        cx,
                        move |a, w, c| {
                            let id = id.clone();
                            a.edit_library(move |repo| library::select_slot(repo, &id), w, c);
                        },
                    ));
                }
                body = body.child(click(
                    "manage-slots",
                    ghost("archive", "存档管理", p.accent),
                    cx,
                    |a, _, c| a.go(Page::Saves, c),
                ));
                "选择存档"
            }
            Dialog::Slot(id, input, maxed) => {
                body = body.child(Input::new(input));
                if id.is_none() {
                    body = body.child(click(
                        "template",
                        row()
                            .justify_between()
                            .py(px(6.))
                            .child(label("满配测试档", 16., p.text))
                            .child(toggle(*maxed, p)),
                        cx,
                        |a, _, _| {
                            if let Some(Dialog::Slot(_, _, maxed)) = &mut a.dialog {
                                *maxed = !*maxed;
                            }
                        },
                    ));
                }
                submit = Some("保存");
                if id.is_some() {
                    "重命名存档"
                } else {
                    "新建存档"
                }
            }
            Dialog::OfficialImport(draft) => {
                body = body.child(self.official_import_body(draft, cx));
                "官服只读导入"
            }
            Dialog::Colors(inputs) => {
                for (name, input) in ["背景", "面板", "文字", "强调色"].into_iter().zip(inputs)
                {
                    body = body.child(
                        row()
                            .gap(px(12.))
                            .child(label(name, 15., p.text).w(px(60.)))
                            .child(div().flex_1().child(Input::new(input))),
                    );
                }
                submit = Some("应用主题");
                "自定义主题"
            }
            Dialog::Acquire(schemas) => {
                let info = &self.client;
                let source = |title: &'static str, path: String, kind| {
                    click(
                        title,
                        row()
                            .justify_between()
                            .gap(px(10.))
                            .p(px(12.))
                            .rounded(px(9.))
                            .bg(p.surface)
                            .child(
                                col()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .child(bold(title, 16., p.text))
                                    .child(label(path, 14., p.muted).truncate()),
                            )
                            .child(icon("folder", 21., p.accent)),
                        cx,
                        move |a, w, c| a.pick(kind, w, c),
                    )
                };
                body = body.child(source(
                    "游戏安装目录",
                    info["path"]
                        .as_str()
                        .unwrap_or("选择本机国服 PC 客户端")
                        .to_owned(),
                    Pick::Client,
                ));
                if let (Some(client), Some(version)) =
                    (info["version"].as_str(), info["resourceVersion"].as_str())
                {
                    body = body
                        .child(label(
                            format!("Windows {client}  ·  {version}"),
                            14.,
                            p.accent,
                        ))
                        .child(source(
                            "客户端表结构",
                            schemas
                                .as_deref()
                                .map(path_text)
                                .unwrap_or_else(|| "选择包含 gacha_table.json 的目录".into()),
                            Pick::Schemas,
                        ));
                    if schemas.is_some() {
                        body = body.child(
                            "从本机游戏文件离线生成资源包，校验通过后自动选用。游戏目录保持不变。",
                        );
                        submit = Some("获取并使用");
                    } else {
                        body = body.child("首次获取需要与客户端版本匹配的表结构。也可以将表结构放入 data/schemas。");
                    }
                } else if info["resourceToolsMissing"] == true
                    && self.repo.join("Cargo.toml").is_file()
                {
                    body = body
                        .child("缺少 data-package，需要先构建本地服务和工具。")
                        .child(click(
                            "build-tools",
                            secondary("box", "构建本地工具", p),
                            cx,
                            |a, w, c| {
                                a.run(
                                    "正在离线构建本地服务和工具…",
                                    |repo| {
                                        job(repo, "maintenance", &["-Kind", "tools"])?;
                                        tasks::inspect(repo)
                                    },
                                    |app, info, _, _| app.client = info,
                                    w,
                                    c,
                                )
                            },
                        ));
                } else {
                    body = body.child(
                        info["versionMessage"]
                            .as_str()
                            .or_else(|| info["resourceVersionMessage"].as_str())
                            .or_else(|| info["message"].as_str())
                            .unwrap_or("请先选择游戏安装目录。")
                            .to_owned(),
                    );
                }
                "从本机客户端获取资源包"
            }
            Dialog::Release(r) => {
                let dir = self.library.root.join("releases").join(&r.id);
                body = body
                    .child(format!("资源日期    {}", resource_date(&r.version)))
                    .child(format!("客户端    {}", r.client))
                    .child(click(
                        "release-path",
                        secondary("folder", "打开版本目录", p),
                        cx,
                        move |_, _, c| c.open_with_system(Path::new(&path_text(&dir))),
                    ));
                submit = Some("校验资源");
                "版本详情"
            }
            Dialog::ClientInfo => {
                for key in [
                    "bridgeCompatibility",
                    "versionMessage",
                    "resourceVersionMessage",
                    "pluginMessage",
                ] {
                    if let Some(text) = self.client[key].as_str() {
                        body = body.child(text.to_owned());
                    }
                }
                let artifact = &self.client["bridgeArtifact"];
                body = body.child(if artifact["bridgeReady"] != true {
                    "未找到用于比对的本地 DLL，无法检查更新。"
                } else if self.client["bridgeStatus"] == "clean" {
                    if artifact["proxyReady"] == true {
                        "本地安装文件已就绪。"
                    } else {
                        "安装文件缺少代理加载器。"
                    }
                } else if self.client["bridgeStatus"] != "registered" {
                    "请先核对现有安装，再检查更新。"
                } else if artifact["updateAvailable"] == true {
                    "本地构建与已安装的 DLL 不同，尚未替换。"
                } else {
                    "已安装的 DLL 与本地构建一致。"
                });
                if self.client["pluginToolIssue"].is_null() {
                    body = body.child("插件配置工具可用。");
                }
                "客户端检测结果"
            }
            Dialog::PluginSummary => {
                if let Some(items) = self.client["configuredPlugins"].as_array() {
                    for item in items {
                        let state = match item["enabled"].as_bool() {
                            Some(true) => "已启用",
                            Some(false) => "已停用",
                            None => "使用默认值",
                        };
                        body = body.child(
                            row()
                                .justify_between()
                                .h(px(32.))
                                .flex_shrink_0()
                                .child(
                                    label(
                                        item["label"].as_str().unwrap_or_default().to_owned(),
                                        16.,
                                        p.text,
                                    )
                                    .truncate(),
                                )
                                .child(label(state, 14., p.muted)),
                        );
                    }
                } else if let Some(error) = self.client["pluginMessage"].as_str() {
                    body = body.child(error.to_owned());
                }
                "插件配置 · 只读"
            }
            Dialog::Plugins(info) => {
                if let Some(rows) = info["rows"].as_array() {
                    for (i, item) in rows.iter().enumerate() {
                        let Some(field) = item["fields"]
                            .as_array()
                            .and_then(|fields| fields.iter().find(|f| f["key"] == "enabled"))
                        else {
                            continue;
                        };
                        let on = field["value"] == true;
                        let id = item["id"].as_str().unwrap_or_default().to_owned();
                        let revision = info["revision"].as_str().unwrap_or_default().to_owned();
                        let item_row = row().justify_between().h(px(38.)).child(label(
                            item["label"].as_str().unwrap_or(&id).to_owned(),
                            16.,
                            p.text,
                        ));
                        body = if item["explanation"] == "" && info["running"] != true {
                            body.child(click(
                                ("plugin", i),
                                item_row.child(toggle(on, p)),
                                cx,
                                move |a, w, c| {
                                    a.plugins(Some((id.clone(), !on, revision.clone())), w, c)
                                },
                            ))
                        } else {
                            body.child(item_row.child(label(
                                if on {
                                    "已启用 · 只读"
                                } else {
                                    "已停用 · 只读"
                                },
                                14.,
                                p.muted,
                            )))
                        };
                    }
                }
                "插件管理"
            }
            Dialog::Bridge(update) => {
                body = body
                    .child("请先退出游戏。确认后将更改以下游戏目录的客户端桥。")
                    .child(self.game_path().to_owned());
                submit = Some(if *update { "更新" } else { "安装" });
                "客户端桥"
            }
            Dialog::Stop(s, restart, target) => {
                body = body.child(format!(
                    "将断开本地服务 127.0.0.1:{} 的连接并保存进度。",
                    s.game
                ));
                if *restart {
                    let target = target.as_deref().unwrap_or(&s.release);
                    if target != s.release {
                        let date = |id: &str| {
                            self.library
                                .releases
                                .iter()
                                .find(|r| r.id == id)
                                .map(|r| resource_date(&r.version))
                        };
                        body = body.child(match (date(&s.release), date(target)) {
                            (Some(old), Some(new)) if old != new => {
                                format!("资源 {} → {}；同一存档重启。", old, new)
                            }
                            _ => "应用所选资源；同一存档重启。".into(),
                        });
                        submit = Some("应用资源并重启");
                    } else {
                        body = body.child("保持当前资源，不切换其他版本。");
                        submit = Some("重启服务");
                    }
                } else {
                    submit = Some("停止服务");
                }
                "确认操作"
            }
            Dialog::Update(_, info) => {
                body = body
                    .child(format!("{}  →  {}", info["oldVersion"], info["newVersion"]))
                    .child(format!("SHA-256    {}", info["sha256"]));
                submit = Some("安排更新");
                "更新包校验通过"
            }
        };
        let mut content = panel(p)
            .w(px(440.))
            .max_h(relative(0.86))
            .shadow_xl()
            .p(px(21.))
            .gap(px(16.))
            .child(
                row()
                    .justify_between()
                    .child(bold(title, 22., p.text))
                    .child(click("dismiss", ghost("x", "", p.muted), cx, |a, _, _| {
                        a.dialog = None
                    })),
            );
        if matches!(dialog, Dialog::ClientInfo | Dialog::PluginSummary) {
            let artifact = &self.client["bridgeArtifact"];
            let issue = self.client["pluginToolIssue"].as_str();
            if let Some(message) = issue {
                content = content.child(div().text_color(p.warning).child(message.to_owned()));
            }
            if issue.is_some()
                || artifact["bridgeReady"] != true
                || (self.client["bridgeStatus"] == "clean" && artifact["proxyReady"] != true)
            {
                if self.client["canBuildBridge"] == true {
                    content = content.child(
                        div()
                            .text_color(p.muted)
                            .child("构建只生成本地工具和安装文件，不会改动游戏目录。"),
                    );
                    submit = Some("构建本地组件");
                } else {
                    content = content.child("请从完整桌面包中恢复缺少的组件。");
                }
            }
        }
        content = content.child(body.id("dialog-body").min_h_0().overflow_y_scroll());
        if let Some(text) = submit {
            content = content.child(
                row()
                    .justify_end()
                    .gap(px(10.))
                    .child(click(
                        "cancel",
                        secondary("", "取消", p),
                        cx,
                        |a, _, _| a.dialog = None,
                    ))
                    .child(click("confirm", primary("", text, p), cx, Self::confirm)),
            );
        }
        row()
            .absolute()
            .top(px(34.))
            .bottom_0()
            .left_0()
            .right_0()
            .justify_center()
            .bg(black().opacity(0.56))
            .occlude()
            .child(content)
    }
}
