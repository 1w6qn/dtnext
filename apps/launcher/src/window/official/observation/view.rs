use super::*;
use dtnext_ops::official_observation::SafeRecord;

fn availability(value: dtnext_ops::official_observation::Availability) -> &'static str {
    use dtnext_ops::official_observation::Availability::*;
    match value {
        NotCaptured => tr("未记录"),
        MetadataOnly => tr("仅元数据"),
        Projected => tr("可读字段"),
        TooLarge => tr("超过上限"),
        Undecodable => tr("无法解析"),
    }
}

fn details(r: &SafeRecord, p: Palette) -> Div {
    let json = serde_json::to_string_pretty(r).unwrap_or_default();
    panel(p)
        .p(px(12.))
        .gap(px(6.))
        .child(bold(tr("请求与响应"), 18., p.text))
        .child(msg(
            tr_format!(
                "请求：{} · 响应：{}", "Request: {} · Response: {}",
                availability(r.request.availability),
                availability(r.response.availability)
            ),
            p,
        ))
        .child(div().text_size(px(14.)).child(json))
}

impl Observation {
    fn status_row(&self, p: Palette, cx: &Context<Desktop>) -> Div {
        let mut status_row = row().flex_wrap().gap(px(10.)).child(msg(
            if self.message.is_empty() {
                tr("未记录")
            } else {
                tr(&self.message)
            }
            .to_owned(),
            p,
        ));
        if let Some(block) = self.block {
            if let Some(button) = block.button() {
                status_row = status_row.child(click(
                    "obs-setup",
                    secondary("", tr(button), p),
                    cx,
                    move |a, w, c| a.observation_action(block, w, c),
                ));
            }
        }
        if self.live.is_some() {
            status_row = status_row.child(msg(self.adapters.join(" · "), p));
        }
        if self.dropped > 0 {
            status_row = status_row.child(msg(tr_format!("缓冲丢弃 {}", "Dropped: {}", self.dropped), p));
        }
        status_row
    }

    fn controls(&self, p: Palette, cx: &Context<Desktop>) -> Div {
        let live = self.live.is_some();
        let auto = self.export.is_some();
        let status = self.status_row(p, cx);
        panel(p)
            .p(px(12.))
            .gap(px(8.))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(click(
                        "obs-start",
                        primary(
                            "",
                            if self.working {
                                tr("检查中")
                            } else if live {
                                tr("记录中")
                            } else {
                                tr("开始记录")
                            },
                            p,
                        ),
                        cx,
                        |a, w, c| a.observation_start(w, c),
                    ))
                    .child(click(
                        "obs-stop",
                        secondary("", tr("停止记录"), p),
                        cx,
                        |a, _, _| {
                            if a.observation.live.is_some() {
                                a.observation.stop = true;
                                a.observation.message = "停止中…".into();
                            }
                        },
                    ))
                    .child(click(
                        "obs-import",
                        secondary("", tr("导入"), p),
                        cx,
                        |a, w, c| a.observation_import(w, c),
                    ))
                    .child(click(
                        "obs-export",
                        secondary("", tr("导出"), p),
                        cx,
                        |a, w, c| a.observation_manual(w, c),
                    ))
                    .child(click(
                        "obs-auto",
                        secondary(
                            "",
                            if auto {
                                tr("自动导出 ✓")
                            } else {
                                tr("自动导出 ○")
                            },
                            p,
                        ),
                        cx,
                        |a, w, c| a.observation_auto(w, c),
                    ))
                    .child(click(
                        "obs-clear",
                        ghost("", tr("清空"), p.text),
                        cx,
                        |a, _, _| a.observation.records.clear(),
                    )),
            )
            .child(status)
            .child(msg(tr("仅 PC；Android 不支持。"), p))
    }
}

impl Desktop {
    pub(in crate::window) fn observation_page(
        &mut self,
        _compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.theme.palette();
        let observation = &self.observation;
        let controls = observation.controls(p, cx);
        let list = observation.records.panel(p, cx);
        let mut body = col()
            .gap(px(12.))
            .child(heading(tr("官服抓包"), p))
            .child(controls);
        if let Some(record) = observation.records.selected() {
            body = body.child(details(record, p));
        }
        body.child(list)
    }
}
