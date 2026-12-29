use super::super::*;
use crate::native::official::observation as obs;
use dtnext_ops::official_observation::SafePage;

mod records;
mod view;

fn msg(s: impl Into<SharedString>, p: Palette) -> Div {
    div().text_size(px(16.)).text_color(p.text).child(s.into())
}

#[derive(Default)]
pub(in crate::window) struct Observation {
    live: Option<obs::Live>,
    polling: bool,
    working: bool,
    block: Option<obs::Block>,
    stop: bool,
    export: Option<Arc<Mutex<obs::Export>>>,
    records: records::Records,
    dropped: u64,
    adapters: Vec<String>,
    message: String,
}
impl Observation {
    fn error(&mut self, error: anyhow::Error) {
        self.block = error.downcast_ref::<obs::Block>().copied();
        self.message = self
            .block
            .map(|b| b.message().to_owned())
            .unwrap_or_else(|| error_text(&error));
    }

    fn page(&mut self, page: SafePage) {
        self.dropped = page.dropped;
        self.adapters = page.adapters;
        if let Some(live) = &mut self.live {
            live.since = page
                .rows
                .iter()
                .map(|r| r.updated_seq)
                .max()
                .unwrap_or(page.last_seq)
                .max(live.since);
        }
        for r in page.rows {
            self.records.add(r);
        }
    }
}

impl Desktop {
    pub(in crate::window) fn observation_check(&mut self, cx: &mut Context<Self>) {
        let o = &mut self.observation;
        if o.live.is_some() || o.working || o.polling {
            return;
        }
        o.working = true;
        o.block = None;
        o.message = "检查中…".into();
        let repo = self.repo.clone();
        let task = cx
            .background_executor()
            .spawn(async move { obs::preflight(&repo) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                let o = &mut app.observation;
                o.working = false;
                match result {
                    Ok(()) => o.message = "可以开始记录".into(),
                    Err(err) => o.error(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn observation_start(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let o = &mut self.observation;
        if o.live.is_some() || o.working || o.polling {
            return;
        }
        o.working = true;
        o.block = None;
        o.message = "连接中…".into();
        let repo = self.repo.clone();
        let task = cx
            .background_executor()
            .spawn(async move { obs::Live::start(&repo) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                let o = &mut app.observation;
                o.working = false;
                match result {
                    Ok((live, page)) => {
                        o.records.retain_imported();
                        o.live = Some(live);
                        o.stop = false;
                        o.page(page);
                        o.message = "记录中".into();
                    }
                    Err(err) => o.error(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn observation_action(&mut self, block: obs::Block, w: &mut Window, cx: &mut Context<Self>) {
        match block {
            obs::Block::LaunchOfficial => {
                self.official = true;
                self.go(Page::Home, cx);
            }
            obs::Block::EnableMonitor => {
                self.go(Page::Client, cx);
                if self.client.can_edit_plugins() {
                    self.plugins(None, w, cx);
                } else {
                    self.refresh(w, cx);
                }
            }
            _ => {
                self.go(Page::Client, cx);
                self.refresh(w, cx);
            }
        }
    }

    pub(in crate::window) fn observation_tick(&mut self, cx: &mut Context<Self>) {
        let o = &mut self.observation;
        let Some(live) = o.live.clone() else { return };
        if o.polling {
            return;
        }
        o.polling = true;
        let repo = self.repo.clone();
        let stop = o.stop;
        let export = o.export.clone();
        let task = cx.background_executor().spawn(async move {
            let page = live.poll(&repo, stop)?;
            let exported = export.as_ref().map(|e| {
                let mut e = e
                    .lock()
                    .map_err(|_| anyhow::anyhow!(tr("自动导出状态不可用")))?;
                let rows: Vec<_> = page
                    .rows
                    .iter()
                    .filter(|r| r.updated_seq > live.since)
                    .cloned()
                    .collect();
                e.append(&rows)
            });
            Ok::<_, anyhow::Error>((page, exported, export))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                let o = &mut app.observation;
                o.polling = false;
                match result {
                    Ok((page, exported, worker)) => {
                        let last_seq = page.last_seq;
                        o.page(page);
                        let export_failed = matches!(exported, Some(Err(_)));
                        if export_failed {
                            let current_failed = o
                                .export
                                .as_ref()
                                .zip(worker.as_ref())
                                .is_some_and(|(a, b)| Arc::ptr_eq(a, b));
                            if current_failed {
                                o.export = None;
                            }
                            o.message = "自动导出失败，抓包继续。".into();
                        }
                        if stop {
                            let truncated =
                                o.live.as_ref().is_some_and(|live| live.since < last_seq);
                            o.live = None;
                            o.stop = false;
                            o.export = None;
                            o.message = if export_failed {
                                "抓包已停止；自动导出失败。"
                            } else if truncated {
                                "抓包已停止；部分记录未返回。"
                            } else {
                                "已停止抓包及自动导出。"
                            }
                            .into();
                        }
                    }
                    Err(err) => {
                        o.live = None;
                        o.stop = false;
                        o.export = None;
                        o.error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn observation_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择 JSON/JSONL 日志").into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let Ok(Ok(Some(paths))) = request.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |app, w, cx| {
                app.run(
                    tr("导入日志"),
                    move |_| obs::import(&path),
                    |app, records, _, _| {
                        let count = records.len();
                        for r in records {
                            app.observation.records.add(r);
                        }
                        app.observation.message = tr_format!("已导入 {count} 条记录", "Records imported: {count}");
                    },
                    w,
                    cx,
                );
            });
        })
        .detach();
    }

    fn observation_manual(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let records = self.observation.records.completed();
        if records.is_empty() {
            self.observation.message = "没有符合筛选的已完成记录。".into();
            return;
        }
        self.run(
            tr("导出日志"),
            move |repo| obs::manual(repo, &records),
            |app, path, _, _| {
                app.observation.message = tr_format!("已导出：{}", "Exported to {}", path_text(&path));
            },
            w,
            cx,
        )
    }

    fn observation_auto(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.observation.export.is_some() {
            self.observation.export = None;
            self.observation.message = "自动导出已暂停".into();
            return;
        }
        let Some(origin) = self
            .observation
            .live
            .as_ref()
            .map(|live| (live.pid, live.session))
        else {
            self.observation.message = "先开始记录".into();
            return;
        };
        self.run(
            tr("开启自动导出"),
            obs::Export::new,
            move |app, export, _, _| {
                if app
                    .observation
                    .live
                    .as_ref()
                    .is_some_and(|live| (live.pid, live.session) == origin)
                    && app.observation.export.is_none()
                    && !app.observation.stop
                {
                    app.observation.message = tr_format!("自动导出：{}", "Auto-export: {}", path_text(export.path()));
                    app.observation.export = Some(Arc::new(Mutex::new(export)));
                }
            },
            w,
            cx,
        )
    }
}
