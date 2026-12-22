use super::*;
use gpui_component::input::InputEvent;

const PAGE_SIZE: usize = 5;

impl Section {
    pub(super) fn search(
        self,
        w: &mut Window,
        cx: &mut Context<Console>,
    ) -> Option<Entity<InputState>> {
        let placeholder = match self {
            Self::Status => return None,
            Self::Inventory => "筛选物品或输入新物品 ID",
            Self::Troop => "筛选实例 ID 或 charId",
            Self::Dungeon => "筛选关卡 ID",
        };
        let query = field(placeholder, w, cx);
        cx.subscribe(&query, |app, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(fields) = Fields::current(app)
            {
                fields.page = 0;
                cx.notify();
            }
        })
        .detach();
        Some(query)
    }

    fn entries(self, value: &Value) -> &Value {
        match self {
            Self::Troop => &value["chars"],
            Self::Dungeon => &value["stages"],
            _ => value,
        }
    }

    pub(super) fn title(self, value: &Value, id: &str) -> String {
        match self {
            Self::Troop => {
                let row = &value["chars"][id];
                let mut title = format!("#{id}　{}", string(&row["charId"]));
                let current = string(&row["currentTmpl"]);
                if !current.is_empty() && current != string(&row["charId"]) {
                    title.push_str(&format!("　当前职业 {current}"));
                }
                title
            }
            Self::Inventory if value.get(id).is_none() => {
                format!("新增物品 {id}（填写数量后生效）")
            }
            _ => id.to_owned(),
        }
    }
}

impl Fields {
    pub(super) fn current(app: &mut Console) -> Option<&mut Self> {
        app.players.editor.as_mut()?.fields.as_mut()
    }

    fn select(app: &mut Console, id: &str, w: &mut Window, cx: &mut Context<Console>) {
        let Some(editor) = app.players.editor.as_mut() else {
            return;
        };
        let Some(fields) = editor.fields.as_mut() else {
            return;
        };
        if fields.selected.as_deref() == Some(id) {
            return;
        }
        if let Err(error) = fields.apply(&mut editor.value, cx) {
            return app.notice(error.to_string(), true, cx);
        }
        fields.selected = Some(id.to_owned());
        fields.load(&fields.section.entries(&editor.value)[id], w, cx);
    }

    pub(super) fn picker(
        &self,
        value: &Value,
        query: &Entity<InputState>,
        p: Palette,
        cx: &Context<Console>,
    ) -> Div {
        let entries = self.section.entries(value);
        let text = query.read(cx).value();
        let term = text.trim().to_ascii_lowercase();
        let mut matches = Vec::new();
        for (id, row) in entries.as_object().into_iter().flatten() {
            if self.section != Section::Inventory && !row.is_object() {
                continue;
            }
            if term.is_empty()
                || id.to_ascii_lowercase().contains(&term)
                || (self.section == Section::Troop
                    && string(&row["charId"]).to_ascii_lowercase().contains(&term))
            {
                matches.push((id, row));
                if id.eq_ignore_ascii_case(&term) {
                    let last = matches.len() - 1;
                    matches.swap(0, last);
                }
            }
        }
        let mut controls = row().gap(px(6.)).child(edit(query));
        if self.section == Section::Inventory
            && !term.is_empty()
            && entries.get(text.trim()).is_none()
        {
            let id = text.trim().to_owned();
            controls = controls.child(command(
                "add-item",
                "",
                "新增此 ID",
                false,
                p,
                cx,
                move |app, w, c| Self::select(app, &id, w, c),
            ));
        }
        let pages = matches.len().div_ceil(PAGE_SIZE);
        let page = self.page.min(pages.saturating_sub(1));
        let count = if pages > 1 {
            format!("共 {} 项　{}/{} 页", matches.len(), page + 1, pages)
        } else {
            format!("共 {} 项", matches.len())
        };
        let mut footer = row()
            .gap(px(6.))
            .flex_wrap()
            .child(label(count, 13., p.muted))
            .child(label("切换时保留修改", 13., p.muted).flex_1());
        for (name, target) in [
            ("上一页", page.checked_sub(1)),
            ("下一页", (page + 1 < pages).then_some(page + 1)),
        ] {
            if let Some(target) = target {
                footer = footer.child(command(name, "", name, false, p, cx, move |app, _, _| {
                    if let Some(fields) = Self::current(app) {
                        fields.page = target;
                    }
                }));
            }
        }
        let mut list = col().gap(px(4.)).child(controls);
        for (i, (id, entry)) in matches
            .into_iter()
            .skip(page * PAGE_SIZE)
            .take(PAGE_SIZE)
            .enumerate()
        {
            let active = self.selected.as_ref() == Some(id);
            let detail = match self.section {
                Section::Inventory => format!("× {entry}"),
                Section::Troop => format!("精英 {}　Lv. {}", entry["evolvePhase"], entry["level"]),
                Section::Dungeon => {
                    let state = entry["state"]
                        .as_u64()
                        .and_then(|s| STATES.get(s as usize))
                        .copied()
                        .unwrap_or("未设置");
                    format!("{state}　通关 {} 次", entry["completeTimes"])
                }
                Section::Status => unreachable!(),
            };
            let id = id.clone();
            list = list.child(click(
                ("edit-entry", i),
                row()
                    .px(px(10.))
                    .h(px(30.))
                    .gap(px(8.))
                    .rounded(px(7.))
                    .when(active, |r| r.bg(p.selected))
                    .child(
                        label(
                            self.section.title(value, &id),
                            14.,
                            if active { p.accent } else { p.text },
                        )
                        .truncate()
                        .flex_1(),
                    )
                    .child(label(detail, 13., p.muted)),
                cx,
                move |app, w, c| Self::select(app, &id, w, c),
            ));
        }
        list.child(footer)
    }
}
