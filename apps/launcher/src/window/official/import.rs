use super::super::*;
use native::official::{self, Snapshot};

pub(in crate::window) struct Draft {
    snapshot: Snapshot,
    release_id: String,
    name: Entity<InputState>,
    preview: Option<Preview>,
}

#[derive(Clone)]
enum Destination {
    New(String),
    Existing { service: Service, name: String },
}

struct Preview {
    target: Destination,
    result: Value,
}

fn release<'a>(
    library: &'a Library,
    id: &str,
    snapshot: &Snapshot,
) -> Result<&'a library::Release> {
    ensure!(
        library.selected_release.as_deref() == Some(id),
        tr("资源选择已改变，请切回匹配发行或重新读取官服快照")
    );
    let release = library
        .releases
        .iter()
        .find(|row| row.id == id)
        .context(tr("本次官服快照对应的资源发行已不在本机库中"))?;
    snapshot.check_release(release)?;
    Ok(release)
}

fn eligible(
    library: &Library,
    service: &Service,
    snapshot: &Snapshot,
    release_id: &str,
) -> Result<String> {
    ensure!(
        service.managed()
            && service.release == release_id
            && library.selected_slot.as_deref() == Some(service.slot.as_str()),
        tr("只允许覆盖当前选中、正在运行且资源一致的本机托管档")
    );
    let slot = library
        .slots
        .iter()
        .find(|s| s.id == service.slot)
        .context(tr("本地存档已切换"))?;
    ensure!(
        slot.template == "normal",
        tr("满配测试档受保护，请新建官服导入档")
    );
    ensure!(
        slot.official_source
            .as_ref()
            .is_none_or(|source| source.uid == snapshot.source.uid),
        tr("该存档已关联其他官服账号，请新建存档")
    );
    Ok(slot.name.clone())
}

