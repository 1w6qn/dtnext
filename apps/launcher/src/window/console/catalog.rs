use super::*;
use chrono::{DateTime, Local};

mod snapshots;

const PAGE_SIZE: usize = 15;
const MODULES: [(&str, &str); 3] = [("items", "物品"), ("pools", "寻访"), ("activities", "活动")];

pub(super) struct Catalog {
    module: &'static str,
    search: Entity<InputState>,
    query: String,
    offset: usize,
    page: Value,
    config: Value,
    snapshots: Option<snapshots::Preview>,
    rules: bool,
}

impl Catalog {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let search = search_field("按名称、ID 或类型查询", w, cx, |app, w, cx| {
            if !app.jobs.busy() {
                app.search_catalog(w, cx);
            }
        });
        Self {
            module: "items",
            search,
            query: String::new(),
            offset: 0,
            page: Value::Null,
            config: Value::Null,
            snapshots: None,
            rules: false,
        }
    }
}

impl Console {
    fn search_catalog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let query = self.catalog.search.read(cx).value().trim().to_owned();
        self.load_catalog(self.catalog.module, query, 0, w, cx);
    }

    pub(super) fn refresh_catalog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let c = &self.catalog;
        self.load_catalog(c.module, c.query.clone(), c.offset, w, cx);
    }

    fn load_catalog(
        &mut self,
        module: &'static str,
        query: String,
        offset: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let route = format!(
            "catalog/{module}?q={}&limit={PAGE_SIZE}&offset={offset}",
            encode(&query)
        );
        self.run(
            tr("正在读取游戏内容…"),
            move |s| s.get(&route),
            move |app, page, _, _| {
                let c = &mut app.catalog;
                c.module = module;
                c.query = query;
                c.offset = offset;
                c.page = page;
            },
            w,
            cx,
        );
    }

    pub(super) fn catalog_page(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let c = &self.catalog;
        let hash = c.page["contentHash"].as_str();
        let entries = c.page["entries"].as_array();
        let total = c.page["total"].as_u64().unwrap_or_default() as usize;
        let now = c.page["serverTime"].as_i64().unwrap_or_default();
        let mut body = col()
            .p(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .gap(px(10.))
                    .child(tile("box", 38., p))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(bold(tr("当前内容包"), 16., p.text))
                            .child(
                                label(
                                    hash.unwrap_or(if c.page.is_null() {
                                        "—"
                                    } else {
                                        tr("未加载")
                                    })
                                    .to_owned(),
                                    13.,
                                    p.muted,
                                )
                                .truncate(),
                            ),
                    )
                    .when(hash.is_some(), |d| d.child(bold(tr("已加载"), 13., p.good))),
            )
            .child(
                row()
                    .gap(px(18.))
                    .border_b_1()
                    .border_color(p.border.opacity(0.22))
                    .children(MODULES.into_iter().map(|(module, title)| {
                        let active = module == c.module;
                        click(
                            module,
                            row()
                                .h(px(38.))
                                .border_b_2()
                                .border_color(if active {
                                    p.primary
                                } else {
                                    transparent_black()
                                })
                                .child(bold(tr(title), 14., if active { p.accent } else { p.muted })),
                            cx,
                            move |app, w, cx| {
                                let query = app.catalog.search.read(cx).value().trim().to_owned();
                                app.load_catalog(module, query, 0, w, cx);
                            },
                        )
                    })),
            )
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&c.search).cleanable(true)),
                    )
                    .child(command(
                        "catalog-search",
                        "search",
                        tr("查询"),
                        true,
                        p,
                        cx,
                        Self::search_catalog,
                    )),
            );
        if let Some(entries) = entries {
            let offset = c.offset;
            let count = if entries.is_empty() {
                tr_format!("共 {total} 条", "{total} results")
            } else {
                tr_format!("{}–{} / {total} 条", "{}–{} of {total}", offset + 1, offset + entries.len())
            };
            body = body.child(
                row()
                    .gap(px(8.))
                    .child(label(count, 13., p.muted).flex_1())
                    .when(offset > 0, |d| {
                        d.child(command(
                            "catalog-prev",
                            "",
                            tr("上一页"),
                            false,
                            p,
                            cx,
                            move |app, w, cx| {
                                app.load_catalog(
                                    app.catalog.module,
                                    app.catalog.query.clone(),
                                    offset.saturating_sub(PAGE_SIZE),
                                    w,
                                    cx,
                                );
                            },
                        ))
                    })
                    .when(offset + PAGE_SIZE < total, |d| {
                        d.child(command(
                            "catalog-next",
                            "",
                            tr("下一页"),
                            false,
                            p,
                            cx,
                            move |app, w, cx| {
                                app.load_catalog(
                                    app.catalog.module,
                                    app.catalog.query.clone(),
                                    offset + PAGE_SIZE,
                                    w,
                                    cx,
                                );
                            },
                        ))
                    }),
            );
            if entries.is_empty() {
                body = body.child(empty(
                    if hash.is_some() {
                        tr("没有符合条件的记录")
                    } else {
                        tr("服务端未加载内容包")
                    },
                    p,
                ));
            } else {
                body = body.child(entries_table(entries, c.module, now, compact, p));
            }
        }
        col()
            .gap(px(16.))
            .flex_shrink_0()
            .child(panel(p).child(body))
    }

    pub(super) fn refresh_system(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.run(
            tr("正在读取服务诊断…"),
            |s| Ok((s.get("overview")?, s.get("config")?)),
            |app, (overview, config), _, _| {
                app.show_overview(overview);
                app.catalog.config = config;
            },
            w,
            cx,
        );
    }

    pub(super) fn system_page(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let cfg = &self.catalog.config;
        let stats = &self.overview;
        let mut page = col().gap(px(16.)).flex_shrink_0();
        if !cfg.is_null() {
            let switch = |key: &str| if cfg[key] == true { tr("开启") } else { tr("未开启") }.to_owned();
            let config = card(tr("管理配置"), p).child(pairs(
                [
                    (tr("监听地址").into(), value_text(&cfg["listen"])),
                    (
                        tr("管理模式").into(),
                        if self.readonly() { tr("只读") } else { tr("可写") }.into(),
                    ),
                    (tr("会话有效期").into(), tr_format!("{} 秒", "{} s", cfg["sessionTtlSec"])),
                    (tr("公开健康检查").into(), switch("healthPublic")),
                    (tr("控制台").into(), switch("enableConsole")),
                    (tr("Lua 写入").into(), switch("luaConsoleWrite")),
                ],
                p,
            ));
            let metrics = card(tr("服务指标"), p).child(pairs(
                [
                    (
                        tr("运行时间").into(),
                        uptime(stats["uptimeSec"].as_u64().unwrap_or_default()),
                    ),
                    (tr("分片数").into(), value_text(&stats["shardCount"])),
                    (tr("分片记录玩家数").into(), value_text(&stats["players"])),
                    (tr("管理会话").into(), value_text(&stats["sessions"])),
                    (tr("服务版本").into(), value_text(&stats["version"])),
                    (tr("更新于").into(), self.updated.clone()),
                ],
                p,
            ));
            page = if compact {
                page.child(metrics).child(config)
            } else {
                page.child(
                    row()
                        .gap(px(16.))
                        .items_start()
                        .child(div().flex_1().min_w_0().child(metrics))
                        .child(div().flex_1().min_w_0().child(config)),
                )
            }
            .child(shard_table(&stats["shards"], p));
        }
        let open = self.catalog.rules;
        page.child(self.snapshot_panel(compact, cx)).child(
            panel(p)
                .child(click(
                    "catalog-rules",
                    row()
                        .p(px(18.))
                        .justify_between()
                        .child(bold(tr("内容包与战斗规则"), 16., p.text))
                        .child(icon(if open { "down" } else { "right" }, 18., p.muted)),
                    cx,
                    |app, _, _| app.catalog.rules = !app.catalog.rules,
                ))
                .when(open, |d| d.child(resource_rules(stats, p))),
        )
    }
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => "—".into(),
    }
}

