use super::*;

impl Desktop {
    pub(in super::super) fn client_page(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let info = &self.client;
        let found = info.found;
        let head = if found {
            summary(
                tr("已检测到客户端"),
                rgb(0x8cefc7).into(),
                format!("Windows  {}", info.version.as_deref().unwrap_or(tr("版本未知"))),
                tr_format!(
                    "资源版本    {}", "Resources    {}",
                    info.resource_version.as_deref().unwrap_or(tr("未检测到"))
                ),
                compact,
            )
        } else {
            summary(
                "Windows",
                white(),
                if info.pending() {
                    tr("检测中…")
                } else {
                    tr("未选择客户端")
                },
                info.message
                    .as_deref()
                    .map(tr)
                    .unwrap_or(tr("正在查找游戏目录…"))
                    .to_owned(),
                compact,
            )
        };
        let path = if found {
            info.path.as_str()
        } else {
            tr("尚未指定目录")
        }
        .to_owned();
        let files = info.bridge_files();
        let install = matches!(files, BridgeFiles::Installable);
        let update = matches!(files, BridgeFiles::UpdateAvailable);
        let mut plugins = info
            .configured_plugins
            .as_ref()
            .map(|v| {
                tr_format!(
                    "已启用  {}  个插件", "Enabled plugins: {}",
                    v.iter().filter(|v| v.enabled() == Some(true)).count()
                )
            })
            .unwrap_or_else(|| tr("未读取插件配置").into());
        if info.plugin_tool_issue.is_some() {
            plugins.push_str(tr(" · 仅查看配置"));
        }
        let buttons = row()
            .gap(px(10.))
            .child(click(
                "choose",
                secondary("", tr("更改目录"), p),
                cx,
                |a, w, c| a.pick(Pick::Client, w, c),
            ))
            .when(found, |d| {
                d.child(click(
                    "open-dir",
                    secondary("external", "", p).px(px(10.)),
                    cx,
                    |a, _, c| c.open_with_system(Path::new(&a.client.path)),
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
                            .child(bold(tr("客户端桥"), 20., p.text))
                            .when(info.installed(), |d| d.child(status(tr("已安装"), p.good))),
                    )
                    .child(
                        label(
                            info.bridge_compatibility
                                .as_deref()
                                .map(tr)
                                .unwrap_or(tr("请先选择游戏安装目录"))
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
                            tr("安装桥")
                        } else if update {
                            tr("更新桥")
                        } else {
                            tr("检查更新")
                        },
                        p,
                    ),
                    cx,
                    move |a, w, c| {
                        if update || install {
                            a.dialog.show(Dialog::Bridge(update))
                        } else {
                            a.inspect_client(Inspection::Components, w, c)
                        }
                    },
                ))
                .child(click(
                    "more-bridge",
                    ghost("more", "", p.text),
                    cx,
                    |a, _, _| a.dialog.show(Dialog::ClientInfo),
                ));
        }
        col()
            .flex_shrink_0()
            .child(heading(Page::Client.title(), p).child(click(
                "inspect",
                primary("refresh", tr("重新检测"), p),
                cx,
                Self::refresh,
            )))
            .child(banner(&self.art.client, 190., compact).child(head))
            .child(section(tr("安装位置"), p))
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
            .child(section(tr("客户端组件"), p))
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
                                .child(bold(tr("插件管理"), 20., p.text))
                                .child(label(plugins, 15., p.muted).truncate()),
                        )
                        .child(icon("right", 23., p.text)),
                    cx,
                    Self::open_plugins,
                )),
            )
    }
}
