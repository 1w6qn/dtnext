use super::*;
use tasks::Pick;

fn chapter(s: &library::Slot) -> String {
    if let Some(source) = &s.official_source {
        format!("官服导入 · UID {}（本地可游玩档）", source.uid)
    } else if let Some(id) = &s.chapter {
        let progress = id.strip_prefix("st_").unwrap_or(id);
        let progress = progress
            .split_once('-')
            .and_then(|(a, b)| b.parse::<u32>().ok().map(|n| format!("{a}-{n}")))
            .unwrap_or_else(|| progress.to_owned());
        format!("主线进度    {progress}")
    } else if s.template == "maxed" {
        "满配测试档".into()
    } else {
        "普通存档".into()
    }
}

impl Desktop {
    pub(super) fn game_path(&self) -> &str {
        self.client["path"].as_str().unwrap_or_default()
    }
    pub(super) fn slot(&self) -> Option<&library::Slot> {
        self.library
            .slots
            .iter()
            .find(|s| Some(&s.id) == self.library.selected_slot.as_ref())
    }
    fn release(&self) -> Option<&library::Release> {
        self.library
            .releases
            .iter()
            .find(|s| Some(&s.id) == self.library.selected_release.as_ref())
    }

    pub(super) fn portal_service(&self) -> Option<&Service> {
        self.service.as_ref().filter(|service| {
            !self.official
                && service.portal_enabled()
                && self.library.selected_slot.as_ref() == Some(&service.slot)
                && self.library.selected_release.as_ref() == Some(&service.release)
        })
    }

