use super::*;

pub(super) fn field(
    placeholder: &'static str,
    w: &mut Window,
    cx: &mut Context<Console>,
) -> Entity<InputState> {
    cx.new(|cx| InputState::new(w, cx).placeholder(placeholder))
}

pub(super) fn command(
    id: impl Into<ElementId>,
    key: &'static str,
    text: &'static str,
    filled: bool,
    p: Palette,
    cx: &Context<Console>,
    action: impl Fn(&mut Console, &mut Window, &mut Context<Console>) + 'static,
) -> Stateful<Div> {
    let (bg, fg) = if filled {
        (p.primary, p.on_primary)
    } else {
        (p.surface, p.accent)
    };
    click(
        id,
        row()
            .h(px(35.))
            .px(px(12.))
            .rounded(px(9.))
            .gap(px(7.))
            .bg(bg)
            .justify_center()
            .when(!key.is_empty(), |d| d.child(icon(key, 16., fg)))
            .when(!text.is_empty(), |d| d.child(bold(text, 13., fg))),
        cx,
        action,
    )
}

pub(super) fn card(title: impl Into<SharedString>, p: Palette) -> Div {
    panel(p).overflow_hidden().child(
        row()
            .h(px(50.))
            .px(px(17.))
            .flex_shrink_0()
            .child(bold(title, 16., p.text)),
    )
}

pub(super) fn pairs(rows: impl IntoIterator<Item = (String, String)>, p: Palette) -> Div {
    col()
        .px(px(17.))
        .pb(px(6.))
        .children(rows.into_iter().enumerate().map(|(i, (key, value))| {
            row()
                .min_h(px(42.))
                .py(px(8.))
                .gap(px(10.))
                .justify_between()
                .when(i > 0, |d| {
                    d.border_t_1().border_color(p.border.opacity(0.18))
                })
                .child(label(key, 13., p.muted).flex_shrink_0())
                .child(div().min_w_0().text_right().text_size(px(13.)).child(value))
        }))
}

pub(super) fn empty(text: impl Into<SharedString>, p: Palette) -> Div {
    row()
        .justify_center()
        .p(px(25.))
        .text_size(px(14.))
        .text_color(p.muted)
        .child(text.into())
}

pub(super) fn code_block(text: String, p: Palette) -> Div {
    div()
        .rounded(px(10.))
        .w_full()
        .min_w_0()
        .p(px(14.))
        .bg(p.surface.opacity(0.68))
        .text_color(p.accent)
        .text_size(px(13.))
        .font_family("Cascadia Mono")
        .line_height(relative(1.55))
        .child(text)
}

pub(super) fn purple_banner() -> Div {
    col().relative().overflow_hidden().bg(linear_gradient(
        110.,
        linear_color_stop(rgb(0x241f41), 0.),
        linear_color_stop(rgb(0x6352a5), 1.),
    ))
}

fn brand(fg: Hsla, accent: Hsla, sub: Hsla) -> Div {
    row().gap(px(9.)).child(icon("brand", 29., accent)).child(
        col()
            .child(
                bold("DoctorateNext", 16., fg)
                    .font_family("Segoe UI")
                    .font_weight(FontWeight::BOLD),
            )
            .child(label("管理控制台", 12., sub)),
    )
}

