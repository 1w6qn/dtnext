use super::*;

pub(super) fn uptime(seconds: u64) -> String {
    let days = seconds / 86400;
    let hours = seconds / 3600 % 24;
    let minutes = seconds / 60 % 60;
    if days > 0 {
        format!("{days} 天  {hours:02} 时  {minutes:02} 分")
    } else {
        format!("{hours:02} 时  {minutes:02} 分  {:02} 秒", seconds % 60)
    }
}

fn bytes(size: u64) -> String {
    match size {
        0..1024 => format!("{size} B"),
        1024..1048576 => format!("{:.1} KB", size as f64 / 1024.),
        _ => format!("{:.1} MB", size as f64 / 1048576.),
    }
}

pub(super) fn shard_table(shards: &Value, p: Palette) -> Div {
    let rows = shards.as_array().map(Vec::as_slice).unwrap_or_default();
    let peak = rows
        .iter()
        .filter_map(|s| s["players"].as_u64())
        .max()
        .unwrap_or(0)
        .max(1);
    let line = || row().px(px(16.)).gap(px(12.)).flex_shrink_0().w_full();
    panel(p)
        .overflow_hidden()
        .child(
            line()
                .h(px(50.))
                .justify_between()
                .child(bold("分片状态", 16., p.text))
                .child(label(format!("共 {} 个分片", rows.len()), 12., p.muted)),
        )
        .child(
            line()
                .h(px(34.))
                .bg(p.surface.opacity(0.55))
                .child(label("分片", 12., p.muted).w(px(46.)))
                .child(label("玩家数", 12., p.muted).flex_1().text_right())
                .child(label("状态库", 12., p.muted).w(px(64.)))
                .child(label("WAL 大小", 12., p.muted).w(px(80.)).text_right()),
        )
        .children(rows.iter().map(|s| {
            let ok = s["storeOk"] == true;
            let color = if ok { p.good } else { p.warning };
            let count = s["players"].as_u64().unwrap_or(0);
            line()
                .h(px(46.))
                .border_t_1()
                .border_color(p.border.opacity(0.16))
                .child(
                    label(
                        format!("#{:02}", s["id"].as_u64().unwrap_or(0)),
                        13.,
                        p.text,
                    )
                    .w(px(46.)),
                )
                .child(
                    row()
                        .flex_1()
                        .justify_end()
                        .gap(px(9.))
                        .child(
                            div()
                                .w(px(51.))
                                .h(px(6.))
                                .rounded_full()
                                .bg(p.surface)
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .w(relative(count as f32 / peak as f32))
                                        .bg(p.primary),
                                ),
                        )
                        .child(label(count.to_string(), 13., p.text)),
                )
                .child(
                    row()
                        .gap(px(6.))
                        .w(px(64.))
                        .child(div().size(px(7.)).rounded_full().bg(color))
                        .child(bold(if ok { "正常" } else { "降级" }, 13., color)),
                )
                .child(
                    label(bytes(s["walBytes"].as_u64().unwrap_or(0)), 13., p.text)
                        .w(px(80.))
                        .text_right(),
                )
        }))
        .when(rows.is_empty(), |d| d.child(empty("暂无分片", p)))
}

fn short_id(id: &Value, missing: &str) -> String {
    match id.as_str() {
        Some(hash) if backend::hex64(hash) => format!("{}…{}", &hash[..8], &hash[60..]),
        Some(value) => value.to_owned(),
        None => missing.to_owned(),
    }
}

