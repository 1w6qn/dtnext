use super::{Overview, label};
use crate::{Desktop, visual::badge, window::card};
use gpui::{
    Context, Div, InteractiveElement, ParentElement, PathBuilder, StatefulInteractiveElement,
    Styled, canvas, div, point, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct RogueView {
    zone: Option<i64>,
    node: Option<(i64, i64)>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Run {
    active: bool,
    theme: Option<String>,
    mode: Option<String>,
    grade: Option<i64>,
    state: Option<String>,
    current_zone: Option<i64>,
    level: Option<i64>,
    hp: Option<i64>,
    max_hp: Option<i64>,
    gold: Option<i64>,
    shield: Option<i64>,
    hope: Option<i64>,
    used_hope: Option<i64>,
    capacity: Option<i64>,
    operators: Option<i64>,
    relics: Option<i64>,
    steps: Option<i64>,
    #[serde(default)]
    limited: bool,
    #[serde(default)]
    zones: Vec<Zone>,
}
#[derive(Deserialize)]
struct Zone {
    key: i64,
    id: Option<String>,
    index: Option<i64>,
    special: bool,
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    x: i64,
    y: i64,
    kind: i64,
    hidden: bool,
    battle_fog: bool,
    visited: bool,
    current: bool,
    end: bool,
    stage: Option<String>,
    next: Vec<Edge>,
}
#[derive(Deserialize)]
struct Edge {
    x: i64,
    y: i64,
    key: bool,
}

impl Zone {
    fn title(&self) -> String {
        if self.special
            || self
                .id
                .as_deref()
                .is_some_and(|id| id.starts_with("zone_s_"))
        {
            self.index
                .filter(|n| (1..=10).contains(n))
                .map_or_else(|| "特殊区域".into(), |n| format!("第 {n} 层 · 特殊区域"))
        } else if let Some(index) = self.index.filter(|n| (1..=10).contains(n)) {
            format!("第 {index} 层")
        } else if (1000..=1005).contains(&self.key) {
            format!("第 {} 层", self.key - 999)
        } else if (1..=10).contains(&self.key) {
            format!("第 {} 层", self.key)
        } else {
            format!("区域 {}", self.key)
        }
    }
}

impl Node {
    fn label(&self) -> (&'static str, &'static str) {
        if self.hidden {
            return if self.battle_fog {
                ("?", "迷雾 · 战斗")
            } else {
                ("?", "未揭示")
            };
        }
        match self.kind {
            1 => ("战", "普通作战"),
            2 => ("险", "紧急作战"),
            4 => ("首", "首领作战"),
            8 | 2_097_152 => ("商", "商店"),
            16 => ("休", "休整"),
            32 => ("遇", "不期而遇"),
            64 => ("宝", "宝藏"),
            128 => ("闲", "娱乐"),
            512 => ("愿", "得偿所愿"),
            1024 => ("祭", "祭祀"),
            2048 => ("遣", "远征"),
            4096 => ("商", "商店作战"),
            8192 | 4_194_304 => ("门", "传送"),
            32_768 | 65_536 => ("事", "剧情事件"),
            131_072 => ("炼", "炼化"),
            262_144 => ("决", "决斗"),
            8_388_608 => ("出", "出口"),
            16_777_216 => ("路", "通道"),
            33_554_432 => ("援", "应急助力"),
            67_108_864 => ("雨", "观雨"),
            134_217_728 => ("据", "居民据点"),
            268_435_456 => ("空", "空地"),
            _ => ("·", "节点"),
        }
    }
}

fn theme_name(id: &str) -> &str {
    match id {
        "rogue_1" => "傀影与猩红孤钻",
        "rogue_2" => "水月与深蓝之树",
        "rogue_3" => "探索者的银凇止境",
        "rogue_4" => "萨卡兹的无终奇语",
        "rogue_5" => "界园志异",
        "rogue_6" => "沉沦者的黑流树海",
        _ => id,
    }
}

impl Desktop {
    pub(super) fn render_rogue(
        &self,
        overview: &Overview,
        source: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(run) = &overview.rogue else {
            return card(
                cx,
                "未能读取集成战略",
                "点「刷新存档」重试；如本机服务仍在运行，请确认它已更新。",
            );
        };
        if !run.active {
            return card(
                cx,
                "没有进行中的探索",
                "此存档开始集成战略后，地图和当前进度会显示在这里。",
            );
        }
        let p = self.appearance.palette();
        let view = &self.saves.library.rogue;
        let phase = match run.state.as_deref() {
            Some("INIT") => "开局准备",
            Some("WAIT_MOVE") => "等待移动",
            Some("PENDING") => "有待处理事件",
            Some("ENDING") => "结算中",
            _ => "探索状态未识别",
        };
        let mode = match run.mode.as_deref() {
            Some("NORMAL") => "普通",
            Some("EASY") => "简单",
            Some("MONTH_TEAM") => "月度小队",
            Some("CHALLENGE") => "挑战",
            Some(other) => other,
            None => "模式未知",
        };
        let mut stats = Vec::new();
        stats.push(badge(p, "状态", phase, p.text));
        if let Some(grade) = run.grade {
            stats.push(badge(p, "难度档", grade.to_string(), p.text));
        }
        if let Some(hp) = run.hp {
            let value = run
                .max_hp
                .filter(|max| *max > 0)
                .map_or_else(|| hp.to_string(), |m| format!("{hp} / {m}"));
            stats.push(badge(p, "目标生命", value, p.good));
        }
        if let Some(hope) = run.hope {
            let value = run.used_hope.map_or_else(
                || hope.to_string(),
                |used| format!("{} / {hope}", hope.saturating_sub(used).max(0)),
            );
            stats.push(badge(p, "希望", value, p.accent));
        }
        for (name, count) in [
            ("源石锭", run.gold),
            ("护盾", run.shield),
            ("指挥等级", run.level),
            ("编队上限", run.capacity),
            ("已招募", run.operators),
            ("藏品", run.relics),
            ("行动力", run.steps),
        ] {
            if let Some(count) = count {
                stats.push(badge(p, name, count.to_string(), p.text));
            }
        }
        let zone = view
            .zone
            .or(run.current_zone)
            .and_then(|key| run.zones.iter().find(|z| z.key == key))
            .or_else(|| run.zones.iter().find(|z| Some(z.key) == run.current_zone))
            .or_else(|| run.zones.first());
        let panel = card(
            cx,
            theme_name(run.theme.as_deref().unwrap_or("集成战略")).to_owned(),
            format!("{mode} · {source}"),
        )
        .child(div().flex().flex_wrap().gap_2().children(stats))
        .when(run.limited, |panel| {
            panel.child(
                div()
                    .text_sm()
                    .text_color(p.warning)
                    .child("存档地图超出可显示范围，部分区域未载入。"),
            )
        });
        let Some(zone) = zone else {
            return panel.when(!run.limited, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("首个区域尚未生成。"),
                )
            });
        };
        let is_current = |zone: &Zone| Some(zone.key) == run.current_zone;
        let chosen = view
            .node
            .and_then(|pos| zone.nodes.iter().find(|n| (n.x, n.y) == pos))
            .or_else(|| zone.nodes.iter().find(|n| n.current));
        let chosen_coords = chosen.map(|n| (n.x, n.y));
        let floor_tabs = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .children(run.zones.iter().map(|z| {
                let key = z.key;
                let name = if is_current(z) {
                    format!("{} · 当前", z.title())
                } else {
                    z.title()
                };
                let b = Button::new(("rogue-zone", key as u64)).label(name);
                let b = if key == zone.key { b.primary() } else { b };
                b.on_click(cx.listener(move |ui, _, _, cx| {
                    ui.saves.library.rogue.zone = Some(key);
                    ui.saves.library.rogue.node = None;
                    cx.notify();
                }))
            }));
        let details = if let Some(node) = chosen {
            let (_, kind) = node.label();
            let progress = if node.current {
                "当前位置"
            } else if node.visited {
                "已到访"
            } else {
                "未到访"
            };
            let stage = node
                .stage
                .as_deref()
                .map(|id| label(&self.saves.library.catalog.stage_names, id).to_owned());
            let route_count = node
                .next
                .iter()
                .filter(|e| zone.nodes.iter().any(|n| (n.x, n.y) == (e.x, e.y)))
                .count();
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded_md()
                .bg(p.surface)
                .child(div().child(format!(
                    "{kind} · {progress}{}",
                    if node.end { " · 区域终点" } else { "" }
                )))
                .when_some(stage, |d, stage| {
                    d.child(div().text_sm().text_color(p.text).child(stage))
                })
                .child(div().text_sm().text_color(p.muted).child(format!(
                    "坐标 {}, {} · {} 条出边",
                    node.x, node.y, route_count
                )))
        } else {
            div()
                .text_sm()
                .text_color(p.muted)
                .child("点地图节点看类型、关卡与到访状态。")
        };
        panel
            .child(floor_tabs)
            .when(!zone.nodes.is_empty(), |d| {
                d.child(self.draw_rogue_map(zone, chosen_coords, cx))
            })
            .when(zone.nodes.is_empty(), |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(p.muted)
                        .child("此区域暂无可显示的节点。"),
                )
            })
            .when(!zone.nodes.is_empty(), |d| d.child(details))
    }

    fn draw_rogue_map(
        &self,
        zone: &Zone,
        chosen: Option<(i64, i64)>,
        cx: &mut Context<Self>,
    ) -> Div {
        const COL: f32 = 67.;
        const ROW: f32 = 54.;
        const PAD: f32 = 17.;
        const SIZE: f32 = 36.;
        let p = self.appearance.palette();
        let xs: BTreeSet<_> = zone.nodes.iter().map(|n| n.x).collect();
        let ys: BTreeSet<_> = zone.nodes.iter().map(|n| n.y).collect();
        let width = 2. * PAD + SIZE + COL * xs.len().saturating_sub(1) as f32;
        let height = 2. * PAD + SIZE + ROW * ys.len().saturating_sub(1) as f32;
        let xs: BTreeMap<_, _> = xs
            .into_iter()
            .enumerate()
            .map(|(i, x)| (x, PAD + COL * i as f32))
            .collect();
        let ys: BTreeMap<_, _> = ys
            .into_iter()
            .enumerate()
            .map(|(i, y)| (y, PAD + ROW * i as f32))
            .collect();
        let coords = |x, y| Some((*xs.get(&x)?, *ys.get(&y)?));
        let nodes: BTreeMap<_, _> = zone
            .nodes
            .iter()
            .map(|node| ((node.x, node.y), node))
            .collect();
        let edges = zone
            .nodes
            .iter()
            .flat_map(|node| {
                node.next
                    .iter()
                    .filter_map(|edge| {
                        let target = *nodes.get(&(edge.x, edge.y))?;
                        if (node.x, node.y) == (edge.x, edge.y) {
                            return None;
                        }
                        let from = coords(node.x, node.y)?;
                        let to = coords(edge.x, edge.y)?;
                        let highlighted = node.current || chosen == Some((node.x, node.y));
                        Some((from, to, highlighted, edge.key, target.hidden))
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let paths = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                for ((ax, ay), (bx, by), highlighted, locked, hidden) in edges {
                    let mut stroke = PathBuilder::stroke(px(if highlighted { 2.5 } else { 1.4 }));
                    let pt = |x, y| bounds.origin + point(px(x + SIZE / 2.), px(y + SIZE / 2.));
                    let a = pt(ax, ay);
                    let b = pt(bx, by);
                    if locked || hidden {
                        for step in 0..8 {
                            let start = step as f32 / 8.;
                            let end = (step as f32 + 0.55) / 8.;
                            stroke.move_to(a + (b - a) * start);
                            stroke.line_to(a + (b - a) * end);
                        }
                    } else {
                        stroke.move_to(a);
                        stroke.line_to(b);
                    }
                    if let Ok(path) = stroke.build() {
                        window.paint_path(
                            path,
                            if locked {
                                p.warning
                            } else if highlighted {
                                p.accent
                            } else {
                                p.muted
                            },
                        );
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let key = zone.key;
        let chips = zone
            .nodes
            .iter()
            .filter_map(|n| {
                let pos = (n.x, n.y);
                let (x, y) = coords(n.x, n.y)?;
                let (icon, name) = n.label();
                let active = chosen == Some(pos);
                let b = Button::new(("rogue-node", ((n.x + 512) * 1025 + n.y + 512) as u64))
                    .label(if n.current {
                        "◎"
                    } else if n.visited && !active {
                        "✓"
                    } else {
                        icon
                    })
                    .tooltip(format!("{name} · {}, {}", n.x, n.y))
                    .w(px(SIZE))
                    .h(px(SIZE));
                let b = if n.current || active { b.primary() } else { b };
                Some(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .child(b.on_click(cx.listener(move |ui, _, _, cx| {
                            ui.saves.library.rogue.zone = Some(key);
                            ui.saves.library.rogue.node = Some(pos);
                            cx.notify();
                        }))),
                )
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id(("rogue-map", zone.key as u64))
                    .w_full()
                    .max_h(px(335.))
                    .overflow_scroll()
                    .rounded_md()
                    .bg(p.background)
                    .child(
                        div()
                            .relative()
                            .w(px(width))
                            .h(px(height))
                            .child(paths)
                            .children(chips),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child("◎ 当前　✓ 已到访　? 未揭示"),
            )
    }
}
