use super::*;

pub(super) struct NumberField {
    key: &'static str,
    title: &'static str,
    min: i64,
    max: i64,
}

impl NumberField {
    pub(super) fn new(key: &'static str, title: &'static str, min: i64, max: i64) -> Self {
        Self {
            key,
            title,
            min,
            max,
        }
    }

    pub(super) fn row(
        self,
        raw: &Value,
        view: &Stronghold,
        enabled: bool,
        p: Palette,
        cx: &Context<Console>,
    ) -> Div {
        let key = self.key;
        let mut line = row()
            .min_h(px(35.))
            .gap(px(10.))
            .child(label(self.title, 14., p.muted));
        let Some(expected) = raw.as_i64() else {
            return line.child(label("—", 14., p.muted));
        };
        line = line.child(bold(expected.to_string(), 15., p.text));
        if !enabled {
            return line;
        }
        if view.draft == Draft::Number(key) {
            line.child(edit(&view.value))
                .child(command(key, "", tr("预览"), true, p, cx, move |app, _, c| {
                    self.preview(app, expected, c)
                }))
                .child(command(
                    "cancel-number",
                    "",
                    tr("取消"),
                    false,
                    p,
                    cx,
                    |app, _, _| {
                        if let Some(view) = &mut app.players.stronghold {
                            view.draft = Draft::None;
                        }
                    },
                ))
        } else {
            line.child(div().flex_1()).child(command(
                key,
                "edit",
                tr("修改"),
                false,
                p,
                cx,
                move |app, w, c| {
                    if let Some(view) = &mut app.players.stronghold {
                        view.draft = Draft::Number(key);
                        view.value
                            .update(c, |state, cx| state.set_value(expected.to_string(), w, cx));
                    }
                },
            ))
        }
    }

    fn preview(&self, app: &mut Console, expected: i64, c: &mut Context<Console>) {
        let Self {
            key,
            title,
            min,
            max,
        } = *self;
        let Some(view) = &app.players.stronghold else {
            return;
        };
        let Some(value) = view
            .value
            .read(c)
            .value()
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|n| (min..=max).contains(n))
        else {
            return app.notice(tr_format!("{title}须为 {min} 至 {max} 的整数", "{title} must be an integer from {min} to {max}"), true, c);
        };
        if value == expected {
            return app.notice(tr("数值没有变化"), false, c);
        }
        app.preview_stronghold(
            key,
            expected,
            value,
            &format!("{title}　{expected} → {value}"),
        );
    }
}
