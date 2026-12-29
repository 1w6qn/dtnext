use super::*;

impl Desktop {
    fn import_channel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.run(
            tr("正在导入客户端公开动态及公共贴图…"),
            crate::service::import_channel,
            |app, count, _, c| {
                app.notice(tr_format!("已导入 {count} 条公开动态", "Public posts imported: {count}"), false, c);
            },
            w,
            cx,
        );
    }

    pub(in super::super) fn resources(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let current = self.release();
        let mut hero = banner(&self.art.resources, 190., compact);
        if let Some(r) = current {
            let id = r.id.clone();
            hero = hero
                .child(summary(
                    tr("当前资源"),
                    rgb(0x87f1c4).into(),
                    resource_date(&r.version),
                    tr_format!("客户端 {}", "Client {}", r.client),
                    compact,
                ))
                .child(click(
                    "verify",
                    button("shield", tr("校验资源"), rgb(0x171429).into(), white())
                        .absolute()
                        .right(px(15.))
                        .bottom(px(15.)),
                    cx,
                    move |a, w, c| a.verify(id.clone(), w, c),
                ));
        } else {
            hero = hero.child(summary(
                tr("当前资源"),
                white(),
                tr("尚未选择资源"),
                tr("从本机客户端获取，或导入已有的资源包"),
                compact,
            ));
        }
        let mut list = panel(p);
        let mut count = 0;
        for (i, r) in self.library.releases.iter().enumerate() {
            // Only releases with a unique, proven original-equivalent repair are hidden.
            // Keep their files and identities for existing running instances.
            if r.superseded_by.is_some() {
                continue;
            }
            let selected = Some(&r.id) == self.library.selected_release.as_ref();
            if self.history && selected {
                continue;
            }
            let mismatch = self
                .client
                .version
                .as_deref()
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
                        .child(bold(resource_date(&r.version), 21., p.text).truncate())
                        .child(label(tr_format!("客户端 {}", "Client {}", r.client), 16., p.muted)),
                );
            let id = r.id.clone();
            if mismatch {
                item = item.child(label(tr("客户端版本不符"), 15., p.warning));
            } else if selected {
                item = item.child(ghost("check", tr("已选择"), p.good));
            } else {
                item = item.child(click(
                    ("select-version", i),
                    secondary("", tr("切换版本"), p),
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
                move |a, _, _| a.dialog.show(Dialog::Release(r.clone())),
            )));
            count += 1;
        }
        if count == 0 {
            list = list.child(hint(
                if self.history {
                    tr("暂无其他本地版本")
                } else {
                    tr("本地资源库为空。点击「获取资源包」即可从游戏安装目录生成。")
                },
                p,
            ));
        }
        col()
            .flex_shrink_0()
            .child(
                heading(Page::Resources.title(), p).child(
                    row()
                        .gap(px(10.))
                        .child(click(
                            "import",
                            secondary("folder", tr("导入目录"), p),
                            cx,
                            |a, w, c| a.pick(Pick::Resources, w, c),
                        ))
                        .child(click(
                            "acquire",
                            primary("download", tr("获取资源包"), p),
                            cx,
                            |a, w, c| a.inspect_client(Inspection::Resources, w, c),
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
                    ghost("download", tr("导入动态及公开图片"), p.text),
                    cx,
                    Self::import_channel,
                ))
                .child(click(
                    "resources-dir",
                    ghost(
                        "folder",
                        if compact {
                            tr("资源目录")
                        } else {
                            tr("打开资源目录")
                        },
                        p.text,
                    ),
                    cx,
                    |a, _, c| {
                        let dir = &a.library.root;
                        if dir.is_dir() {
                            c.open_with_system(Path::new(&path_text(dir)));
                        } else {
                            a.notice(tr("首次获取或导入资源后会自动创建资源目录"), false, c);
                        }
                    },
                )),
            )
            .child(list)
    }

    pub(in super::super) fn verify(&mut self, id: String, w: &mut Window, c: &mut Context<Self>) {
        let dialog = self.dialog.revision;
        self.run(
            tr("正在校验资源文件…"),
            move |repo| library::verify(repo, &id),
            move |a, _, _, c| {
                if a.dialog.revision == dialog {
                    a.dialog.close();
                }
                a.notice(tr("资源校验通过"), false, c);
            },
            w,
            c,
        );
    }
}