fn catalog_time(t: &Value) -> String {
    t.as_i64()
        .and_then(|ts| DateTime::from_timestamp(ts, 0))
        .map(|ts| {
            ts.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

fn phase(item: &Value, now: i64, p: Palette) -> Div {
    let start = item["startsAt"].as_i64();
    let end = item["endsAt"].as_i64();
    let (text, color) = if start.is_some_and(|n| n > now) {
        (tr("未开始"), p.accent)
    } else if end.is_some_and(|n| n < now || (n == now && !item["poolData"].is_object())) {
        if item["rewardsUntil"].as_i64().is_some_and(|n| n > now) {
            (tr("领奖期"), p.warning)
        } else {
            (tr("已结束"), p.muted)
        }
    } else if start.is_some() && end.is_some() {
        (tr("进行中"), p.good)
    } else {
        ("—", p.muted)
    };
    bold(text, 13., color).w(px(82.)).flex_shrink_0()
}

fn entries_table(entries: &[Value], module: &str, now: i64, compact: bool, p: Palette) -> Div {
    let timed = module != "items";
    let distinct_id = !timed && !compact;
    let activity = module == "activities";
    let kind = if module == "pools" {
        tr("规则")
    } else {
        tr("类型")
    };
    let heading = row()
        .px(px(10.))
        .py(px(9.))
        .gap(px(10.))
        .rounded(px(7.))
        .bg(p.surface)
        .child(
            label(
                if distinct_id {
                    tr("物品名称")
                } else {
                    tr("名称 / ID")
                },
                13.,
                p.muted,
            )
            .flex_1(),
        )
        .when(distinct_id, |d| d.child(label("ID", 13., p.muted).flex_1()))
        .child(label(kind, 13., p.muted).flex_1())
        .when(timed, |d| d.child(label(tr("阶段"), 13., p.muted).w(px(82.))))
        .when(timed && !compact, |d| {
            d.child(label(tr("起止时间"), 13., p.muted).w(px(134.)))
        })
        .when(activity && !compact, |d| {
            d.child(label(tr("领奖截止"), 13., p.muted).w(px(134.)))
        });
    col().child(heading).children(entries.iter().map(|v| {
        let times = || {
            col()
                .gap(px(3.))
                .w(px(134.))
                .flex_shrink_0()
                .child(label(catalog_time(&v["startsAt"]), 13., p.text))
                .child(label(catalog_time(&v["endsAt"]), 13., p.muted))
        };
        let reward = || {
            label(catalog_time(&v["rewardsUntil"]), 13., p.text)
                .w(px(134.))
                .flex_shrink_0()
        };
        let line = row()
            .gap(px(10.))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(p.text)
                            .child(value_text(&v["name"])),
                    )
                    .when(!distinct_id, |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.muted)
                                .child(value_text(&v["id"])),
                        )
                    }),
            )
            .when(distinct_id, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family("Consolas")
                        .text_size(px(13.))
                        .child(value_text(&v["id"])),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(p.text)
                    .text_size(px(13.))
                    .child(value_text(&v["kind"]))
                    .when(module == "pools" && v["poolData"].is_object(), |d| {
                        let data = &v["poolData"];
                        let image = data["carousels"][0]["spriteId"]
                            .as_str()
                            .or_else(|| data["bundles"][0].as_str())
                            .unwrap_or(tr("无已关联图片"));
                        let status = match data["resolution"].as_str() {
                            Some("prts-derived") => tr("本地历史规则推导"),
                            Some("native-text") => tr("原包详情已验证"),
                            _ if data["nativeDetailStatus"] == "validated" => tr("已验证"),
                            _ => tr("缺少可执行的本期规则"),
                        };
                        d.child(label(format!("{image} · {status}"), 12., p.muted))
                    }),
            )
            .when(timed, |d| d.child(phase(v, now, p)))
            .when(timed && !compact, |d| d.child(times()))
            .when(activity && !compact, |d| d.child(reward()));
        col()
            .px(px(10.))
            .py(px(10.))
            .gap(px(6.))
            .border_b_1()
            .border_color(p.border.opacity(0.35))
            .child(line)
            .when(timed && compact, |d| {
                d.child(
                    row()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(label(tr("起止"), 12., p.muted))
                        .child(times())
                        .when(activity, |r| {
                            r.child(label(tr("领奖截止"), 12., p.muted)).child(reward())
                        }),
                )
            })
    }))
}

