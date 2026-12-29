use super::*;
use tasks::{Pick, save};

mod client;
mod pickers;
mod resources;

struct Modal {
    title: &'static str,
    body: Div,
    submit: Option<&'static str>,
}

impl Modal {
    fn new(title: &'static str, body: Div) -> Self {
        Self {
            title,
            body,
            submit: None,
        }
    }

    fn submit(mut self, text: &'static str) -> Self {
        self.submit = Some(text);
        self
    }
}

fn dialog_body() -> Div {
    col().gap(px(10.)).w_full()
}

#[derive(Default)]
pub(super) struct DialogSlot {
    pub(super) current: Option<Dialog>,
    pub(super) revision: u64,
}

impl DialogSlot {
    pub(super) fn show(&mut self, dialog: Dialog) {
        self.revision += 1;
        self.current = Some(dialog);
    }

    pub(super) fn close(&mut self) {
        self.take();
    }

    pub(super) fn take(&mut self) -> Option<Dialog> {
        self.revision += 1;
        self.current.take()
    }
}

pub(super) enum Dialog {
    Mode,
    Slots,
    Services,
    StartPage,
    Slot(Option<String>, Entity<InputState>, bool),
    OfficialImport(official::import::Draft),
    Checkin(checkin::Action),
    Colors([Entity<InputState>; 4]),
    Acquire(Option<PathBuf>),
    Release(library::Release),
    Plugins(Plugins),
    PluginSummary,
    ClientInfo,
    Bridge(bool),
    Stop {
        service: Service,
        restart_with: Option<String>,
    },
    Update(String, Value),
}

impl Desktop {
    pub(super) fn preferences(&mut self, prefs: Preferences, cx: &mut Context<Self>) {
        match save(&self.repo, "desktop.json", &prefs) {
            Ok(()) => {
                let language_changed = self.prefs.locale != prefs.locale;
                self.prefs = prefs;
                self.dialog.close();
                if language_changed {
                    i18n::apply(self.prefs.locale);
                    cx.emit(LocaleChanged);
                    cx.refresh_windows();
                }
            }
            Err(e) => self.notice(tr_format!("无法保存设置 · {}", "Could not save preferences · {}", error_text(&e)), true, cx),
        }
    }

