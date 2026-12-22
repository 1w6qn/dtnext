use super::*;

mod fields;
mod json_editor;
mod preview;

use fields::Fields;
use json_editor::JsonEditor;

pub(super) struct Editor {
    uid: String,
    key: String,
    guard: String,
    original: Value,
    value: Value,
    fields: Option<Fields>,
    json: Option<JsonEditor>,
}

impl Editor {
    fn new(
        uid: String,
        key: String,
        guard: String,
        value: Value,
        w: &mut Window,
        cx: &mut Context<Console>,
    ) -> Self {
        let fields = Fields::new(&key, &value, w, cx);
        let json = fields.is_none().then(|| JsonEditor::new("", &value, w, cx));
        Self {
            uid,
            key,
            guard,
            original: value.clone(),
            value,
            fields,
            json,
        }
    }

    fn candidate(&self, cx: &Context<Console>) -> Result<Value> {
        let mut value = self.value.clone();
        if let Some(json) = &self.json {
            json.apply(&mut value, cx)?;
        } else if let Some(fields) = &self.fields {
            fields.apply(&mut value, cx)?;
        }
        Ok(value)
    }

    fn changed(&self, cx: &Context<Console>) -> bool {
        !self.candidate(cx).is_ok_and(|v| v == self.original)
    }

    pub(super) fn render(&self, p: Palette, cx: &Context<Console>) -> Div {
        let mut header = row()
            .gap(px(10.))
            .flex_wrap()
            .child(tile("edit", 42., p))
            .child(
                col()
                    .flex_1()
                    .min_w(px(130.))
                    .child(bold(format!("编辑存档  ·  {}", self.key), 17., p.text).truncate())
                    .child(label(format!("UID {}", self.uid), 13., p.muted).truncate()),
            );
        if self.fields.is_some() {
            header = header.child(command(
                "switch-mode",
                "",
                if self.json.is_some() {
                    "表单编辑"
                } else {
                    "JSON 编辑"
                },
                false,
                p,
                cx,
                Console::switch_mode,
            ));
        }
        header = header
            .child(command(
                "exit-editor",
                "",
                "返回",
                false,
                p,
                cx,
                Console::close_editor,
            ))
            .child(command(
                "preview-save",
                "check",
                "预览修改",
                true,
                p,
                cx,
                Console::preview_save,
            ));
        let content = match (&self.json, &self.fields) {
            (Some(json), _) => json.render(&self.value, p, cx),
            (_, Some(fields)) => fields.render(&self.value, p, cx),
            _ => unreachable!(),
        };
        col().flex_shrink_0().gap(px(14.))
            .child(panel(p).p(px(16.)).gap(px(14.)).child(header)
                .child(div().h(px(1.)).bg(p.border.opacity(0.24)))
                .child(content))
            .child(div().text_size(px(13.)).text_color(p.muted)
                .child("确认保存后才会写入当前分区。建议先在「存档备份」中创建备份，游戏在线时请在保存后重新登录。"))
    }
}

impl Console {
    pub(super) fn open_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Tab::Partition(key) = self.players.tab.clone() else {
            return;
        };
        let uid = self.players.uid().to_owned();
        let route = self.players.route(&format!("save/{}", encode(&key)));
        self.run(
            "正在读取完整存档分区",
            move |s| {
                let mut data = s
                    .get(&route)
                    .context("读取编辑数据失败，请确认服务端已更新并重启")?;
                ensure!(
                    data["uid"] == uid && data["key"] == key && data.get("value").is_some(),
                    "未收到对应玩家的完整存档分区"
                );
                let guard = data["guard"].as_str().context("缺少分区版本")?.to_owned();
                Ok((uid, key, guard, data["value"].take()))
            },
            |a, (uid, key, guard, value), w, c| {
                a.players.editor = Some(Editor::new(uid, key, guard, value, w, c));
            },
            w,
            cx,
        );
    }

    pub(super) fn reload_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.players.editor.as_ref().is_some_and(|e| e.changed(cx)) {
            self.confirm(
                "重新读取存档？",
                "刷新将丢弃当前分区的未保存修改。",
                "丢弃并刷新",
                Self::open_editor,
            );
        } else {
            self.open_editor(w, cx);
        }
    }

    fn close_editor(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.players.editor.as_ref().is_some_and(|e| e.changed(cx)) {
            self.confirm(
                "放弃修改？",
                "当前分区的修改还没有保存。",
                "放弃修改",
                |a, _, _| a.players.editor = None,
            );
        } else {
            self.players.editor = None;
        }
    }

    fn switch_mode(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &mut self.players.editor else {
            return;
        };
        let value = match e.candidate(cx) {
            Ok(value) => value,
            Err(err) => return self.notice(format!("{err:#}"), true, cx),
        };
        if e.json.is_some() {
            let Some(fields) = Fields::new(&e.key, &value, w, cx) else {
                return self.notice("当前 JSON 结构无法使用表单编辑", true, cx);
            };
            e.fields = Some(fields);
            e.json = None;
        } else {
            e.json = Some(JsonEditor::new("", &value, w, cx));
        }
        e.value = value;
    }

    fn preview_save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &self.players.editor else {
            return;
        };
        let value = match e.candidate(cx) {
            Ok(value) if value == e.original => {
                return self.notice("没有需要保存的修改", false, cx);
            }
            Ok(value) => value,
            Err(err) => return self.notice(format!("{err:#}"), true, cx),
        };
        let uid = e.uid.clone();
        let key = e.key.clone();
        let route = self.players.route(&format!("save/{}", encode(&key)));
        let detail = preview::describe(&uid, &key, &e.original, &value);
        let mut body = json!({"expected":e.guard,"apply":false});
        body["value"] = value;
        self.run(
            "正在校验存档修改",
            move |s| {
                let data = s.post(&route, &body)?;
                ensure!(
                    data["uid"] == uid
                        && data["key"] == key
                        && data["applied"] == false
                        && data["changed"] == true,
                    "服务端未确认本次变更"
                );
                body["apply"] = Value::Bool(true);
                Ok((uid, key, route, body))
            },
            move |app, (uid, key, route, body), _, _| {
                app.confirm(
                    "存档修改预览",
                    detail,
                    "确认保存",
                    move |app, w, c| {
                        let Some(editor) = &app.players.editor else {
                            return;
                        };
                        if !editor.candidate(c).is_ok_and(|v| v == body["value"]) {
                            return app.notice("内容已变化，请重新预览", true, c);
                        }
                        app.run(
                            "正在保存修改",
                            move |s| {
                                let data = s.post(&route, &body)?;
                                ensure!(
                                    data["uid"] == uid
                                        && data["key"] == key
                                        && data["applied"] == true,
                                    "保存结果未确认，请刷新核对"
                                );
                                Ok(Players::load(s, &uid, Tab::Partition(key)))
                            },
                            |a, selected, w, c| {
                                a.players.editor = None;
                                match selected {
                                    Ok(selection) => {
                                        a.players.select(selection, w, c);
                                        a.notice(
                                            "存档已保存，已在线的角色请重新登录游戏",
                                            false,
                                            c,
                                        );
                                    }
                                    Err(err) => {
                                        a.players.data =
                                            json!({"error":"存档已保存，请刷新后查看"});
                                        a.notice(
                                            format!("存档已保存，重新读取失败 · {err:#}"),
                                            true,
                                            c,
                                        );
                                    }
                                }
                            },
                            w,
                            c,
                        );
                    },
                );
            },
            w,
            cx,
        );
    }
}
