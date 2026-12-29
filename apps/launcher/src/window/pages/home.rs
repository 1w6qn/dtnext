use super::*;

impl Desktop {
    pub(in super::super) fn home(&self, w: &Window, compact: bool, cx: &Context<Self>) -> Div {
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
            status(tr("本地服务运行中"), p.good)
        } else {
            status(tr("未发现本地服务"), p.muted)
        };
        let client = self
            .client
            .version
            .as_deref()
            .map(|v| format!("Windows   {v}"))
            .unwrap_or_else(|| {
                if self.client.pending() {
                    tr("检测中…")
                } else if self.client.path.is_empty() {
                    tr("选择安装目录")
                } else {
                    tr("版本未知")
                }
                .into()
            });
        let version = if self.official {
            self.client
                .resource_version
                .as_deref()
                .map(resource_date)
                .unwrap_or_else(|| tr("未检测到").into())
        } else {
            self.release()
                .map(|r| resource_date(&r.version))
                .unwrap_or_else(|| tr("获取资源包").into())
        };
        let addr = if self.official {
            tr("官方服务器").to_owned()
        } else {
            format!(
                "127.0.0.1:{}",
                self.service
                    .as_ref()
                    .map_or(service::DEFAULT_GAME_PORT, |s| s.game)
            )
        };
        let slot = self
            .slot()
            .map_or(tr("选择存档"), |s| s.name.as_str())
            .to_owned();
        let mut hero = banner(&self.art.home, height, compact)
            .items_start()
            .gap(px(12.))
            .child(click(
                "mode",
                ghost(
                    "server",
                    if self.official { tr("官服") } else { tr("本地服") },
                    white(),
                )
                .child(icon("down", 17., white())),
                cx,
                |a, _, _| a.dialog.show(Dialog::Mode),
            ))
            .child(
                bold(tr("明日方舟"), if compact { 36. } else { 44. }, white())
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
                        a.dialog.show(Dialog::Slots)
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
                .child(bold(tr("启动游戏"), 21., p.on_primary)),
            cx,
            |a, w, c| a.start(true, w, c),
        ));
        let mut config = panel(p);
        for (i, (key, text, value, page)) in [
            ("monitor", Page::Client.title(), client, Page::Client),
            ("box", Page::Resources.title(), version, Page::Resources),
            ("server", tr("服务地址"), addr, Page::Server),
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
                .when(i > 0, |d| {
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
                heading(Page::Home.title(), p).child(row().gap(px(12.)).child(info).child(click(
                    "refresh",
                    ghost("refresh", "", p.text),
                    cx,
                    Self::refresh,
                ))),
            )
            .child(hero)
            .child(section(tr("启动配置"), p))
            .child(config)
    }
}
