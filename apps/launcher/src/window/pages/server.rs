use super::*;

impl Desktop {
    pub(in super::super) fn server_page(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let s = self.service.as_ref();
        let mut head = heading(Page::Server.title(), p);
        let mut hero = banner(&self.art.server, 190., compact);
        let mut actions = row().absolute().bottom(px(13.)).right(px(14.)).gap(px(10.));
        if let Some(s) = s {
            head = head.child(click(
                "console",
                primary("grid", tr("打开控制台"), p),
                cx,
                Self::open_console,
            ));
            hero = hero.child(summary(
                tr("运行中"),
                rgb(0x8cefc7).into(),
                tr("本地服务"),
                tr_format!("进程 ID    {}", "Process ID    {}", s.pid),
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
                        button(key, tr(name), rgb(0x151125).into(), color)
                            .border_1()
                            .border_color(white().opacity(0.45)),
                        cx,
                        move |a, _, _| {
                            a.dialog.show(Dialog::Stop {
                                restart_with: restart.then(|| service.restart_target(&a.library)),
                                service: service.clone(),
                            });
                        },
                    ));
                }
                if let Some(target) = s.selected_restart_target(&self.library) {
                    let target = target.to_owned();
                    let service = s.clone();
                    actions = actions.child(click(
                        "apply-selected-release",
                        button(
                            "refresh",
                            tr("应用所选资源并重启"),
                            rgb(0x151125).into(),
                            white(),
                        ),
                        cx,
                        move |a, _, _| {
                            a.dialog.show(Dialog::Stop {
                                service: service.clone(),
                                restart_with: Some(target.clone()),
                            })
                        },
                    ));
                }
            } else {
                actions = actions.child(button("shield", tr("仅查看"), rgb(0x151125).into(), white()));
            }
        } else {
            head = head.child(click(
                "detect-service",
                secondary("refresh", tr("刷新状态"), p),
                cx,
                Self::refresh,
            ));
            hero = hero.child(summary(
                tr("未发现本地服务"),
                white(),
                tr("本地服务"),
                tr("启动后关闭桌面窗口仍可继续运行"),
                compact,
            ));
            actions = actions.child(click(
                "start",
                primary("play", tr("启动服务"), p),
                cx,
                |a, w, c| a.start(false, w, c),
            ));
        }
        let mut connections = panel(p);
        for (key, name, port, border) in [
            (
                "globe",
                "游戏地址",
                s.map_or(service::DEFAULT_GAME_PORT, |s| s.game),
                false,
            ),
            (
                "shield",
                "管理地址",
                s.map_or(service::DEFAULT_MANAGE_PORT, |s| s.manage),
                true,
            ),
        ] {
            let addr = format!("127.0.0.1:{port}");
            connections = connections.child(click(
                name,
                line(key, tr(name), border, p).child(detail(addr.clone(), "copy", p)),
                cx,
                move |a, _, c| {
                    c.write_to_clipboard(ClipboardItem::new_string(addr.clone()));
                    a.notice(tr("地址已复制"), false, c);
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
                section(tr("连接信息"), p).child(
                    row()
                        .gap(px(12.))
                        .when(self.services.len() > 1, |d| {
                            d.child(click(
                                "instances",
                                ghost("server", tr("切换实例"), p.accent),
                                cx,
                                |a, _, _| a.dialog.show(Dialog::Services),
                            ))
                        })
                        .child(click(
                            "logs",
                            ghost("terminal", tr("查看日志"), p.accent)
                                .child(icon("right", 18., p.accent)),
                            cx,
                            |a, _, c| a.go(Page::Logs, c),
                        )),
                ),
            )
            .child(connections)
            .child(section(tr("运行配置"), p))
            .child(
                panel(p)
                    .child(click(
                        "server-save",
                        line("archive", tr("当前存档"), false, p).child(detail(
                            slot.map_or(tr("未选择"), |v| &v.name).to_owned(),
                            "right",
                            p,
                        )),
                        cx,
                        |a, _, c| a.go(Page::Saves, c),
                    ))
                    .child(click(
                        "server-res",
                        line("layers", Page::Resources.title(), true, p).child(detail(
                            release
                                .map(|v| resource_date(&v.version))
                                .unwrap_or_else(|| tr("未选择").into()),
                            "right",
                            p,
                        )),
                        cx,
                        |a, _, c| a.go(Page::Resources, c),
                    )),
            )
    }
}