    pub(super) fn appearance(&mut self, theme: Appearance, cx: &mut Context<Self>) {
        if let Err(e) = save(&self.repo, "appearance.json", &theme) {
            return self.notice(tr_format!("无法保存主题 · {}", "Could not save theme · {}", error_text(&e)), true, cx);
        }
        self.theme = theme;
        theme.apply(cx);
        self.dialog.close();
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
                            .child(bold(tr(title), if compact { 14. } else { 17. }, p.text))
                            .when(matches!(theme, Appearance::Custom(_)), |d| {
                                d.child(icon("edit", 17., p.text))
                            }),
                    );
                click(title, preview, cx, move |a, w, c| match theme {
                    Appearance::Custom(v) => {
                        let fields = [v.background, v.panel, v.text, v.accent].map(|rgb| {
                            c.new(|c| InputState::new(w, c).default_value(format!("#{rgb:06X}")))
                        });
                        a.dialog.show(Dialog::Colors(fields));
                    }
                    _ => a.appearance(theme, c),
                })
            }));
        let reset = click(
            "reset",
            secondary("refresh", tr("恢复默认"), p),
            cx,
            |a, _, c| {
                a.preferences(Preferences::default(), c);
                a.appearance(Appearance::default(), c);
            },
        );
        let start = self.prefs.start.title();
        let languages = [(Locale::ZhCn, "简体中文"), (Locale::EnUs, "English")];
        let choices = row().gap(px(6.)).children(languages.map(|(locale, name)| {
            let selected = self.prefs.locale == locale;
            let choice = if selected {
                primary("check", name, p)
            } else {
                secondary("", name, p)
            };
            click(locale.tag(), choice, cx, move |app, _, cx| {
                if !selected {
                    app.preferences(Preferences { locale, ..app.prefs.clone() }, cx);
                }
            })
        }));
        col()
            .flex_shrink_0()
            .child(heading(Page::Settings.title(), p).child(reset))
            .child(panel(p).child(line("globe", tr("界面语言"), false, p).child(choices)))
            .child(section(tr("外观主题"), p).h(px(46.)).pt_0())
            .child(panel(p).child(previews))
            .child(section(tr("启动与窗口"), p))
            .child(
                panel(p)
                    .child(click(
                        "default-page",
                        line("home", tr("默认页面"), false, p).child(
                            secondary("", start, p)
                                .gap(px(18.))
                                .child(icon("down", 17., p.accent)),
                        ),
                        cx,
                        |a, _, _| a.dialog.show(Dialog::StartPage),
                    ))
                    .child(click(
                        "minimize-on-launch",
                        line("minus", tr("启动游戏后最小化"), true, p)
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
            .child(section(tr("关于"), p))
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
                            primary("", tr("检查更新"), p),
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
                .placeholder(tr("输入存档名称"))
                .default_value(name)
        });
        input.update(cx, |s, c| s.focus(w, c));
        self.dialog
            .show(Dialog::Slot(slot.map(|s| s.id.clone()), input, false));
    }

    fn confirm(&mut self, w: &mut Window, c: &mut Context<Self>) {
        match self.dialog.current.as_ref() {
            Some(Dialog::Checkin(action)) => self.checkin_confirm(action.clone(), w, c),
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
                    return self.notice(tr("请使用六位十六进制颜色值"), true, c);
                };
                let custom = CustomColors {
                    background,
                    panel,
                    text,
                    accent,
                };
                if !custom.valid() {
                    return self.notice(tr("文字与背景、面板的对比度需达到 4.5"), true, c);
                }
                self.appearance(Appearance::Custom(custom), c);
            }
            Some(Dialog::Acquire(Some(schemas))) => self.acquire(schemas.clone(), w, c),
            Some(Dialog::Release(r)) => self.verify(r.id.clone(), w, c),
            Some(Dialog::ClientInfo | Dialog::PluginSummary) => {
                let plugins = matches!(self.dialog.current, Some(Dialog::PluginSummary));
                self.dialog.close();
                self.inspect_client(Inspection::BuildBridge { plugins }, w, c);
            }
            Some(Dialog::Bridge(update)) => {
                let op = if *update { "update" } else { "install" };
                let dir = self.client.path.clone();
                self.dialog.close();
                self.run(
                    tr("正在处理客户端桥…"),
                    move |repo| {
                        job(repo, "client-bridge", &["-GameDir", &dir, "-Action", op])?;
                        Ok(())
                    },
                    |a, _, w, c| a.refresh(w, c),
                    w,
                    c,
                );
            }
            Some(Dialog::Stop {
                service,
                restart_with,
            }) => {
                let service = service.clone();
                let restart_with = restart_with.clone();
                self.dialog.close();
                self.run(
                    if restart_with.is_some() {
                        tr("正在重启服务…")
                    } else {
                        tr("正在保存并停止服务…")
                    },
                    move |repo| {
                        if let Some(target) = restart_with {
                            service.restart(repo, &target).map(Some)
                        } else {
                            service.stop()?;
                            Ok(None)
                        }
                    },
                    |a, running, _, c| a.service_changed(running, c),
                    w,
                    c,
                );
            }
            Some(Dialog::Update(path, info)) => {
                let path = path.clone();
                let sha = info["sha256"].as_str().unwrap_or_default().to_owned();
                self.dialog.close();
                self.run(
                    tr("正在准备更新…"),
                    move |repo| {
                        job(
                            repo,
                            "desktop-update",
                            &["-Action", "queue", "-Archive", &path, "-ExpectedSha", &sha],
                        )
                    },
                    |a, v, _, c| a.notice(tr(v["message"].as_str().unwrap_or("已安排更新")), false, c),
                    w,
                    c,
                );
            }
            _ => {}
        }
    }

    fn modal_content(&self, dialog: &Dialog, cx: &Context<Self>) -> Modal {
        match dialog {
            Dialog::Mode => Modal::new(tr("选择服务器"), self.mode_picker(cx)),
            Dialog::StartPage => Modal::new(tr("默认页面"), self.start_page_picker(cx)),
            Dialog::Services => Modal::new(tr("切换服务实例"), self.service_picker(cx)),
            Dialog::Slots => Modal::new(tr("选择存档"), self.slot_picker(cx)),
            Dialog::Slot(id, input, maxed) => {
                let title = if id.is_some() {
                    tr("重命名存档")
                } else {
                    tr("新建存档")
                };
                Modal::new(title, self.slot_editor(id.is_none(), input, *maxed, cx)).submit(tr("保存"))
            }
            Dialog::OfficialImport(draft) => Modal::new(
                tr("官服只读导入"),
                dialog_body().child(self.official_import_body(draft, cx)),
            ),
            Dialog::Checkin(action) => {
                let (title, body, submit) = action.confirmation(self.theme.palette());
                Modal::new(title, body).submit(submit)
            }
            Dialog::Colors(inputs) => {
                Modal::new(tr("自定义主题"), self.color_editor(inputs)).submit(tr("应用主题"))
            }
            Dialog::Acquire(schemas) => self.acquire_dialog(schemas.as_deref(), cx),
            Dialog::Release(r) => self.release_dialog(r, cx),
            Dialog::ClientInfo => Modal::new(tr("客户端检测结果"), self.client_details()),
            Dialog::PluginSummary => Modal::new(tr("插件配置 · 只读"), self.plugin_summary()),
            Dialog::Plugins(info) => Modal::new(tr("插件管理"), self.plugin_editor(info, cx)),
            Dialog::Bridge(update) => {
                let body = dialog_body()
                    .child(tr("请先退出游戏。确认后将更改以下游戏目录的客户端桥。"))
                    .child(self.client.path.clone());

                Modal::new(tr("客户端桥"), body).submit(if *update { tr("更新") } else { tr("安装") })
            }
            Dialog::Stop {
                service,
                restart_with,
            } => self.stop_dialog(service, restart_with.as_deref()),
            Dialog::Update(_, info) => {
                let body = dialog_body()
                    .child(format!("{}  →  {}", info["oldVersion"], info["newVersion"]))
                    .child(format!("SHA-256    {}", info["sha256"]));

                Modal::new(tr("更新包校验通过"), body).submit(tr("安排更新"))
            }
        }
    }

    pub(super) fn modal(&self, dialog: &Dialog, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let Modal {
            title,
            body,
            mut submit,
        } = self.modal_content(dialog, cx);
        let mut content = modal_panel(440., p).child(
            row()
                .justify_between()
                .child(bold(title, 22., p.text).min_w_0().whitespace_normal())
                .child(click("dismiss", ghost("x", "", p.muted), cx, |a, _, _| {
                    a.dialog.close();
                })),
        );
        if matches!(dialog, Dialog::ClientInfo | Dialog::PluginSummary) {
            content = self.component_notice(content, &mut submit);
        }
        let actions = submit.map(|text| {
            modal_actions()
                .child(click("cancel", secondary("", tr("取消"), p), cx, |a, _, _| a.dialog.close()))
                .child(click("confirm", primary("", text, p), cx, Self::confirm))
        });
        modal_overlay(34., content, "dialog-body", body, actions)
    }
}