impl Console {
    fn login_page(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut form = col()
            .w(px(312.))
            .gap(px(17.))
            .child(tile("shield", 42., p))
            .child(bold("登录控制台", 26., p.text))
            .child(label(
                format!("管理端口    127.0.0.1:{}", self.service.manage),
                14.,
                p.muted,
            ))
            .child(
                col()
                    .gap(px(7.))
                    .child(label("管理令牌", 14., p.text))
                    .child(Input::new(&self.token)),
            )
            .child(click(
                "login",
                primary("", "登录控制台", p).h(px(43.)),
                cx,
                Self::login_with_token,
            ));
        if self.service.managed() {
            form = form.child(click(
                "local-login",
                ghost("server", "使用本机托管凭据登录", p.accent),
                cx,
                |a, w, c| a.login(None, w, c),
            ));
        }
        row()
            .size_full()
            .bg(p.panel)
            .when(!compact, |d| {
                d.child(
                    purple_banner()
                        .w(relative(0.5))
                        .h_full()
                        .justify_between()
                        .py(px(32.))
                        .child(div().pl(px(30.)).child(brand(
                            white(),
                            rgb(0xd4b9ff).into(),
                            rgb(0xddd4fa).into(),
                        )))
                        .child(
                            img(self.art.clone())
                                .w_full()
                                .h(px(220.))
                                .object_fit(ObjectFit::Contain),
                        )
                        .child(
                            label("DoctorateNext　/　服务端管理", 13., rgb(0xddd4fa).into())
                                .pl(px(30.)),
                        ),
                )
            })
            .child(row().flex_1().h_full().justify_center().child(form))
    }

    fn toggle_theme(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let theme = if self.theme.is_light() {
            Appearance::DeepSea
        } else {
            Appearance::Daylight
        };
        if let Some(launcher) = self.launcher.upgrade() {
            launcher.update(cx, |d, c| {
                d.appearance(theme, c);
                c.notify();
            });
        } else {
            self.theme = theme;
            theme.apply(cx);
            cx.refresh_windows();
        }
    }

    fn sidebar(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let item = |key: &'static str, name: &'static str, active: bool| {
            let color = if active { p.accent } else { p.text };
            row()
                .w_full()
                .h(px(44.))
                .gap(px(12.))
                .px(px(if narrow { 9. } else { 14. }))
                .rounded(px(10.))
                .when(active, |d| d.bg(p.selected))
                .child(icon(key, 19., color))
                .when(!narrow, |d| d.child(bold(name, 14., color)))
                .when(!narrow && active, |d| {
                    d.child(div().flex_1())
                        .child(div().w(px(4.)).h(px(15.)).rounded_full().bg(p.accent))
                })
        };
        let (theme_icon, theme_name) = if self.theme.is_light() {
            ("moon", "深色模式")
        } else {
            ("sun", "浅色模式")
        };
        col()
            .w(px(if narrow { 62. } else { 181. }))
            .h_full()
            .flex_shrink_0()
            .p(px(12.))
            .gap(px(5.))
            .border_r_1()
            .border_color(p.border.opacity(0.23))
            .child(row().h(px(70.)).justify_center().when_else(
                narrow,
                |d| d.child(icon("brand", 28., p.primary)),
                |d| d.child(brand(p.text, p.primary, p.muted)),
            ))
            .children(SECTIONS.into_iter().map(|(page, key, name)| {
                click(
                    name,
                    item(key, name, self.section == page),
                    cx,
                    move |a, w, c| a.navigate(page, w, c),
                )
            }))
            .child(div().flex_1())
            .child(div().h(px(1.)).bg(p.border.opacity(0.23)).mb(px(6.)))
            .child(click(
                "theme",
                item(theme_icon, theme_name, false),
                cx,
                Self::toggle_theme,
            ))
            .child(click(
                "logout",
                item("exit", "退出登录", false),
                cx,
                Self::logout,
            ))
    }

    fn workspace(&self, width: f32, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let narrow = width < 910.;
        let compact = width < 800.;
        let margin = ((width - if narrow { 62. } else { 181. } - 1190.) / 2.).max(if compact {
            13.
        } else {
            23.
        });
        let heading = row()
            .h(px(42.))
            .flex_shrink_0()
            .gap(px(14.))
            .child(
                bold(SECTIONS[self.section as usize].2, 26., p.text).font_weight(FontWeight::BOLD),
            )
            .child(div().flex_1())
            .when(self.section == Section::Overview && !compact, |d| {
                d.child(label(
                    format!("更新于 {}  ·  每 10 秒刷新", self.updated),
                    12.,
                    p.muted,
                ))
            })
            .when(self.readonly() && self.section != Section::Overview, |d| {
                d.child(label("只读模式", 13., p.warning))
            })
            .child(command(
                "refresh",
                "refresh",
                "刷新",
                false,
                p,
                cx,
                Self::refresh,
            ));
        let content = match self.section {
            Section::Overview => self.overview_page(compact, cx),
            Section::Players => self.players_page(compact, cx),
            Section::Catalog => self.catalog_page(compact, cx),
            Section::System => self.system_page(compact, cx),
            Section::Capture => self.capture_page(compact, cx),
        };
        row().size_full().child(self.sidebar(narrow, cx)).child(
            col()
                .flex_1()
                .min_w_0()
                .h_full()
                .px(px(margin))
                .py(px(18.))
                .gap(px(16.))
                .child(heading)
                .child(content)
                .id(("console-page", self.section as usize))
                .overflow_y_scroll(),
        )
    }