fn resource_rules(stats: &Value, p: Palette) -> Div {
    let resources = &stats["resources"];
    if resources.is_null() {
        return empty(tr("服务端未加载内容包"), p);
    }
    let rules = &resources["gameplay"];
    let newcomer = &rules["newcomerResources"];
    let continuous = &rules["continuousBattle"];
    let credit = &rules["creditCarryover"];
    let ap = &stats["apRegeneration"];
    let bounds = &continuous["bounds"];
    col()
        .child(pairs(
            [
                (
                    tr("结算规则").into(),
                    match rules["battlePolicy"]["valid"].as_bool() {
                        Some(true) => tr("完整"),
                        Some(false) => tr("缺少完整规则"),
                        None => "—",
                    }
                    .into(),
                ),
                (
                    tr("新人资源").into(),
                    if newcomer.is_null() {
                        tr("未知或未配置").into()
                    } else {
                        tr_format!(
                            "{} · {} 天", "{} · {} days",
                            value_text(&newcomer["unlockStage"]),
                            newcomer["days"]
                        )
                    },
                ),
                (
                    tr("连续作战").into(),
                    if !bounds.is_null() {
                        tr_format!("{}～{} 场", "{}–{} runs", bounds["min"], bounds["max"])
                    } else if continuous["source"] == "invalid" {
                        tr("配置无效").into()
                    } else if continuous.is_null() {
                        "—".into()
                    } else {
                        tr("未开启").into()
                    },
                ),
                (
                    tr("信用结转").into(),
                    if credit.is_null() {
                        "—".into()
                    } else {
                        tr_format!(
                            "{}（{}）", "{} ({})",
                            credit["tableLimit"],
                            if credit["enforced"] == true {
                                tr("跨日结转，同日可超")
                            } else {
                                tr("表值，未扣减")
                            }
                        )
                    },
                ),
                (
                    tr("理智恢复").into(),
                    match ap["secondsPerPoint"].as_u64() {
                        Some(n) if n > 0 && ap["source"] == "content" => {
                            tr_format!("{n} 秒 / 点（内容包）", "{n} s per point (package)")
                        }
                        _ => tr("不可用，缺少恢复周期").into(),
                    },
                ),
            ],
            p,
        ))
        .child(
            col()
                .px(px(18.))
                .pb(px(16.))
                .gap(px(6.))
                .child(label(tr("内容包 SHA-256"), 13., p.muted))
                .child(code_block(value_text(&resources["contentHash"]), p))
                .child(label(tr("所属发布"), 13., p.muted))
                .child(code_block(
                    resources["packageRelease"]["releaseId"]
                        .as_str()
                        .unwrap_or(tr("独立内容包"))
                        .to_owned(),
                    p,
                )),
        )
}