impl Console {
    pub(super) fn overview_page(&self, compact: bool, cx: &Context<Self>) -> Div {
        let p = self.theme.palette();
        let data = &self.overview;
        let resources = &data["resources"];
        let degraded = data["storeDegraded"] == true;
        let mode = if self.readonly() { "只读" } else { "可写" };
        let hero = purple_banner()
            .h(px(if compact { 146. } else { 165. }))
            .rounded(px(15.))
            .justify_center()
            .child(
                img(self.art.clone())
                    .absolute()
                    .right_0()
                    .top_0()
                    .w(relative(0.57))
                    .max_w(px(440.))
                    .h_full()
                    .object_fit(ObjectFit::Contain),
            )
            .child(
                col()
                    .pl(px(24.))
                    .gap(px(11.))
                    .child(if degraded {
                        status("存储服务降级", rgb(0xffce91).into())
                    } else {
                        status("服务运行正常", rgb(0x8bf2cd).into())
                    })
                    .child(
                        row()
                            .gap(px(10.))
                            .child(label("已运行", 14., rgb(0xe0d9f9).into()))
                            .child(bold(
                                uptime(data["uptimeSec"].as_u64().unwrap_or_default()),
                                if compact { 20. } else { 25. },
                                white(),
                            )),
                    )
                    .child(
                        row()
                            .gap(px(9.))
                            .child(icon("server", 16., white()))
                            .child(label(
                                format!(
                                    "127.0.0.1:{}    │    管理模式 · {mode}",
                                    self.service.game
                                ),
                                13.,
                                rgb(0xe3dcfc).into(),
                            )),
                    ),
            );
        let metrics = [
            ("users", "玩家总数", data["players"].to_string(), p.accent),
            (
                "layers",
                "分片数量",
                data["shardCount"].to_string(),
                if self.theme.is_light() {
                    rgb(0x326ac0).into()
                } else {
                    rgb(0x8ebaff).into()
                },
            ),
            (
                "database",
                "存储状态",
                if degraded { "降级" } else { "正常" }.to_owned(),
                if degraded { p.warning } else { p.good },
            ),
            (
                "shield",
                "管理会话",
                data["sessions"].to_string(),
                p.warning,
            ),
        ];
        let stats = col()
            .gap(px(10.))
            .children(metrics.chunks(if compact { 2 } else { 4 }).map(|chunk| {
                row()
                    .gap(px(12.))
                    .children(chunk.iter().map(|(key, name, value, color)| {
                        row()
                            .flex_1()
                            .h(px(88.))
                            .gap(px(11.))
                            .px(px(15.))
                            .rounded(px(15.))
                            .bg(p.panel)
                            .border_1()
                            .border_color(p.border.opacity(0.23))
                            .child(
                                row()
                                    .size(px(39.))
                                    .rounded(px(12.))
                                    .justify_center()
                                    .bg(color.opacity(0.13))
                                    .child(icon(key, 21., *color)),
                            )
                            .child(
                                col()
                                    .gap(px(3.))
                                    .flex_1()
                                    .min_w_0()
                                    .child(label(*name, 13., p.muted))
                                    .child(bold(value.clone(), 23., p.text).truncate()),
                            )
                    }))
            }));
        let policy = &resources["gameplay"]["battlePolicy"];
        let info = panel(p)
            .child(
                row()
                    .h(px(50.))
                    .px(px(16.))
                    .justify_between()
                    .child(bold("服务信息", 16., p.text))
                    .child(click(
                        "diagnostics",
                        row()
                            .gap(px(4.))
                            .child(bold("服务诊断", 13., p.accent))
                            .child(icon("right", 15., p.accent)),
                        cx,
                        |app, w, c| app.navigate(Section::System, w, c),
                    )),
            )
            .child(pairs(
                [
                    (
                        "服务版本".into(),
                        data["version"].as_str().unwrap_or("—").into(),
                    ),
                    ("管理模式".into(), mode.into()),
                    (
                        "内容包指纹".into(),
                        short_id(&resources["contentHash"], "未加载"),
                    ),
                    (
                        "资源发布".into(),
                        short_id(
                            &resources["packageRelease"]["releaseId"],
                            if resources.is_null() {
                                "—"
                            } else {
                                "独立内容包"
                            },
                        ),
                    ),
                    (
                        "战斗规则".into(),
                        match policy["valid"].as_bool() {
                            Some(true) => "当前原包",
                            Some(false) => "规则不完整",
                            None => "—",
                        }
                        .into(),
                    ),
                ],
                p,
            ));
        let table = shard_table(&data["shards"], p);
        let details = if compact {
            col().child(table).child(info)
        } else {
            row()
                .items_start()
                .child(div().flex_1().min_w_0().child(table))
                .child(div().w(relative(0.4)).child(info))
        };
        col()
            .flex_shrink_0()
            .gap(px(16.))
            .child(hero)
            .child(stats)
            .child(details.gap(px(15.)))
    }
}
