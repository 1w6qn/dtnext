use super::*;
use dtnext_ops::save_edit::Edit;

mod fields;
mod json;
mod preview;
mod rogue;

use fields::Fields;
use json::JsonEditor;
pub(super) use rogue::{map::Preview as MapPreview, overview::render as rogue_overview};

pub(super) struct Editor {
    uid: String,
    key: String,
    guard: String,
    original: Value,
    value: Value,
    fields: Option<Fields>,
    rogue: Option<rogue::Rogue>,
    json: Option<JsonEditor>,
}

impl Editor {
    fn new(
        uid: String,
        key: String,
        guard: String,
        value: Value,
        catalog: Value,
        w: &mut Window,
        cx: &mut Context<Console>,
    ) -> Self {
        let fields = Fields::new(&key, &value, w, cx);
        let rogue = (key == "rlv2").then(|| rogue::Rogue::new(&value, catalog, w, cx));
        let json =
            (fields.is_none() && rogue.is_none()).then(|| JsonEditor::new("", &value, w, cx));
        Self {
            uid,
            key,
            guard,
            original: value.clone(),
            value,
            fields,
            rogue,
            json,
        }
    }

    fn candidate(&self, cx: &Context<Console>) -> Result<Value> {
        let mut value = self.value.clone();
        if let Some(json) = &self.json {
            json.apply(&mut value, cx)?;
        } else if let Some(rogue) = &self.rogue {
            rogue.apply(&mut value, cx)?;
        } else if let Some(fields) = &self.fields {
            fields.apply(&mut value, cx)?;
        }
        Ok(value)
    }

    fn changed(&self, cx: &Context<Console>) -> bool {
        !self.candidate(cx).is_ok_and(|v| v == self.original)
    }

