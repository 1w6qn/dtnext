use super::*;
use chrono::{DateTime, Local, SecondsFormat, Utc};
use gpui_component::{
    button::{Button, ButtonVariants},
    input::InputEvent,
    menu::{DropdownMenu, PopupMenuItem},
};
use std::io::{BufWriter, Write};

const SOURCES: &[(&str, &str)] = &[
    ("", "全部来源"),
    ("server", "本服"),
    ("official-pc", "官方客户端"),
];
const STATUSES: &[(&str, &str)] = &[
    ("", "全部状态"),
    ("2xx", "2xx"),
    ("4xx", "4xx"),
    ("5xx", "5xx"),
];

pub(super) struct Capture {
    search: Entity<InputState>,
    source: usize,
    status: usize,
    query: String,
    paused: bool,
    page: Value,
    detail: Option<Value>,
    scroll: ScrollHandle,
}

impl Capture {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let search = field("路径 / UID / 查询串", w, cx);
        cx.subscribe_in(&search, w, |app, _, event: &InputEvent, w, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && !app.jobs.busy() {
                app.refresh_capture(w, cx);
            }
        })
        .detach();
        Self {
            search,
            source: 0,
            status: 0,
            query: String::new(),
            paused: false,
            page: Value::Null,
            detail: None,
            scroll: ScrollHandle::new(),
        }
    }

    fn filters(&self, compact: bool, p: Palette, cx: &Context<Console>) -> Div {
        let search = row()
            .gap(px(8.))
            .min_w_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.search).cleanable(true).h(px(36.))),
            )
            .child(command(
                "capture-filter",
                "search",
                tr("筛选"),
                true,
                p,
                cx,
                Console::refresh_capture,
            ));
        let options = row()
            .gap(px(8.))
            .child(selector(SOURCES, self.source, |a, i| a.source = i, p, cx))
            .child(selector(STATUSES, self.status, |a, i| a.status = i, p, cx));
        if compact {
            col().gap(px(10.)).child(search).child(options)
        } else {
            row().gap(px(10.)).child(search.flex_1()).child(options)
        }
    }

    fn records(&self, compact: bool, busy: bool, p: Palette, cx: &Context<Console>) -> Div {
        let Some(items) = self.page["items"].as_array() else {
            return empty(
                if busy {
                    tr("正在读取抓包记录…")
                } else {
                    tr("读取失败，请刷新重试")
                },
                p,
            );
        };
        if items.is_empty() {
            return empty(
                if self.query.is_empty() {
                    tr("暂无抓包记录")
                } else {
                    tr("没有符合筛选条件的请求")
                },
                p,
            );
        }
        let columns = |at: Div, source: Div, path: Div, status: Div, duration: Div| {
            row()
                .h(px(41.))
                .px(px(18.))
                .gap(px(8.))
                .w_full()
                .flex_shrink_0()
                .border_t_1()
                .border_color(p.border.opacity(0.3))
                .child(at.w(px(78.)))
                .when(!compact, |r| r.child(source.w(px(90.)).truncate()))
                .child(path.flex_1().min_w_0().truncate())
                .child(status.w(px(46.)).text_right())
                .when(!compact, |r| {
                    r.child(duration.w(px(82.)).text_right().truncate())
                })
        };
        let header = |s: &'static str| bold(s, 14., p.muted);
        let rows = items.iter().map(|item| {
            let seq = item["seq"].to_string();
            let color = match item["status"].as_u64() {
                Some(..400) => p.good,
                Some(400..500) => p.warning,
                _ => p.danger,
            };
            let path = format!("{} {}", text(item, "method"), text(item, "path"));
            let selected = self
                .detail
                .as_ref()
                .is_some_and(|d| d["seq"] == item["seq"]);
            let entry = columns(
                label(time(item, "%H:%M:%S"), 15., p.text).font_family("Consolas"),
                label(source(item), 14., p.text),
                bold(path, 15., p.accent).font_family("Consolas"),
                bold(item["status"].to_string(), 15., color),
                label(format!("{} ms", item["durationMs"]), 14., p.muted),
            )
            .when(selected, |r| r.bg(p.selected));
            click(
                SharedString::from(format!("capture-{seq}")),
                entry,
                cx,
                move |app, w, cx| {
                    let route = format!("capture/{seq}");
                    app.run(
                        tr("读取请求详情"),
                        move |session| {
                            let mut data = session.get(&route)?;
                            let mut item = data.get_mut("item").context(tr("缺少请求详情"))?.take();
                            for key in ["reqBody", "respBody"] {
                                if let Some(raw) = item[key].as_str()
                                    && let Ok(value) = serde_json::from_str::<Value>(raw)
                                {
                                    item[key] =
                                        Value::String(serde_json::to_string_pretty(&value)?);
                                }
                            }
                            Ok(item)
                        },
                        |app, item, _, _| app.capture.detail = Some(item),
                        w,
                        cx,
                    );
                },
            )
        });
        col()
            .child(columns(
                header(tr("时间")),
                header(tr("来源")),
                header(tr("请求路径")),
                header(tr("状态")),
                header(tr("耗时")),
            ))
            .child(
                col()
                    .id("capture-records")
                    .max_h(px(287.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
    }
}

impl Console {
    pub(super) fn refresh_capture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let capture = &self.capture;
        let input = capture.search.read(cx).value();
        let mut query = String::new();
        for (key, value) in [
            ("text", input.trim()),
            ("source", SOURCES[capture.source].0),
            ("status", STATUSES[capture.status].0),
        ] {
            if !value.is_empty() {
                query.push_str(&format!("&{key}={}", encode(value)));
            }
        }
        self.load_capture(query, w, cx);
    }

    pub(super) fn tick_capture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.capture.paused && !self.jobs.busy() {
            self.load_capture(self.capture.query.clone(), w, cx);
        }
    }

    fn load_capture(&mut self, query: String, w: &mut Window, cx: &mut Context<Self>) {
        let route = format!("capture?limit=100{query}");
        self.run(
            "",
            move |session| session.get(&route),
            move |app, page, _, _| {
                if app.capture.query != query {
                    app.capture.detail = None;
                    app.capture.scroll.set_offset(Default::default());
                    app.capture.query = query;
                }
                app.capture.page = page;
            },
            w,
            cx,
        );
    }

    fn clear_capture(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.confirm(
            tr("清空请求记录"),
            tr("将清空缓冲区中的全部抓包记录，包括未显示的记录。"),
            tr("清空记录"),
            |app, w, cx| {
                app.run(
                    tr("清空请求记录"),
                    |session| session.post("capture/clear", &json!({})),
                    |app, result, w, cx| {
                        app.capture.detail = None;
                        app.capture.page = Value::Null;
                        app.notice(
                            tr_format!("已清空 {} 条抓包记录", "Cleared {} requests", result["cleared"]),
                            false,
                            cx,
                        );
                        app.refresh_capture(w, cx);
                    },
                    w,
                    cx,
                );
            },
        );
    }

    fn export_capture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let repo = self.repo.clone();
        self.run(
            tr("导出全部抓包记录"),
            move |session| {
                let page = session.get("capture/export")?;
                let items = page["items"].as_array().context(tr("导出响应缺少抓包记录"))?;
                let dir =
                    crate::backend::subdirs(&repo, &["run", "native-gpui", "reports", "capture"])?;
                let path = dir.join(
                    Local::now()
                        .format("dtnext-capture-%Y%m%d-%H%M%S-%3f.jsonl")
                        .to_string(),
                );
                let mut file = BufWriter::new(std::fs::File::create_new(&path)?);
                for item in items {
                    let at = timestamp(item)
                        .context(tr("抓包时间无效"))?
                        .to_rfc3339_opts(SecondsFormat::Millis, true);
                    let mut line = json!({"at": at});
                    for key in [
                        "seq",
                        "method",
                        "path",
                        "query",
                        "status",
                        "durationMs",
                        "uid",
                        "userAgent",
                        "reqBody",
                        "respBody",
                        "note",
                    ] {
                        line[key] = item[key].clone();
                    }
                    serde_json::to_writer(&mut file, &line)?;
                    writeln!(file)?;
                }
                file.flush()?;
                Ok((path, items.len()))
            },
            |app, (path, count), _, cx| {
                cx.reveal_path(Path::new(&crate::path_text(&path)));
                app.notice(tr_format!("已导出 {count} 条抓包记录", "Exported {count} requests"), false, cx);
            },
            w,
            cx,
        );
    }

    pub(super) fn capture_page(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let c = &self.capture;
        let stats = &c.page["stats"];
        let tools = row()
            .gap(px(8.))
            .child(if c.paused {
                status(tr("已暂停"), p.warning)
            } else {
                status(tr("自动刷新"), p.good)
            })
            .child(div().flex_1())
            .child(command(
                "capture-pause",
                if c.paused { "play" } else { "pause" },
                if c.paused { tr("继续") } else { tr("暂停") },
                false,
                p,
                cx,
                |app, w, cx| {
                    app.capture.paused = !app.capture.paused;
                    app.tick_capture(w, cx);
                },
            ))
            .child(command(
                "capture-export",
                "download",
                tr("导出"),
                false,
                p,
                cx,
                Self::export_capture,
            ))
            .child(command(
                "capture-clear",
                "trash",
                tr("清空"),
                false,
                p,
                cx,
                Self::clear_capture,
            ));
        let records = card(tr("请求记录"), p)
            .child(
                col()
                    .px(px(18.))
                    .pb(px(14.))
                    .gap(px(12.))
                    .child(c.filters(compact, p, cx))
                    .when(!stats.is_null(), |v| {
                        v.child(label(
                            tr_format!(
                                "缓冲区 {} / {}　·　已淘汰 {}", "Buffer {} / {}  ·  Evicted {}",
                                stats["stored"], stats["capacity"], stats["dropped"]
                            ),
                            14.,
                            p.muted,
                        ))
                    }),
            )
            .child(c.records(compact, self.jobs.busy(), p, cx));
        col()
            .gap(px(16.))
            .flex_shrink_0()
            .child(tools)
            .child(records)
            .when_some(c.detail.as_ref(), |view, item| {
                view.child(request_detail(item, compact, p, cx))
            })
    }
}