impl Desktop {
    pub(in crate::window) fn official_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() {
            return;
        }
        let Some(release) = self
            .library
            .releases
            .iter()
            .find(|r| Some(&r.id) == self.library.selected_release.as_ref())
            .cloned()
        else {
            self.go(Page::Resources, cx);
            return self.notice(tr("请先更新并选择与官服 Windows 一致的资源版本"), true, cx);
        };
        for name in ["data-package", "server"] {
            if !backend::tool_binary(&self.repo, name).is_ok_and(|p| p.is_file()) {
                return self.notice(tr("请先构建或更新本机 data-package 和服务端工具"), true, cx);
            }
        }
        let credentials = match official::prompt(w) {
            Ok(Some(value)) => value,
            Ok(None) => return,
            Err(e) => return self.notice(error_text(&e), true, cx),
        };
        let release_id = release.id.clone();
        self.dialog.close();
        let dialog = self.dialog.revision;
        self.run(
            tr("正在官服登录并只读同步…"),
            move |repo| official::fetch(repo, &release, credentials),
            move |app, snapshot, w, cx| {
                if app.dialog.revision != dialog {
                    return;
                }
                let name = format!("官服导入-{}", snapshot.source.uid);
                let name = cx.new(|c| {
                    InputState::new(w, c)
                        .placeholder(tr("新本地存档名称"))
                        .default_value(name.chars().take(32).collect::<String>())
                });
                app.dialog.show(Dialog::OfficialImport(Draft {
                    snapshot,
                    release_id,
                    name,
                    preview: None,
                }));
            },
            w,
            cx,
        );
    }

    fn official_preview_new(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::OfficialImport(draft)) = &self.dialog.current else {
            return;
        };
        let name = draft.name.read(cx).value().trim().to_owned();
        if !(1..=32).contains(&name.chars().count()) || name.chars().any(char::is_control) {
            return self.notice(tr("请输入 1–32 个字符的新存档名称"), true, cx);
        }
        self.official_preview(Destination::New(name), w, cx)
    }

    fn official_preview_existing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::OfficialImport(draft)) = &self.dialog.current else {
            return;
        };
        let Some(service) = self.service.clone() else {
            return self.notice(tr("请先启动拟覆盖的普通本地存档"), true, cx);
        };
        let name = match eligible(&self.library, &service, &draft.snapshot, &draft.release_id) {
            Ok(name) => name,
            Err(e) => return self.notice(error_text(&e), true, cx),
        };
        self.official_preview(Destination::Existing { service, name }, w, cx)
    }

    fn official_preview(&mut self, target: Destination, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::OfficialImport(draft)) = &self.dialog.current else {
            return;
        };
        let snapshot = draft.snapshot.clone();
        let dialog = self.dialog.revision;
        let release_id = draft.release_id.clone();
        self.run(
            tr("正在计算真实存档差异…"),
            move |repo| {
                let library = library::load(repo)?;
                let release = release(&library, &release_id, &snapshot)?;
                let result = match &target {
                    Destination::New(_) => snapshot.preview_new(repo, &library, release)?,
                    Destination::Existing { service, .. } => {
                        eligible(&library, service, &snapshot, &release_id)?;
                        let session = native::Session::console(repo, service, None)?;
                        snapshot.preview_existing(&session)?
                    }
                };
                Ok(Preview { target, result })
            },
            move |app, result, _, _| {
                if app.dialog.revision == dialog
                    && let Some(Dialog::OfficialImport(draft)) = &mut app.dialog.current
                {
                    draft.preview = Some(result);
                }
            },
            w,
            cx,
        );
    }

    fn confirm_official_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.jobs.busy() {
            return;
        }
        let Some(Dialog::OfficialImport(draft)) = self.dialog.take() else {
            return;
        };
        let Some(preview) = draft.preview else { return };
        let snapshot = draft.snapshot;
        let release_id = draft.release_id;
        self.run(
            tr("正在保存确认的官服导入档…"),
            move |repo| {
                let library = library::load(repo)?;
                let release = release(&library, &release_id, &snapshot)?;
                let message = match preview.target {
                    Destination::New(name) => {
                        service::import_new_slot(
                            repo,
                            &library,
                            release,
                            &name,
                            &snapshot,
                            &preview.result,
                        )?;
                        tr("新官服导入档已保存，可在存档管理选择；当前服务未切换。").to_owned()
                    }
                    Destination::Existing { service, .. } => {
                        eligible(&library, &service, &snapshot, &release_id)?;
                        let session = native::Session::console(repo, &service, None)?;
                        snapshot.replace(&session, &preview.result)?;
                        let marked =
                            library::mark_official_slot(repo, &service.slot, &snapshot.source)
                                .is_ok();
                        let sync = tr(session.sync_save("1"));
                        if marked {
                            tr_format!("已覆盖确认的本地档，{sync}。", "Local save replaced. {sync}")
                        } else {
                            tr_format!(
                                "存档已覆盖，{sync}。存档库标签暂未更新；请刷新核对，不要重复提交。",
                                "Save replaced. {sync} Library label update pending. Refresh to verify without resubmitting."
                            )
                        }
                    }
                };
                Ok((library::load(repo), message))
            },
            |app, (library, message), _, cx| {
                app.finish_library_write(library, &message, cx);
                app.refresh_service(cx);
            },
            w,
            cx,
        );
    }

    pub(in crate::window) fn official_import_body(&self, draft: &Draft, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let source = &draft.snapshot.source;
        let status = &draft.snapshot.data["user"]["status"];
        let nickname = status["nickName"]
            .as_str()
            .or_else(|| status["nickname"].as_str())
            .unwrap_or("—");
        let mut body = col()
            .gap(px(10.))
            .child(bold(
                tr_format!("{} · 官服 UID {}", "{} · Official UID {}", nickname, source.uid),
                16.,
                p.text,
            ))
            .child(label(
                format!("Windows {} · {}", source.client_version, source.res_version),
                13.,
                p.muted,
            ))
            .child(label(
                tr("这只是一次只读快照。不会保存登录会话、再次自动登录或修改官服账号。"),
                14.,
                p.muted,
            ).whitespace_normal());
        if let Some(preview) = &draft.preview {
            let (name, action) = match &preview.target {
                Destination::New(name) => (name, tr("确认新建本地档")),
                Destination::Existing { name, .. } => (name, tr("确认覆盖本地档")),
            };
            let diff = &preview.result["preview"];
            body = body.child(bold(tr_format!("目标本地档：{name}", "Target save: {name}"), 15., p.accent));
            if matches!(preview.target, Destination::Existing { .. }) {
                body = body.child(div().text_color(p.warning).child(
                    tr("覆盖会以本次官服快照替换整个本地进度（不是合并）。若预览后本地进度变化，写入将被拒绝。")));
            } else {
                body = body.child(label(
                    tr("不替换任何现有存档或满配模板；新档将单独登记。"),
                    14.,
                    p.muted,
                ).whitespace_normal());
            }
            body = body.child(
                row()
                    .justify_between()
                    .child(label(tr("项目"), 13., p.muted))
                    .child(label(tr("本地原值 → 导入后"), 13., p.muted)),
            );
            for (key, display) in [
                ("level", tr("等级")),
                ("operators", tr("干员")),
                ("elite2", tr("精二干员")),
                ("clearedStages", tr("已完成关卡")),
                ("itemTypes", tr("背包物品种类")),
                ("mailCollections", tr("已收邮件夹（不自动获取官服历史）")),
                ("gold", tr("龙门币")),
                ("orundum", tr("合成玉")),
                ("androidDiamond", tr("源石（安卓）")),
                ("iosDiamond", tr("源石（iOS）")),
            ] {
                let amount = |v: &Value| {
                    v.as_i64()
                        .map(|n| n.to_string())
                        .unwrap_or_else(|| "—".into())
                };
                body = body.child(
                    row()
                        .justify_between()
                        .child(label(display, 14., p.text))
                        .child(label(
                            format!(
                                "{} → {}",
                                amount(&diff["before"][key]),
                                amount(&diff["after"][key])
                            ),
                            14.,
                            p.accent,
                        )),
                );
            }
            if let Some(previous) = diff["previousSource"]["uid"].as_str() {
                body = body.child(label(
                    tr_format!("原本地档关联官服 UID：{previous}", "Previously linked official UID: {previous}"),
                    13.,
                    p.muted,
                ));
            }
            for (key, title) in [
                ("addedPartitions", tr("新增分区")),
                ("changedPartitions", tr("变更分区")),
                ("removedPartitions", tr("移除分区")),
            ] {
                if let Some(values) = diff[key].as_array() {
                    let names = values.iter().filter_map(Value::as_str).collect::<Vec<_>>();
                    body = body.child(label(
                        tr_format!(
                            "{title}（{}）：{}", "{title} ({}): {}",
                            names.len(),
                            if names.is_empty() {
                                tr("无").into()
                            } else {
                                names.join(tr("、"))
                            }
                        ),
                        13.,
                        p.muted,
                    ).whitespace_normal());
                }
            }
            body.child(
                row()
                    .justify_end()
                    .gap(px(8.))
                    .child(click(
                        "official-back",
                        secondary("", tr("返回选择目标"), p),
                        cx,
                        |app, _, _| {
                            if let Some(Dialog::OfficialImport(draft)) = &mut app.dialog.current {
                                draft.preview = None;
                            }
                        },
                    ))
                    .child(click(
                        "official-apply",
                        primary("", action, p),
                        cx,
                        Self::confirm_official_import,
                    )),
            )
        } else {
            body = body
                .child(label(tr("选择新建本地可游玩存档（推荐）"), 15., p.text))
                .child(Input::new(&draft.name))
                .child(click(
                    "official-preview-new",
                    primary("plus", tr("预览新本地档"), p),
                    cx,
                    Self::official_preview_new,
                ));
            if let Some(service) = &self.service {
                match eligible(&self.library, service, &draft.snapshot, &draft.release_id) {
                    Ok(name) => {
                        body = body
                            .child(bold(tr_format!("或覆盖当前运行档：{name}", "Or replace the running save: {name}"), 14., p.text))
                            .child(click(
                                "official-preview-existing",
                                secondary("", tr("预览覆盖差异"), p),
                                cx,
                                Self::official_preview_existing,
                            ))
                    }
                    Err(e) => body = body.child(label(error_text(&e), 13., p.muted).whitespace_normal()),
                }
            } else {
                body = body.child(label(
                    tr("如需覆盖已有普通档，请先启动所选本地服务。"),
                    13.,
                    p.muted,
                ).whitespace_normal());
            }
            body
        }
    }
}