    pub(super) fn render(&self, map: &MapPreview, p: Palette, cx: &Context<Console>) -> Div {
        let mut header = row()
            .gap(px(10.))
            .flex_wrap()
            .child(tile("edit", 42., p))
            .child(
                col()
                    .flex_1()
                    .min_w(px(130.))
                    .child(
                        bold(
                            tr_format!(
                                "编辑存档  ·  {}", "Edit save  ·  {}",
                                if self.rogue.is_some() {
                                    tr("集成战略")
                                } else {
                                    &self.key
                                }
                            ),
                            17.,
                            p.text,
                        )
                        .truncate(),
                    )
                    .child(label(format!("UID {}", self.uid), 13., p.muted).truncate()),
            );
        if self.fields.is_some() || self.rogue.is_some() {
            header = header.child(command(
                "switch-mode",
                "",
                if self.json.is_some() {
                    tr("表单编辑")
                } else {
                    tr("JSON 编辑")
                },
                false,
                p,
                cx,
                Console::switch_mode,
            ));
        }
        header = header.child(command(
            "exit-editor",
            "",
            tr("返回"),
            false,
            p,
            cx,
            Console::close_editor,
        ));
        if self.json.is_some() || !self.rogue.as_ref().is_some_and(rogue::Rogue::action_page) {
            header = header.child(command(
                "preview-save",
                "check",
                tr("预览修改"),
                true,
                p,
                cx,
                Console::preview_save,
            ));
        }
        let content = match (&self.json, &self.fields, &self.rogue) {
            (Some(json), _, _) => json.render(&self.value, p, cx),
            (_, Some(fields), _) => fields.render(&self.value, p, cx),
            (_, _, Some(rogue)) => rogue.render(&self.value, map, p, cx),
            _ => unreachable!(),
        };
        col().flex_shrink_0().gap(px(14.))
            .child(panel(p).p(px(16.)).gap(px(14.)).child(header)
                .child(div().h(px(1.)).bg(p.border.opacity(0.24)))
                .child(content))
            .child(div().text_size(px(13.)).text_color(p.muted)
                .child(tr("建议先备份存档。确认保存后，客户端桥会通知本机连接到该服务的同一角色同步数据，无需重新登录。")))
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
            tr("正在读取完整存档分区"),
            move |s| {
                let mut data = s
                    .get(&route)
                    .context(tr("读取编辑数据失败，请确认服务端已更新并重启"))?;
                ensure!(
                    data["uid"] == uid && data["key"] == key && data.get("value").is_some(),
                    tr("未收到对应玩家的完整存档分区")
                );
                let guard = data["guard"].as_str().context(tr("缺少分区版本"))?.to_owned();
                Ok((
                    uid,
                    key,
                    guard,
                    data["value"].take(),
                    data["runCatalog"].take(),
                ))
            },
            |a, (uid, key, guard, value, catalog), w, c| {
                a.players.editor = Some(Editor::new(uid, key, guard, value, catalog, w, c));
            },
            w,
            cx,
        );
    }

    pub(super) fn reload_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.players.editor.as_ref().is_some_and(|e| e.changed(cx)) {
            self.confirm(
                tr("重新读取存档？"),
                tr("刷新将丢弃当前分区的未保存修改。"),
                tr("丢弃并刷新"),
                Self::open_editor,
            );
        } else {
            self.open_editor(w, cx);
        }
    }

    fn close_editor(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.players.editor.as_ref().is_some_and(|e| e.changed(cx)) {
            self.confirm(
                tr("放弃修改？"),
                tr("当前分区的修改还没有保存。"),
                tr("放弃修改"),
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
            Err(err) => return self.notice(error_text(&err), true, cx),
        };
        if e.json.is_some() && e.key == "rlv2" {
            let mut previous = e.rogue.take().expect(tr("集成战略表单"));
            let mut form = rogue::Rogue::new(&value, previous.catalog.take(), w, cx);
            form.resume(previous);
            e.rogue = Some(form);
            e.json = None;
        } else if e.json.is_some() {
            let Some(fields) = Fields::new(&e.key, &value, w, cx) else {
                return self.notice(tr("当前 JSON 结构无法使用表单编辑"), true, cx);
            };
            e.fields = Some(fields);
            e.json = None;
        } else {
            e.json = Some(JsonEditor::new("", &value, w, cx));
        }
        e.value = value;
    }

    fn preview_save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.preview_edit(None, w, cx);
    }

    fn preview_run_action(
        &mut self,
        title: String,
        action: Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preview_edit(Some((title, action)), w, cx);
    }

    fn preview_edit(
        &mut self,
        action: Option<(String, Value)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(e) = &self.players.editor else {
            return;
        };
        let value = match e.candidate(cx) {
            Ok(value) if action.is_none() && value == e.original => {
                return self.notice(tr("没有需要保存的修改"), false, cx);
            }
            Ok(value) => value,
            Err(err) => return self.notice(error_text(&err), true, cx),
        };
        let uid = e.uid.clone();
        let key = e.key.clone();
        let route = self.players.route(&format!("save/{}", encode(&key)));
        let (title, run_action) = action.unzip();
        let mut edit = Edit {
            value,
            expected: e.guard.clone(),
            apply: false,
            run_action,
            run_preview: None,
            repair: None,
        };
        self.run(
            tr("正在校验存档修改"),
            move |s| {
                let mut data = s.post(&route, &edit)?;
                ensure!(
                    data["uid"] == uid
                        && data["key"] == key
                        && data["applied"] == false
                        && data["changed"] == true,
                    tr("服务端未确认本次变更")
                );
                if data["runPreview"].is_object() {
                    ensure!(data["value"].is_object(), tr("缺少局内修改预览"));
                    edit.run_preview = Some(
                        serde_json::from_value(data["runPreview"].take())
                            .context(tr("局内修改预览凭据无效"))?,
                    );
                } else {
                    ensure!(edit.run_action.is_none(), tr("服务端未返回局内修改预览"));
                }
                edit.apply = true;
                Ok((
                    uid,
                    key,
                    route,
                    edit,
                    data.get_mut("value").map(Value::take),
                ))
            },
            move |app, (uid, key, route, edit, output), _, _| {
                let Some(editor) = &app.players.editor else {
                    return;
                };
                let result = output.as_ref().unwrap_or(&edit.value);
                let mut detail = if edit.run_action.as_ref().is_some_and(|a| a["kind"] == "route") {
                    rogue::route_summary(&uid, &editor.original, result)
                } else {
                    preview::describe(&uid, &key, &editor.original, result)
                };
                if let Some(title) = &title {
                    detail = format!("{title}\n{detail}");
                }
                app.confirm(
                    tr("存档修改预览"),
                    detail,
                    tr("确认保存"),
                    move |app, w, c| {
                        let Some(editor) = &app.players.editor else {
                            return;
                        };
                        if editor.uid != uid
                            || editor.key != key
                            || edit.expected != editor.guard
                            || !editor.candidate(c).is_ok_and(|v| v == edit.value)
                        {
                            return app.notice(tr("内容已变化，请重新预览"), true, c);
                        }
                        app.run(
                            tr("正在保存修改"),
                            move |s| {
                                let data = s.post(&route, &edit)?;
                                ensure!(
                                    data["uid"] == uid
                                        && data["key"] == key
                                        && data["applied"] == true,
                                    tr("保存结果未确认，请刷新核对")
                                );
                                let message = tr_format!("存档已保存，{}", "Save updated. {}", tr(s.sync_save(&uid)));
                                Ok((Players::load(s, &uid, Tab::Partition(key)), message))
                            },
                            |a, (selected, message), w, c| {
                                let previous = a.players.editor.take().filter(|e| e.json.is_none());
                                match selected {
                                    Ok(selection) => {
                                        a.players.select(selection, w, c);
                                        if let Some(old) = previous.and_then(|e| e.rogue)
                                            && let Some(guard) = a.players.data["guard"].as_str()
                                        {
                                            let mut editor = Editor::new(
                                                a.players.uid().to_owned(),
                                                "rlv2".into(),
                                                guard.to_owned(),
                                                a.players.data["value"].clone(),
                                                a.players.data["runCatalog"].clone(),
                                                w,
                                                c,
                                            );
                                            if let Some(form) = &mut editor.rogue {
                                                form.resume(old);
                                            }
                                            a.players.editor = Some(editor);
                                        }
                                        a.notice(message, false, c);
                                    }
                                    Err(err) => {
                                        a.players.data =
                                            json!({"error":"存档已保存，请刷新后查看"});
                                        a.notice(
                                            tr_format!("存档已保存，重新读取失败 · {}", "Save updated. Could not reload · {}", error_text(&err)),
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