fn selector(
    options: &'static [(&'static str, &'static str)],
    selected: usize,
    set: fn(&mut Capture, usize),
    p: Palette,
    cx: &Context<Console>,
) -> impl IntoElement {
    let owner = cx.weak_entity();
    Button::new(options[0].1)
        .ghost()
        .rounded(px(8.))
        .cursor_pointer()
        .h(px(36.))
        .w(px(128.))
        .px_0()
        .border_1()
        .border_color(p.border)
        .child(
            row()
                .w(px(106.))
                .justify_between()
                .child(label(tr(options[selected].1), 15., p.text))
                .child(icon("down", 17., p.muted)),
        )
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.min_w(px(142.));
            for (i, &(_, name)) in options.iter().enumerate() {
                let owner = owner.clone();
                menu = menu.item(PopupMenuItem::new(tr(name)).checked(selected == i).on_click(
                    move |_, w, cx| {
                        let _ = owner.update(cx, |app, cx| {
                            if !app.jobs.busy() {
                                set(&mut app.capture, i);
                                app.refresh_capture(w, cx);
                            }
                        });
                    },
                ));
            }
            menu
        })
}

fn text(item: &Value, key: &str) -> String {
    item[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("—")
        .to_owned()
}

fn source(item: &Value) -> String {
    match item["source"].as_str() {
        Some("server") => tr("本服"),
        Some("official-pc") => tr("官方客户端"),
        Some("") | None => tr("外部"),
        Some(other) => other,
    }
    .to_owned()
}

fn timestamp(item: &Value) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(item["atMs"].as_i64()?)
}

