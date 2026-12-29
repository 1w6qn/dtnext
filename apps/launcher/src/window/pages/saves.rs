use super::*;

impl Desktop {
    pub(in super::super) fn saves(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut hero = banner(&self.art.saves, 190., compact).gap(px(9.));
        if let Some(s) = self.slot() {
            let slot = s.clone();
            hero = hero
                .child(status(tr("当前存档"), rgb(0x93f5ce).into()))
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
                tr("当前存档"),
                white(),
                tr("尚无存档"),
                tr("新建普通存档或满配测试档"),
                compact,
            ));
        }
        let mut list = panel(p);
        if matches!(self.backups, BackupView::Loading) {
            list = list.child(hint(tr("正在加载备份记录…"), p));
        } else if let BackupView::Records(backups) = &self.backups {
            if backups.is_empty() {
                list = list.child(hint(tr("当前存档暂无备份记录。"), p));
            }
            for (i, b) in backups.iter().enumerate() {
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
                list = list.child(hint(tr("点击「新建存档」开始。"), p));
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
                        secondary("archive", tr("创建备份"), p),
                        cx,
                        |a, w, c| a.backups(true, w, c),
                    ))
                } else {
                    let id = s.id.clone();
                    item.child(click(
                        ("switch-slot", i),
                        secondary("", tr("切换存档"), p),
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
                heading(Page::Saves.title(), p)
                    .child(click(
                        "official-login-import",
                        secondary("upload", tr("官服账号导入"), p),
                        cx,
                        Self::official_import,
                    ))
                    .child(click(
                        "new-slot",
                        primary("plus", tr("新建存档"), p),
                        cx,
                        |a, w, c| a.slot_dialog(None, w, c),
                    )),
            )
            .child(hero)
            .child(tabs(
                ["全部存档", "备份记录"],
                !matches!(self.backups, BackupView::Slots),
                p,
                cx,
                |a, second, w, c| {
                    if second {
                        a.backups(false, w, c)
                    } else {
                        a.backups = BackupView::Slots;
                    }
                },
            ))
            .child(list)
    }
}
