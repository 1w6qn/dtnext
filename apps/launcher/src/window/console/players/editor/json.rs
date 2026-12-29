use super::*;

pub(super) struct JsonEditor {
    path: String,
    location: Entity<InputState>,
    text: Option<Entity<InputState>>,
}

impl JsonEditor {
    pub(super) fn new(path: &str, node: &Value, w: &mut Window, cx: &mut Context<Console>) -> Self {
        let location = cx.new(|c| {
            InputState::new(w, c)
                .placeholder("留空编辑整个分区，或输入路径，如 /chars/1")
                .default_value(path.to_owned())
        });
        let source = serde_json::to_string_pretty(node).expect("JSON value");
        let text = (source.len() <= 512 * 1024 || !(node.is_object() || node.is_array()))
            .then(|| Self::input(source, w, cx));
        Self {
            path: path.to_owned(),
            location,
            text,
        }
    }

    fn input(source: String, w: &mut Window, cx: &mut Context<Console>) -> Entity<InputState> {
        cx.new(|c| {
            InputState::new(w, c)
                .code_editor("json")
                .soft_wrap(false)
                .default_value(source)
        })
    }

    pub(super) fn apply(&self, value: &mut Value, cx: &Context<Console>) -> Result<()> {
        if let Some(text) = &self.text {
            let node = value
                .pointer_mut(&self.path)
                .context("原 JSON 路径已失效")?;
            *node = serde_json::from_str(&text.read(cx).value()).context("JSON 格式错误")?;
        }
        Ok(())
    }

    pub(super) fn render(&self, value: &Value, p: Palette, cx: &Context<Console>) -> Div {
        let mut layout = col().gap(px(12.)).min_w_0().child(
            row()
                .gap(px(8.))
                .child(bold("JSON 路径", 14., p.text))
                .child(edit(&self.location))
                .child(command(
                    "open-path",
                    "",
                    "定位",
                    false,
                    p,
                    cx,
                    |a, w, c| a.open_path(None, w, c),
                ))
                .when(!self.path.is_empty(), |d| {
                    d.child(command(
                        "root-path",
                        "",
                        "根目录",
                        false,
                        p,
                        cx,
                        |a, w, c| a.open_path(Some(String::new()), w, c),
                    ))
                }),
        );
        let title = if self.path.is_empty() {
            "整个分区".to_owned()
        } else {
            self.path.clone()
        };
        layout = layout.child(
            row()
                .gap(px(8.))
                .child(label(title, 13., p.accent).flex_1().truncate())
                .child(label("切换路径时保留修改", 13., p.muted)),
        );
        if let Some(text) = &self.text {
            return layout.child(Input::new(text).h(px(362.)));
        }
        let node = value.pointer(&self.path).expect("opened JSON path");
        let keys: Vec<_> = match node {
            Value::Object(map) => map.keys().take(24).cloned().collect(),
            Value::Array(array) => (0..array.len().min(24)).map(|i| i.to_string()).collect(),
            _ => Vec::new(),
        };
        layout
            .child(
                div().text_size(px(14.)).text_color(p.muted).child(
                    "此处数据量较大。可选择前 24 个子项中的一个，或输入完整路径定位其他字段。",
                ),
            )
            .child(
                row()
                    .flex_wrap()
                    .gap(px(7.))
                    .children(keys.into_iter().enumerate().map(|(i, key)| {
                        let path = preview::child_path(&self.path, &key);
                        click(
                            ("json-child", i),
                            bold(key, 13., p.accent)
                                .max_w(px(240.))
                                .truncate()
                                .bg(p.surface)
                                .rounded(px(7.))
                                .px(px(10.))
                                .py(px(7.)),
                            cx,
                            move |a, w, c| a.open_path(Some(path.clone()), w, c),
                        )
                    })),
            )
            .child(command(
                "load-all",
                "edit",
                "加载全部 JSON",
                false,
                p,
                cx,
                |a, w, c| {
                    if let Some(e) = &mut a.players.editor
                        && let Some(json) = &mut e.json
                    {
                        let node = e.value.pointer(&json.path).expect("opened JSON path");
                        json.text = Some(Self::input(
                            serde_json::to_string_pretty(node).expect("JSON value"),
                            w,
                            c,
                        ));
                    }
                },
            ))
    }
}

impl Console {
    fn open_path(&mut self, path: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.players.editor else {
            return;
        };
        let Some(json) = &editor.json else { return };
        let path = path.unwrap_or_else(|| json.location.read(cx).value().to_string());
        let value = match editor.candidate(cx) {
            Ok(value) => value,
            Err(err) => return self.notice(format!("{err:#}"), true, cx),
        };
        let Some(node) = value.pointer(&path) else {
            return self.notice("找不到该路径。请从分区根目录开始，例如 /chars/1", true, cx);
        };
        editor.json = Some(JsonEditor::new(&path, node, w, cx));
        editor.value = value;
    }
}