fn time(item: &Value, pattern: &str) -> String {
    timestamp(item).map_or_else(
        || "—".into(),
        |t| t.with_timezone(&Local).format(pattern).to_string(),
    )
}

fn request_detail(item: &Value, compact: bool, p: Palette, cx: &Context<Console>) -> Div {
    let mut path = text(item, "path");
    if let Some(query) = item["query"].as_str().filter(|s| !s.is_empty()) {
        path.push('?');
        path.push_str(query);
    }
    let bodies = if compact { col() } else { row().items_start() }
        .gap(px(14.))
        .children(
            [(tr("请求体"), "req"), (tr("响应体"), "resp")]
                .into_iter()
                .map(|(name, key)| {
                    let bytes = &item[format!("{key}Bytes")];
                    let body = if item[format!("{key}Truncated")] == true {
                        tr("正文超限，未记录").to_owned()
                    } else if let Some(raw) = item[format!("{key}Body")]
                        .as_str()
                        .filter(|s| !s.is_empty())
                    {
                        raw.to_owned()
                    } else {
                        tr("（无）").to_owned()
                    };
                    col()
                        .min_w_0()
                        .when(!compact, |c| c.flex_1())
                        .gap(px(8.))
                        .child(bold(format!("{name} · {bytes} B"), 15., p.muted))
                        .child(code_block(body, p))
                }),
        );
    card(tr_format!("请求详情 #{}", "Request #{}", item["seq"]), p).child(
        col()
            .px(px(18.))
            .pb(px(18.))
            .gap(px(14.))
            .child(
                row()
                    .justify_between()
                    .child(
                        bold(
                            format!(
                                "{} · {} · {} ms",
                                source(item),
                                item["status"],
                                item["durationMs"]
                            ),
                            16.,
                            p.text,
                        )
                        .truncate(),
                    )
                    .child(command(
                        "capture-close",
                        "x",
                        tr("关闭"),
                        false,
                        p,
                        cx,
                        |app, _, _| app.capture.detail = None,
                    )),
            )
            .child(code_block(format!("{} {path}", text(item, "method")), p))
            .child(bodies)
            .child(pairs(
                [
                    (tr("时间").into(), time(item, "%Y-%m-%d %H:%M:%S%.3f")),
                    ("UID".into(), text(item, "uid")),
                    ("UA".into(), text(item, "userAgent")),
                    (tr("说明").into(), text(item, "note")),
                ],
                p,
            )),
    )
}
