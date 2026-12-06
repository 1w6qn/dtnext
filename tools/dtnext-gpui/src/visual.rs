use gpui::prelude::FluentBuilder;
use gpui::{App, Div, ParentElement, Styled, div, px, relative};
use serde_json::Value;

use crate::{appearance::Palette, window::card};

pub(crate) fn badge(p: Palette, label: &str, value: impl Into<String>, color: gpui::Hsla) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .min_w(px(136.))
        .px_3()
        .py_2()
        .rounded_md()
        .bg(p.surface)
        .child(div().text_xs().text_color(p.muted).child(label.to_owned()))
        .child(div().text_sm().text_color(color).child(value.into()))
}

pub(crate) fn progress(p: Palette, label: &str, done: usize, total: usize) -> Div {
    let ratio = if total == 0 {
        0.
    } else {
        (done.min(total) as f32) / total as f32
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_sm()
                .text_color(p.muted)
                .child(format!("{label}　{done} / {total}")),
        )
        .child(
            div()
                .h(px(7.))
                .rounded_full()
                .bg(p.surface)
                .overflow_hidden()
                .when(ratio > 0., |bar| {
                    bar.child(div().h_full().w(relative(ratio)).bg(p.accent))
                }),
        )
}

pub(crate) fn file_counts(phase: &str) -> Option<(usize, usize)> {
    let (done, rest) = phase.strip_prefix("正在准备资源文件 ")?.split_once(" / ")?;
    let done = done.parse().ok()?;
    let total = rest.split('（').next()?.parse().ok()?;
    (total > 0 && done <= total).then_some((done, total))
}

pub(crate) fn launch_steps(p: Palette, current: usize) -> Div {
    div().flex().flex_wrap().gap_2().children(
        ["检测游戏", "准备资源", "启动服务和游戏"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                let n = i + 1;
                let (state, color) = if n < current {
                    ("已完成", p.good)
                } else if n == current {
                    ("进行中", p.accent)
                } else {
                    ("待处理", p.muted)
                };
                badge(p, &format!("{n:02} · {state}"), name, color)
            }),
    )
}

#[derive(Clone)]
pub(crate) enum Visual {
    Planner([(&'static str, i64, i64); 3]),
    Solver {
        counts: [usize; 12],
        count: usize,
        until: f64,
        verified: bool,
    },
}

impl Visual {
    pub fn planner(report: &Value) -> Option<Self> {
        let pair = |label, key: &str| {
            Some((
                label,
                report["baseline"][key].as_i64()?,
                report["best"][key].as_i64()?,
            ))
        };
        Some(Self::Planner([
            pair("龙门币", "netLmd")?,
            pair("经验", "netExp")?,
            pair("合成玉", "netOrundum")?,
        ]))
    }

    pub fn solver(report: &Value) -> Option<Self> {
        report["stageId"].as_str()?;
        let actions = report["actions"].as_array()?;
        let times = actions
            .iter()
            .filter_map(|v| v["at"].as_f64())
            .filter(|t| t.is_finite() && *t >= 0.);
        let until = times.clone().fold(0., f64::max);
        let mut counts = [0; 12];
        let mut count = 0;
        for time in times {
            let bucket = if until > 0. {
                ((time / until) * 12.).floor() as usize
            } else {
                0
            };
            counts[bucket.min(11)] += 1;
            count += 1;
        }
        let native = &report["native"];
        (count > 0).then_some(Self::Solver {
            counts,
            count,
            until,
            verified: report["status"] == "verified"
                && native["status"] == "verified"
                && native["strictReplayed"] == true,
        })
    }

    pub fn render(&self, p: Palette, cx: &App) -> Div {
        match self {
            Self::Planner(values) => card(
                cx,
                "净收益对比",
                "每种资源使用自己的刻度；竖线为 0，负收益向左。",
            )
            .children(
                values
                    .iter()
                    .map(|&(name, baseline, planned)| comparison(p, name, baseline, planned)),
            ),
            Self::Solver {
                counts,
                count,
                until,
                verified,
            } => {
                let max = counts.iter().copied().max().unwrap_or(1).max(1);
                card(
                    cx,
                    "操作时间分布",
                    format!(
                        "{count} 个有时间戳的操作 · {} · 每列统计一个时段",
                        if *verified {
                            "原生回放已验证"
                        } else {
                            "报告中的候选，不代表通关"
                        }
                    ),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .items_end()
                        .h(px(96.))
                        .border_b_1()
                        .border_color(p.border)
                        .children(counts.iter().map(|&n| {
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .h_full()
                                .flex()
                                .flex_col()
                                .justify_end()
                                .items_center()
                                .when(n > 0, |column| {
                                    column.child(div().text_xs().child(n.to_string())).child(
                                        div()
                                            .w(relative(0.68))
                                            .h(px(56. * n as f32 / max as f32))
                                            .bg(p.accent)
                                            .rounded_sm(),
                                    )
                                })
                        })),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_xs()
                        .text_color(p.muted)
                        .child("0 秒")
                        .child(format!("{until:.2} 秒")),
                )
            }
        }
    }
}

fn comparison(p: Palette, name: &str, baseline: i64, planned: i64) -> Div {
    let negative = (baseline.min(planned).min(0) as f64).abs();
    let positive = baseline.max(planned).max(0) as f64;
    let span = (negative + positive).max(1.);
    let origin = if negative + positive == 0. {
        0.5
    } else {
        (negative / span) as f32
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_sm().child(format!(
            "{name}　变化 {:+}",
            (planned as i128) - (baseline as i128)
        )))
        .children(
            [("原排班", baseline, p.muted), ("新方案", planned, p.accent)].map(
                |(label, value, color)| {
                    let width = ((value as f64).abs() / span) as f32;
                    let left = if value < 0 {
                        (origin - width).max(0.)
                    } else {
                        origin
                    };
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_xs().w(px(56.)).child(label))
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .h(px(9.))
                                .rounded_sm()
                                .bg(p.surface)
                                .overflow_hidden()
                                .when(value != 0, |track| {
                                    track.child(
                                        div()
                                            .absolute()
                                            .left(relative(left))
                                            .top_0()
                                            .bottom_0()
                                            .w(relative(width))
                                            .bg(color),
                                    )
                                })
                                .child(
                                    div()
                                        .absolute()
                                        .left(relative(origin.min(0.997)))
                                        .top_0()
                                        .bottom_0()
                                        .w(px(1.))
                                        .bg(p.text),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .w(px(94.))
                                .text_right()
                                .child(value.to_string()),
                        )
                },
            ),
        )
}