    pub(super) fn refresh_portals(&mut self, cx: &mut Context<Self>) {
        let Some(service) = self.portal_service().cloned() else {
            self.portals.clear();
            self.portal_owner = None;
            return;
        };
        let pid = service.pid;
        if self.portal_owner != Some(pid) {
            self.portals.clear();
            self.portal_owner = None;
        }
        let task = cx
            .background_executor()
            .spawn(async move { service.portal_states() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                if app.portal_service().is_some_and(|s| s.pid == pid) {
                    app.portal_owner = Some(pid);
                    app.portals = result.unwrap_or_default();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn open_portal(
        &mut self,
        target: dtnext_contract::web_portal::Target,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = self.portal_service().cloned() else {
            self.notice("请先运行所选本地存档", true, cx);
            return;
        };
        let pid = service.pid;
        self.run(
            "正在打开本地网页…",
            move |_| service.portal_page(target),
            move |app, url, _, cx| {
                if app.portal_service().is_some_and(|s| s.pid == pid) {
                    if let Err(error) =
                        crate::web_portal_host::spawn(&app.repo, &url, target.title())
                    {
                        app.notice(format!("{error:#}"), true, cx);
                    }
                } else {
                    app.notice("本地存档或服务实例已变更", true, cx);
                }
            },
            w,
            cx,
        );
    }

    pub(super) fn home(&self, w: &Window, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let size = w.viewport_size();
        let width = f32::from(size.width);
        let available = if width < 900. {
            width - 94.
        } else {
            width - 224.
        };
        let height =
            (f32::from(size.height) - 379.).clamp(260., (available * 0.42).clamp(260., 470.));
        let info = if self.service.is_some() {
            status("本地服务运行中", p.good)
        } else {
            status("未发现本地服务", p.muted)
        };
        let client = self.client["version"]
            .as_str()
            .map(|v| format!("Windows   {v}"))
            .unwrap_or_else(|| {
                if self.client.is_null() {
                    "检测中…"
                } else if self.game_path().is_empty() {
                    "选择安装目录"
                } else {
                    "版本未知"
                }
                .into()
            });
        let version = if self.official {
            self.client["resourceVersion"]
                .as_str()
                .unwrap_or("未检测到")
        } else {
            self.release().map_or("获取资源包", |r| &r.version)
        };
        let addr = if self.official {
            "官方服务器".to_owned()
        } else {
            format!(
                "127.0.0.1:{}",
                self.service.as_ref().map_or(8080, |s| s.game)
            )
        };
        let slot = self
            .slot()
            .map_or("选择存档", |s| s.name.as_str())
            .to_owned();
        let mut hero = banner(&self.art.home, height, compact)
            .items_start()
            .gap(px(12.))
            .child(click(
                "mode",
                ghost(
                    "server",
                    if self.official { "官服" } else { "本地服" },
                    white(),
                )
                .child(icon("down", 17., white())),
                cx,
                |a, _, _| a.dialog = Some(Dialog::Mode),
            ))
            .child(
                bold("明日方舟", if compact { 36. } else { 44. }, white())
                    .font_weight(FontWeight::BOLD),
            );
        if !self.official {
            hero = hero.child(click(
                "slot",
                row()
                    .gap(px(11.))
                    .h(px(30.))
                    .max_w(px(300.))
                    .child(icon("archive", 23., white()))
                    .child(bold(slot, 17., white()).truncate())
                    .child(icon("down", 17., white())),
                cx,
                |a, w, c| {
                    if a.library.slots.is_empty() {
                        a.slot_dialog(None, w, c)
                    } else {
                        a.dialog = Some(Dialog::Slots)
                    }
                },
            ));
        }
        hero = hero.child(click(
            "launch",
            row()
                .justify_center()
                .gap(px(15.))
                .bg(p.primary)
                .mt(px(14.))
                .w(px(206.))
                .h(px(52.))
                .rounded(px(12.))
                .child(icon("play", 24., p.on_primary))
                .child(bold("启动游戏", 21., p.on_primary)),
            cx,
            |a, w, c| a.start(true, w, c),
        ));
        let mut config = panel(p);
        let mut portal_count = 0;
        if self
            .portal_service()
            .is_some_and(|service| self.portal_owner == Some(service.pid))
        {
            for state in &self.portals {
                use dtnext_contract::web_portal::Availability;
                if state.status != Availability::Available {
                    continue;
                }
                let target = state.target;
                let row = row()
                    .w_full()
                    .h(px(57.))
                    .px(px(19.))
                    .gap(px(15.))
                    .when(portal_count > 0, |d| {
                        d.border_t_1().border_color(p.border.opacity(0.26))
                    })
                    .child(tile("external", 36., p))
                    .child(bold(state.title.clone(), 17., p.text))
                    .child(div().flex_1())
                    .when(state.red_dot, |d| {
                        d.child(label(format!("{}", state.red_dot_count), 14., p.danger))
                    })
                    .child(icon("right", 18., p.muted));
                config = config.child(click(target.key(), row, cx, move |a, w, c| {
                    a.open_portal(target, w, c)
                }));
                portal_count += 1;
            }
        }
        for (i, (key, text, value, page)) in [
            ("monitor", "客户端", client, Page::Client),
            ("box", "资源版本", version.to_owned(), Page::Resources),
            ("server", "服务地址", addr, Page::Server),
        ]
        .into_iter()
        .enumerate()
        {
            let content = row()
                .w_full()
                .h(px(57.))
                .justify_between()
                .gap(px(8.))
                .px(px(19.))
                .when(i > 0 || portal_count > 0, |d| {
                    d.border_t_1().border_color(p.border.opacity(0.26))
                })
                .child(
                    row()
                        .gap(px(15.))
                        .flex_shrink_0()
                        .child(tile(key, 36., p))
                        .child(bold(text, 17., p.text)),
                )
                .child(detail(value, "right", p));
            config = config.child(click(("config", i), content, cx, move |a, _, c| {
                a.go(page, c)
            }));
        }
        col()
            .flex_shrink_0()
            .child(
                heading("启动台", p).child(row().gap(px(12.)).child(info).child(click(
                    "refresh",
                    ghost("refresh", "", p.text),
                    cx,
                    Self::refresh,
                ))),
            )
            .child(hero)
            .child(section("启动配置", p))
            .child(config)
    }

    fn import_channel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.run(
            "正在导入客户端公开动态及公共贴图…",
            crate::service::import_channel,
            |app, count, _, c| {
                app.refresh_portals(c);
                app.notice(
                    format!("已导入 {count} 条公开动态；本地频道刷新后即可查看。"),
                    false,
                    c,
                );
            },
            w,
            cx,
        );
    }

    pub(super) fn resources(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let current = self.release();
        let mut hero = banner(&self.art.resources, 190., compact);
        if let Some(r) = current {
            let id = r.id.clone();
            hero = hero
                .child(summary(
                    "当前资源",
                    rgb(0x87f1c4).into(),
                    r.version.clone(),
                    format!("适用客户端    {}", r.client),
                    compact,
                ))
                .child(click(
                    "verify",
                    button("shield", "校验资源", rgb(0x171429).into(), white())
                        .absolute()
                        .right(px(15.))
                        .bottom(px(15.)),
                    cx,
                    move |a, w, c| a.verify(id.clone(), w, c),
                ));
        } else {
            hero = hero.child(summary(
                "当前资源",
                white(),
                "尚未选择资源",
                "从本机客户端获取，或导入已有的资源包",
                compact,
            ));
        }
        let mut list = panel(p);
        let mut count = 0;
        for (i, r) in self.library.releases.iter().enumerate() {
            let selected = Some(&r.id) == self.library.selected_release.as_ref();
            if self.history && selected {
                continue;
            }
            let mismatch = self.client["version"]
                .as_str()
                .is_some_and(|v| v != r.client);
            let mut item = row()
                .w_full()
                .px(px(20.))
                .gap(px(18.))
                .h(px(97.))
                .when(count > 0, |d| {
                    d.border_t_1().border_color(p.border.opacity(0.28))
                })
                .when(!compact, |d| d.child(tile("box", 68., p)))
                .child(
                    col()
                        .min_w_0()
                        .flex_1()
                        .gap(px(5.))
                        .child(bold(r.version.clone(), 21., p.text).truncate())
                        .child(label(
                            format!("客户端 {} · 发布 {}", r.client, &r.id[..r.id.len().min(8)]),
                            16.,
                            p.muted,
                        )),
                );
            let id = r.id.clone();
            if let Some(replacement) = r.superseded_by.as_deref() {
                item = item.child(label(
                    format!("同源修正版 {}", &replacement[..replacement.len().min(8)]),
                    15.,
                    p.warning,
                ));
            } else if mismatch {
                item = item.child(label("客户端版本不符", 15., p.warning));
            } else if selected {
                item = item.child(ghost(
                    "check",
                    if r.native_schema_rebuilt {
                        "已选修正版"
                    } else {
                        "已选择"
                    },
                    p.good,
                ));
            } else {
                item = item.child(click(
                    ("select-version", i),
                    secondary("", "切换版本", p),
                    cx,
                    move |a, w, c| {
                        let id = id.clone();
                        a.edit_library(move |repo| library::select_release(repo, &id), w, c);
                    },
                ));
            }
            let r = r.clone();
            list = list.child(item.child(click(
                ("version-info", i),
                ghost("more", "", p.text),
                cx,
                move |a, _, _| a.dialog = Some(Dialog::Release(r.clone())),
            )));
            count += 1;
        }
        if count == 0 {
            list = list.child(hint(
                if self.history {
                    "暂无其他本地版本"
                } else {
                    "本地资源库为空。点击「获取资源包」即可从游戏安装目录生成。"
                },
                p,
            ));
        }
        col()
            .flex_shrink_0()
            .child(
                heading("资源版本", p).child(
                    row()
                        .gap(px(10.))
                        .child(click(
                            "import",
                            secondary("folder", "导入目录", p),
                            cx,
                            |a, w, c| a.pick(Pick::Resources, w, c),
                        ))
                        .child(click(
                            "acquire",
                            primary("download", "获取资源包", p),
                            cx,
                            Self::open_acquire,
                        )),
                ),
            )
            .child(hero)
            .child(
                tabs(
                    ["本地资源", "历史版本"],
                    self.history,
                    p,
                    cx,
                    |a, v, _, _| a.history = v,
                )
                .child(click(
                    "channel-import",
                    ghost("download", "导入动态及公开图片", p.text),
                    cx,
                    Self::import_channel,
                ))
                .child(click(
                    "resources-dir",
                    ghost(
                        "folder",
                        if compact {
                            "资源目录"
                        } else {
                            "打开资源目录"
                        },
                        p.text,
                    ),
                    cx,
                    |a, _, c| {
                        let dir = &a.library.root;
                        if dir.is_dir() {
                            c.open_with_system(Path::new(&path_text(dir)));
                        } else {
                            a.notice("首次获取或导入资源后会自动创建资源目录", false, c);
                        }
                    },
                )),
            )
            .child(list)
    }

    pub(super) fn verify(&mut self, id: String, w: &mut Window, c: &mut Context<Self>) {
        self.run(
            "正在校验资源文件…",
            move |repo| library::verify(repo, &id),
            |a, _, _, c| {
                a.dialog = None;
                a.notice("资源校验通过", false, c);
            },
            w,
            c,
        );
    }

    pub(super) fn saves(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut hero = banner(&self.art.saves, 190., compact).gap(px(9.));
        if let Some(s) = self.slot() {
            let slot = s.clone();
            hero = hero
                .child(status("当前存档", rgb(0x93f5ce).into()))
                .child(
                    row()
                        .gap(px(12.))
                        .child(
                            bold(s.name.clone(), if compact { 24. } else { 33. }, white())
                                .max_w(relative(0.72))
                                .truncate(),
                        )
                        .child(click(
                            "edit",
                            ghost("edit", "", white()),
                            cx,
                            move |a, w, c| a.slot_dialog(Some(&slot), w, c),
                        )),
                )
                .child(label(chapter(s), 17., rgb(0xe6e1f0).into()));
        } else {
            hero = hero.child(summary(
                "当前存档",
                white(),
                "尚无存档",
                "新建普通存档或满配测试档",
                compact,
            ));
        }
        let mut list = panel(p);
        if self.show_backups {
            if self.backups.is_empty() {
                list = list.child(hint(
                    "暂无备份记录。启动本存档的服务后可以创建和查看备份。",
                    p,
                ));
            }
            for (i, b) in self.backups.iter().enumerate() {
                let date = chrono::DateTime::from_timestamp(b.created, 0)
                    .map(|t| {
                        t.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M:%S")
                            .to_string()
                    })
                    .unwrap_or_default();
                list = list.child(
                    row()
                        .w_full()
                        .p(px(18.))
                        .gap(px(15.))
                        .when(i > 0, |d| {
                            d.border_t_1().border_color(p.border.opacity(0.24))
                        })
                        .child(tile("archive", 44., p))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .child(bold(b.label.clone(), 17., p.text))
                                .child(label(b.id.clone(), 14., p.muted).truncate()),
                        )
                        .child(label(date, 15., p.muted)),
                );
            }
        } else {
            let mut slots = self.library.slots.iter().collect::<Vec<_>>();
            slots.sort_by_key(|s| Some(&s.id) != self.library.selected_slot.as_ref());
            if slots.is_empty() {
                list = list.child(hint("点击「新建存档」开始。", p));
            }
            for (i, s) in slots.into_iter().enumerate() {
                let selected = Some(&s.id) == self.library.selected_slot.as_ref();
                let image = if selected {
                    &self.art.home
                } else if s.template == "maxed" {
                    &self.art.resources
                } else {
                    &self.art.server
                };
                let item = row()
                    .h(px(100.))
                    .w_full()
                    .gap(px(if compact { 9. } else { 20. }))
                    .px(px(if compact { 12. } else { 19. }))
                    .when(i > 0, |d| {
                        d.border_t_1().border_color(p.border.opacity(0.27))
                    })
                    .when(!compact, |d| {
                        d.child(
                            img(image.clone())
                                .w(px(206.))
                                .h(px(76.))
                                .overflow_hidden()
                                .object_fit(ObjectFit::Cover)
                                .rounded(px(9.)),
                        )
                    })
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .child(bold(s.name.clone(), 20., p.text).truncate())
                            .child(label(chapter(s), 16., p.muted).truncate()),
                    );
                let item = if selected {
                    item.child(click(
                        "backup",
                        secondary("archive", "创建备份", p),
                        cx,
                        |a, w, c| a.backups(true, w, c),
                    ))
                } else {
                    let id = s.id.clone();
                    item.child(click(
                        ("switch-slot", i),
                        secondary("", "切换存档", p),
                        cx,
                        move |a, w, c| {
                            let id = id.clone();
                            a.edit_library(move |repo| library::select_slot(repo, &id), w, c);
                        },
                    ))
                };
                let slot = s.clone();
                list = list.child(item.child(click(
                    ("edit-slot", i),
                    ghost("more", "", p.text),
                    cx,
                    move |a, w, c| a.slot_dialog(Some(&slot), w, c),
                )));
            }
        }
        col()
            .flex_shrink_0()
            .child(
                heading("存档管理", p)
                    .child(click(
                        "official-login-import",
                        secondary("upload", "官服账号导入", p),
                        cx,
                        Self::official_import,
                    ))
                    .child(click(
                        "new-slot",
                        primary("plus", "新建存档", p),
                        cx,
                        |a, w, c| a.slot_dialog(None, w, c),
                    )),
            )
            .child(hero)
            .child(tabs(
                ["全部存档", "备份记录"],
                self.show_backups,
                p,
                cx,
                |a, second, w, c| {
                    if second {
                        a.backups(false, w, c)
                    } else {
                        a.show_backups = false;
                    }
                },
            ))
            .child(list)
    }

    pub(super) fn client_page(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let info = &self.client;
        let found = info["found"] == true;
        let head = if found {
            summary(
                "已检测到客户端",
                rgb(0x8cefc7).into(),
                format!(
                    "Windows  {}",
                    info["version"].as_str().unwrap_or("版本未知")
                ),
                format!(
                    "资源版本    {}",
                    info["resourceVersion"].as_str().unwrap_or("未检测到")
                ),
                compact,
            )
        } else {
            summary(
                "Windows",
                white(),
                if info.is_null() {
                    "检测中…"
                } else {
                    "未选择客户端"
                },
                info["message"]
                    .as_str()
                    .unwrap_or("正在查找游戏目录…")
                    .to_owned(),
                compact,
            )
        };
        let path = if found {
            self.game_path()
        } else {
            "尚未指定目录"
        }
        .to_owned();
        let bridge = info["bridgeStatus"].as_str();
        let installed = bridge == Some("registered");
        let artifact = &info["bridgeArtifact"];
        let install = bridge == Some("clean")
            && artifact["bridgeReady"] == true
            && artifact["proxyReady"] == true;
        let update = installed && artifact["updateAvailable"] == true;
        let mut plugins = info["configuredPlugins"]
            .as_array()
            .map(|v| {
                format!(
                    "已启用  {}  个插件",
                    v.iter().filter(|v| v["enabled"] == true).count()
                )
            })
            .unwrap_or_else(|| "未读取插件配置".into());
        if info["pluginToolIssue"].is_string() {
            plugins.push_str(" · 仅查看配置");
        }
        let buttons = row()
            .gap(px(10.))
            .child(click(
                "choose",
                secondary("", "更改目录", p),
                cx,
                |a, w, c| a.pick(Pick::Client, w, c),
            ))
            .when(found, |d| {
                d.child(click(
                    "open-dir",
                    secondary("external", "", p).px(px(10.)),
                    cx,
                    |a, _, c| c.open_with_system(Path::new(a.game_path())),
                ))
            });
        let mut bridge_row = row()
            .px(px(18.))
            .h(px(94.))
            .gap(px(16.))
            .when(!compact, |d| d.child(tile("plug", 61., p)))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(5.))
                    .child(
                        row()
                            .gap(px(16.))
                            .child(bold("客户端桥", 20., p.text))
                            .when(installed, |d| d.child(status("已安装", p.good))),
                    )
                    .child(
                        label(
                            info["bridgeCompatibility"]
                                .as_str()
                                .unwrap_or("请先选择游戏安装目录")
                                .to_owned(),
                            15.,
                            p.muted,
                        )
                        .truncate(),
                    ),
            );
        if found {
            bridge_row = bridge_row
                .child(click(
                    "bridge",
                    secondary(
                        "",
                        if install {
                            "安装组件"
                        } else if update {
                            "使用本地构建"
                        } else {
                            "检查更新"
                        },
                        p,
                    ),
                    cx,
                    move |a, w, c| {
                        if update || install {
                            a.dialog = Some(Dialog::Bridge(update))
                        } else {
                            a.run(
                                "正在检查本地组件…",
                                tasks::inspect,
                                |app, info, _, _| {
                                    app.client = info;
                                    app.dialog = Some(Dialog::ClientInfo);
                                },
                                w,
                                c,
                            )
                        }
                    },
                ))
                .child(click(
                    "more-bridge",
                    ghost("more", "", p.text),
                    cx,
                    |a, _, _| a.dialog = Some(Dialog::ClientInfo),
                ));
        }
        col()
            .flex_shrink_0()
            .child(heading("客户端", p).child(click(
                "inspect",
                primary("refresh", "重新检测", p),
                cx,
                Self::refresh,
            )))
            .child(banner(&self.art.client, 190., compact).child(head))
            .child(section("安装位置", p))
            .child(
                panel(p).child(
                    row()
                        .h(px(66.))
                        .px(px(20.))
                        .gap(px(14.))
                        .child(icon("folder", 30., p.accent))
                        .child(label(path, 17., p.text).flex_1().min_w_0().truncate())
                        .child(buttons),
                ),
            )
            .child(section("客户端组件", p))
            .child(
                panel(p).child(bridge_row).child(click(
                    "plugins",
                    row()
                        .px(px(18.))
                        .h(px(94.))
                        .gap(px(16.))
                        .border_t_1()
                        .border_color(p.border.opacity(0.3))
                        .when(!compact, |d| d.child(tile("puzzle", 61., p)))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(5.))
                                .child(bold("插件管理", 20., p.text))
                                .child(label(plugins, 15., p.muted).truncate()),
                        )
                        .child(icon("right", 23., p.text)),
                    cx,
                    |a, w, c| {
                        if a.client["pluginToolIssue"].is_string() {
                            a.dialog = Some(Dialog::PluginSummary);
                        } else if a.client["bridgeStatus"] != "registered" {
                            a.notice("请先选择游戏目录并核对客户端桥安装状态", true, c);
                        } else {
                            a.plugins(None, w, c);
                        }
                    },
                )),
            )
    }

    pub(super) fn server_page(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let s = self.service.as_ref();
        let mut head = heading("服务端", p);
        let mut hero = banner(&self.art.server, 190., compact);
        let mut actions = row().absolute().bottom(px(13.)).right(px(14.)).gap(px(10.));
        if let Some(s) = s {
            head = head.child(click(
                "console",
                primary("grid", "打开控制台", p),
                cx,
                Self::open_console,
            ));
            hero = hero.child(summary(
                "运行中",
                rgb(0x8cefc7).into(),
                "本地服务",
                format!("进程 ID    {}", s.pid),
                compact,
            ));
            if s.managed() {
                for restart in [true, false] {
                    let (key, name, color) = if restart {
                        ("refresh", "重启服务", white())
                    } else {
                        ("stop", "停止服务", rgb(0xffaba4).into())
                    };
                    let service = s.clone();
                    actions = actions.child(click(
                        name,
                        button(key, name, rgb(0x151125).into(), color)
                            .border_1()
                            .border_color(white().opacity(0.45)),
                        cx,
                        move |a, _, _| {
                            let target = restart
                                .then(|| {
                                    a.library
                                        .effective_release(&service.release)
                                        .map(|r| r.id.clone())
                                })
                                .flatten();
                            a.dialog = Some(Dialog::Stop(service.clone(), restart, target));
                        },
                    ));
                }
                if let Some(target) = self.library.selected_release.as_ref().filter(|id| {
                    id.as_str() != s.release.as_str()
                        && Some(&s.slot) == self.library.selected_slot.as_ref()
                }) {
                    let target = target.clone();
                    let service = s.clone();
                    actions = actions.child(click(
                        "apply-selected-release",
                        button(
                            "refresh",
                            "应用所选资源并重启",
                            rgb(0x151125).into(),
                            white(),
                        ),
                        cx,
                        move |a, _, _| {
                            a.dialog =
                                Some(Dialog::Stop(service.clone(), true, Some(target.clone())))
                        },
                    ));
                }
            } else {
                actions = actions.child(button("shield", "仅查看", rgb(0x151125).into(), white()));
            }
        } else {
            head = head.child(click(
                "detect-service",
                secondary("refresh", "刷新状态", p),
                cx,
                Self::refresh,
            ));
            hero = hero.child(summary(
                "未发现本地服务",
                white(),
                "本地服务",
                "启动后关闭桌面窗口仍可继续运行",
                compact,
            ));
            actions = actions.child(click(
                "start",
                primary("play", "启动服务", p),
                cx,
                |a, w, c| a.start(false, w, c),
            ));
        }
        let mut connections = panel(p);
        for (key, name, port, border) in [
            ("globe", "游戏地址", s.map_or(8080, |s| s.game), false),
            ("shield", "管理地址", s.map_or(8081, |s| s.manage), true),
        ] {
            let addr = format!("127.0.0.1:{port}");
            connections = connections.child(click(
                name,
                line(key, name, border, p).child(detail(addr.clone(), "copy", p)),
                cx,
                move |a, _, c| {
                    c.write_to_clipboard(ClipboardItem::new_string(addr.clone()));
                    a.notice("地址已复制", false, c);
                },
            ));
        }
        let slot = s
            .map(|s| self.library.slots.iter().find(|v| v.id == s.slot))
            .unwrap_or_else(|| self.slot());
        let release = s
            .map(|s| self.library.releases.iter().find(|v| v.id == s.release))
            .unwrap_or_else(|| self.release());
        col()
            .flex_shrink_0()
            .child(head)
            .child(hero.child(actions))
            .child(
                section("连接信息", p).child(
                    row()
                        .gap(px(12.))
                        .when(self.services.len() > 1, |d| {
                            d.child(click(
                                "instances",
                                ghost("server", "切换实例", p.accent),
                                cx,
                                |a, _, _| a.dialog = Some(Dialog::Services),
                            ))
                        })
                        .child(click(
                            "logs",
                            ghost("terminal", "查看日志", p.accent)
                                .child(icon("right", 18., p.accent)),
                            cx,
                            |a, _, c| a.go(Page::Logs, c),
                        )),
                ),
            )
            .child(connections)
            .child(section("运行配置", p))
            .child(
                panel(p)
                    .child(click(
                        "server-save",
                        line("archive", "当前存档", false, p).child(detail(
                            slot.map_or("未选择", |v| &v.name).to_owned(),
                            "right",
                            p,
                        )),
                        cx,
                        |a, _, c| a.go(Page::Saves, c),
                    ))
                    .child(click(
                        "server-res",
                        line("layers", "资源版本", true, p).child(detail(
                            release.map_or("未选择", |v| &v.version).to_owned(),
                            "right",
                            p,
                        )),
                        cx,
                        |a, _, c| a.go(Page::Resources, c),
                    )),
            )
    }
}
