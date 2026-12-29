use super::*;

fn option(name: String, active: bool, p: Palette) -> Div {
    row()
        .justify_between()
        .rounded(px(9.))
        .px(px(14.))
        .h(px(41.))
        .bg(if active { p.selected } else { p.surface })
        .child(bold(name, 16., p.text).truncate())
        .when(active, |d| d.child(icon("check", 19., p.accent)))
}

impl Desktop {
    pub(super) fn mode_picker(&self, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut body = dialog_body();
        for (name, official) in [("本地服", false), ("官服", true)] {
            body = body.child(click(
                name,
                option(tr(name).into(), self.official == official, p),
                cx,
                move |a, _, _| {
                    a.official = official;
                    a.dialog.close();
                },
            ));
        }

        body
    }

    pub(super) fn start_page_picker(&self, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut body = dialog_body();
        for &(page, key) in Page::MENU {
            let name = page.title();
            body = body.child(click(
                key,
                option(name.into(), self.prefs.start == page, p),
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

        body
    }

    pub(super) fn service_picker(&self, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut body = dialog_body();
        for s in &self.services {
            let item = s.clone();
            body = body.child(click(
                ("instance", s.pid as usize),
                option(
                    format!("127.0.0.1:{}    PID {}", s.game, s.pid),
                    self.service.as_ref().is_some_and(|v| v.pid == s.pid),
                    p,
                ),
                cx,
                move |a, _, _| {
                    a.switch_service(Some(item.clone()));
                    a.dialog.close();
                },
            ));
        }

        body
    }

    pub(super) fn slot_picker(&self, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let mut body = dialog_body();
        for (i, slot) in self.library.slots.iter().enumerate() {
            let id = slot.id.clone();
            body = body.child(click(
                ("quick-slot", i),
                option(
                    slot.name.clone(),
                    Some(&id) == self.library.selected_slot.as_ref(),
                    p,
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
            ghost("archive", tr("存档管理"), p.accent),
            cx,
            |a, _, c| a.go(Page::Saves, c),
        ));

        body
    }

    pub(super) fn slot_editor(
        &self,
        creating: bool,
        input: &Entity<InputState>,
        maxed: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let mut body = dialog_body().child(Input::new(input));
        if creating {
            body = body.child(click(
                "template",
                row()
                    .justify_between()
                    .py(px(6.))
                    .child(label(tr("满配测试档"), 16., p.text))
                    .child(toggle(maxed, p)),
                cx,
                |a, _, _| {
                    if let Some(Dialog::Slot(_, _, maxed)) = &mut a.dialog.current {
                        *maxed = !*maxed;
                    }
                },
            ));
        }

        body
    }

    pub(super) fn color_editor(&self, inputs: &[Entity<InputState>; 4]) -> Div {
        let p = self.theme.palette();
        let mut body = dialog_body();
        for (name, input) in [tr("背景"), tr("面板"), tr("文字"), tr("强调色")].into_iter().zip(inputs) {
            body = body.child(
                row()
                    .gap(px(12.))
                    .child(label(name, 15., p.text).w(px(96.)))
                    .child(div().flex_1().child(Input::new(input))),
            );
        }

        body
    }
}