    fn modal(&self, dialog: &Confirmation, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        row()
            .absolute()
            .inset_0()
            .justify_center()
            .bg(black().opacity(0.56))
            .occlude()
            .child(
                panel(p)
                    .w(px(462.))
                    .max_h(relative(0.86))
                    .shadow_xl()
                    .p(px(21.))
                    .gap(px(16.))
                    .child(bold(dialog.title.clone(), 21., p.text))
                    .child(
                        div()
                            .id("confirmation-detail")
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(dialog.detail.clone()),
                    )
                    .child(
                        row()
                            .justify_end()
                            .flex_shrink_0()
                            .gap(px(10.))
                            .child(command("cancel", "", "取消", false, p, cx, |a, _, _| {
                                a.confirmation = None
                            }))
                            .child(command(
                                "submit",
                                "",
                                dialog.submit,
                                true,
                                p,
                                cx,
                                |app, w, c| {
                                    if let Some(dialog) = app.confirmation.take() {
                                        (dialog.action)(app, w, c);
                                    }
                                },
                            )),
                    ),
            )
    }
}

impl Render for Console {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.theme.palette();
        let width = f32::from(w.viewport_size().width);
        let mut body = col()
            .relative()
            .flex_1()
            .min_h_0()
            .child(if self.session.is_some() {
                self.workspace(width, cx)
            } else {
                self.login_page(width < 800., cx)
            });
        if let Some(dialog) = &self.confirmation {
            body = body.child(self.modal(dialog, cx));
        }
        if self.busy && !self.progress.is_empty() {
            body = body.child(div().absolute().inset_0().occlude());
        }
        let message = if self.progress.is_empty() {
            self.feedback
                .as_ref()
                .map(|(msg, error)| (msg.as_str(), *error))
        } else {
            Some((self.progress, false))
        };
        if let Some((message, error)) = message {
            let color = if error { p.danger } else { p.accent };
            body = body.child(
                row()
                    .absolute()
                    .bottom(px(18.))
                    .left(px(30.))
                    .right(px(30.))
                    .justify_center()
                    .child(click(
                        "notice",
                        row()
                            .max_w_full()
                            .px(px(16.))
                            .py(px(10.))
                            .rounded(px(11.))
                            .shadow_lg()
                            .bg(p.panel)
                            .border_1()
                            .border_color(color.opacity(0.5))
                            .text_color(color)
                            .child(message.to_owned()),
                        cx,
                        |a, _, _| a.feedback = None,
                    )),
            );
        }
        col()
            .size_full()
            .bg(p.background)
            .text_color(p.text)
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .line_height(relative(1.4))
            .on_key_down(cx.listener(|app, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" && app.confirmation.take().is_some() {
                    cx.notify()
                }
            }))
            .child(
                TitleBar::new()
                    .bg(p.background)
                    .border_color(p.border.opacity(0.22))
                    .child(
                        row()
                            .pl(px(6.))
                            .gap(px(9.))
                            .child(icon("brand", 19., p.primary))
                            .child(bold(
                                format!(
                                    "DoctorateNext  ·  管理控制台    127.0.0.1:{}",
                                    self.service.manage
                                ),
                                13.,
                                p.muted,
                            )),
                    ),
            )
            .child(body)
    }
}
